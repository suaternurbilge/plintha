use crate::{AudioDeviceInfo, EngineError};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SampleRate, StreamConfig};
use std::collections::VecDeque;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use tracing::{error, info, warn};

const MAX_BUFFER_SAMPLES: usize = 48_000 * 4; // ~2 seconds of stereo 48kHz

struct SharedAudio {
    buffer: Mutex<VecDeque<f32>>,
    space_available: Condvar,
    paused: AtomicBool,
    stop_flag: AtomicBool,
    finished_decoding: AtomicBool,
    volume: AtomicU8,
    played_frames: AtomicU64,
    output_sample_rate: AtomicU32,
}

impl SharedAudio {
    fn new(volume: u8) -> Self {
        Self {
            buffer: Mutex::new(VecDeque::with_capacity(MAX_BUFFER_SAMPLES)),
            space_available: Condvar::new(),
            paused: AtomicBool::new(false),
            stop_flag: AtomicBool::new(false),
            finished_decoding: AtomicBool::new(false),
            volume: AtomicU8::new(volume.min(100)),
            played_frames: AtomicU64::new(0),
            output_sample_rate: AtomicU32::new(44_100),
        }
    }
}

pub struct PlaybackSession {
    shared: Arc<SharedAudio>,
    worker_handle: Option<thread::JoinHandle<()>>,
    pub device_name: String,
}

impl PlaybackSession {
    pub fn start(path: PathBuf, volume: u8) -> Result<Self, EngineError> {
        let shared = Arc::new(SharedAudio::new(volume));
        let shared_worker = Arc::clone(&shared);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<String, EngineError>>(1);

        let worker_handle = thread::spawn(move || {
            let setup = (|| -> Result<(cpal::Stream, String, u32, usize), EngineError> {
                let host = cpal::default_host();
                let device = host.default_output_device().ok_or_else(|| {
                    EngineError::AudioOutput("no default audio output device found".into())
                })?;
                let device_name = device.name().unwrap_or_else(|_| "Default Output".into());

                let (src_rate, src_channels) = probe_audio_params(&path)?;
                let config = select_stream_config(&device, src_rate, src_channels)?;
                let out_rate = config.sample_rate.0;
                let out_channels = config.channels as usize;

                info!(
                    "Opening audio output '{}' at {} Hz, {} ch (source: {} Hz, {} ch)",
                    device_name, out_rate, out_channels, src_rate, src_channels
                );

                shared_worker
                    .output_sample_rate
                    .store(out_rate, Ordering::Relaxed);

                let shared_cb = Arc::clone(&shared_worker);
                let stream = device
                    .build_output_stream(
                        &config,
                        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                            fill_output_buffer(data, out_channels, &shared_cb);
                        },
                        |err| error!("Audio stream error: {err}"),
                        None,
                    )
                    .map_err(|e| EngineError::AudioOutput(e.to_string()))?;

                stream
                    .play()
                    .map_err(|e| EngineError::AudioOutput(e.to_string()))?;

                Ok((stream, device_name, out_rate, out_channels))
            })();

            let (_stream, out_rate, out_channels) = match setup {
                Ok((stream, name, rate, ch)) => {
                    let _ = init_tx.send(Ok(name));
                    (stream, rate, ch)
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                    return;
                }
            };

            if let Err(err) = decode_loop(&path, out_rate, out_channels, &shared_worker) {
                warn!("Decoder loop ended with error: {err}");
            }
            shared_worker
                .finished_decoding
                .store(true, Ordering::Release);

            // Keep stream alive until ring buffer drains or stop is requested
            while !shared_worker.stop_flag.load(Ordering::Acquire) {
                let empty = shared_worker
                    .buffer
                    .lock()
                    .map(|b| b.is_empty())
                    .unwrap_or(true);
                if empty {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
        });

        match init_rx.recv() {
            Ok(Ok(device_name)) => Ok(Self {
                shared,
                worker_handle: Some(worker_handle),
                device_name,
            }),
            Ok(Err(err)) => {
                let _ = worker_handle.join();
                Err(err)
            }
            Err(_) => Err(EngineError::AudioOutput(
                "audio worker terminated during initialization".into(),
            )),
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
    }

    pub fn set_volume(&self, volume: u8) {
        self.shared.volume.store(volume.min(100), Ordering::Release);
    }

    pub fn position_secs(&self) -> f64 {
        let frames = self.shared.played_frames.load(Ordering::Relaxed);
        let sr = self.shared.output_sample_rate.load(Ordering::Relaxed).max(1);
        frames as f64 / sr as f64
    }

    pub fn is_finished(&self) -> bool {
        if !self.shared.finished_decoding.load(Ordering::Acquire) {
            return false;
        }
        self.shared
            .buffer
            .lock()
            .map(|b| b.is_empty())
            .unwrap_or(true)
    }

    pub fn stop(&mut self) {
        self.shared.stop_flag.store(true, Ordering::Release);
        self.shared.space_available.notify_all();
        if let Some(handle) = self.worker_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PlaybackSession {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn list_output_devices() -> Vec<AudioDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host
        .default_output_device()
        .and_then(|d| d.name().ok());

    let mut result = Vec::new();
    if let Ok(devices) = host.output_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                let is_default = default_name.as_deref() == Some(name.as_str());
                result.push(AudioDeviceInfo { name, is_default });
            }
        }
    }
    result
}

fn fill_output_buffer(data: &mut [f32], out_channels: usize, shared: &SharedAudio) {
    if shared.paused.load(Ordering::Acquire) || shared.stop_flag.load(Ordering::Acquire) {
        data.fill(0.0);
        return;
    }

    let gain = shared.volume.load(Ordering::Relaxed) as f32 / 100.0;
    // Cubic-like perceptual volume curve for smoother audiophile attenuation
    let perceptual_gain = gain * gain;

    if let Ok(mut buf) = shared.buffer.try_lock() {
        let mut samples_read = 0usize;
        for out in data.iter_mut() {
            if let Some(sample) = buf.pop_front() {
                *out = sample * perceptual_gain;
                samples_read += 1;
            } else {
                *out = 0.0;
            }
        }
        if samples_read > 0 {
            let frames = (samples_read / out_channels.max(1)) as u64;
            shared.played_frames.fetch_add(frames, Ordering::Relaxed);
            shared.space_available.notify_one();
        }
    } else {
        data.fill(0.0);
    }
}

fn probe_audio_params(path: &Path) -> Result<(u32, usize), EngineError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| EngineError::Decode(e.to_string()))?;

    let track = probed
        .format
        .default_track()
        .ok_or_else(|| EngineError::Decode("no default audio track found".into()))?;

    let rate = track.codec_params.sample_rate.unwrap_or(44_100);
    let channels = track.codec_params.channels.map(|c| c.count()).unwrap_or(2);
    Ok((rate, channels))
}

fn select_stream_config(
    device: &cpal::Device,
    desired_rate: u32,
    desired_channels: usize,
) -> Result<StreamConfig, EngineError> {
    if let Ok(ranges) = device.supported_output_configs() {
        for range in ranges {
            if range.sample_format() == SampleFormat::F32
                && range.channels() as usize == desired_channels
                && range.min_sample_rate().0 <= desired_rate
                && range.max_sample_rate().0 >= desired_rate
            {
                return Ok(range.with_sample_rate(SampleRate(desired_rate)).into());
            }
        }
    }

    let default_cfg = device
        .default_output_config()
        .map_err(|e| EngineError::AudioOutput(e.to_string()))?;
    Ok(default_cfg.into())
}

fn decode_loop(
    path: &Path,
    out_rate: u32,
    out_channels: usize,
    shared: &SharedAudio,
) -> Result<(), EngineError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| EngineError::Decode(e.to_string()))?;

    let track = probed
        .format
        .default_track()
        .ok_or_else(|| EngineError::Decode("no default audio track".into()))?;
    let track_id = track.id;
    let src_rate = track.codec_params.sample_rate.unwrap_or(out_rate);
    let src_channels = track.codec_params.channels.map(|c| c.count()).unwrap_or(2);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| EngineError::Decode(e.to_string()))?;

    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        if shared.stop_flag.load(Ordering::Acquire) {
            break;
        }

        let packet = match probed.format.next_packet() {
            Ok(pkt) => pkt,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(err) => return Err(EngineError::Decode(err.to_string())),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(err) => return Err(EngineError::Decode(err.to_string())),
        };

        let spec = *decoded.spec();
        let duration = decoded.capacity() as u64;
        let buf = sample_buf.get_or_insert_with(|| SampleBuffer::<f32>::new(duration, spec));
        if buf.capacity() < decoded.capacity() {
            *buf = SampleBuffer::<f32>::new(duration, spec);
        }
        buf.copy_interleaved_ref(decoded);

        let adapted = adapt_samples(buf.samples(), src_channels, out_channels, src_rate, out_rate);

        // Push samples into shared ring buffer with backpressure
        let mut guard = shared.buffer.lock().expect("audio buffer lock poisoned");
        while guard.len() >= MAX_BUFFER_SAMPLES && !shared.stop_flag.load(Ordering::Acquire) {
            let (new_guard, _) = shared
                .space_available
                .wait_timeout(guard, Duration::from_millis(50))
                .expect("condvar wait poisoned");
            guard = new_guard;
        }
        if shared.stop_flag.load(Ordering::Acquire) {
            break;
        }
        guard.extend(adapted);
    }

    Ok(())
}

fn adapt_samples(
    input: &[f32],
    src_channels: usize,
    out_channels: usize,
    src_rate: u32,
    out_rate: u32,
) -> Vec<f32> {
    let src_frames = input.len() / src_channels.max(1);
    if src_frames == 0 {
        return Vec::new();
    }

    // Fast path: bit-perfect matching channels & sample rate
    if src_channels == out_channels && src_rate == out_rate {
        return input.to_vec();
    }

    // Channel adapt first
    let mut chan_adapted = Vec::with_capacity(src_frames * out_channels);
    for frame in 0..src_frames {
        let base = frame * src_channels;
        for ch in 0..out_channels {
            let sample = if ch < src_channels {
                input[base + ch]
            } else {
                input[base]
            };
            chan_adapted.push(sample);
        }
    }

    if src_rate == out_rate {
        return chan_adapted;
    }

    // Linear resampling fallback when hardware does not support track's native sample rate
    let ratio = src_rate as f64 / out_rate as f64;
    let out_frames = ((src_frames as f64) / ratio).round().max(1.0) as usize;
    let mut resampled = Vec::with_capacity(out_frames * out_channels);

    for out_f in 0..out_frames {
        let src_pos = out_f as f64 * ratio;
        let idx0 = (src_pos.floor() as usize).min(src_frames - 1);
        let idx1 = (idx0 + 1).min(src_frames - 1);
        let frac = (src_pos - idx0 as f64) as f32;

        for ch in 0..out_channels {
            let s0 = chan_adapted[idx0 * out_channels + ch];
            let s1 = chan_adapted[idx1 * out_channels + ch];
            resampled.push(s0 + (s1 - s0) * frac);
        }
    }

    resampled
}
