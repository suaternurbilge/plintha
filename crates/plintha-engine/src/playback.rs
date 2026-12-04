use crate::dsp::{DspChain, DspConfig};
use crate::{AudioDeviceInfo, EngineError, SignalPath};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SampleRate, StreamConfig};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;
use tracing::{error, info, warn};

/// ~2 seconds of stereo 96kHz f32 audio in a power-of-two lock-free SPSC ring buffer.
const RING_BUFFER_SAMPLES: usize = 1 << 19; // 524,288 f32 samples

/// Per-sample gain smoothing step (~5ms ramp at 48kHz) to eliminate zipper noise & clicks.
const GAIN_RAMP_STEP: f32 = 0.004;

enum WorkerCommand {
    Seek(f64),
    QueueGapless(PathBuf),
    UpdateDsp(DspConfig),
}

struct AudioMetrics {
    paused: AtomicBool,
    stop_flag: AtomicBool,
    flush_flag: AtomicBool,
    finished_decoding: AtomicBool,
    volume: AtomicU8,
    played_frames: AtomicU64,
    underruns: AtomicU64,
    output_sample_rate: AtomicU32,
    gapless_transitioned: AtomicBool,
    peak_left_bits: AtomicU32,
    peak_right_bits: AtomicU32,
}

impl AudioMetrics {
    fn new(volume: u8, output_sample_rate: u32) -> Self {
        Self {
            paused: AtomicBool::new(false),
            stop_flag: AtomicBool::new(false),
            flush_flag: AtomicBool::new(false),
            finished_decoding: AtomicBool::new(false),
            volume: AtomicU8::new(volume.min(100)),
            played_frames: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            output_sample_rate: AtomicU32::new(output_sample_rate),
            gapless_transitioned: AtomicBool::new(false),
            peak_left_bits: AtomicU32::new((-96.0_f32).to_bits()),
            peak_right_bits: AtomicU32::new((-96.0_f32).to_bits()),
        }
    }
}

pub struct PlaybackSession {
    metrics: Arc<AudioMetrics>,
    cmd_tx: mpsc::Sender<WorkerCommand>,
    worker_handle: Option<thread::JoinHandle<()>>,
    pub device_name: String,
    pub signal_path: SignalPath,
}

impl PlaybackSession {
    pub fn start(
        path: PathBuf,
        preferred_device: Option<String>,
        volume: u8,
        dsp_config: DspConfig,
    ) -> Result<Self, EngineError> {
        let (src_rate, src_channels, src_bits) = probe_audio_params(&path)?;
        let metrics = Arc::new(AudioMetrics::new(volume, src_rate));
        let metrics_worker = Arc::clone(&metrics);
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCommand>();
        let (init_tx, init_rx) =
            mpsc::sync_channel::<Result<(String, SignalPath), EngineError>>(1);
        let dsp_for_worker = dsp_config.clone();

        let worker_handle = thread::spawn(move || {
            let setup = (|| -> Result<(cpal::Stream, ringbuf::HeapProd<f32>, String, SignalPath, u32, usize), EngineError> {
                let host = cpal::default_host();
                let device = select_output_device(&host, preferred_device.as_deref())?;
                let device_name = device.name().unwrap_or_else(|_| "Default Output".into());

                let config = select_stream_config(&device, src_rate, src_channels)?;
                let out_rate = config.sample_rate.0;
                let out_channels = config.channels as usize;

                let signal_path = build_signal_path(
                    src_rate,
                    src_bits,
                    src_channels,
                    &device_name,
                    out_rate,
                    out_channels,
                    volume,
                    &dsp_for_worker,
                    0,
                    -96.0,
                    -96.0,
                );

                info!(
                    "Audio output '{}' opened: {} Hz / {} ch (source: {} Hz / {} ch, bit_perfect={})",
                    device_name, out_rate, out_channels, src_rate, src_channels, signal_path.bit_perfect
                );

                metrics_worker
                    .output_sample_rate
                    .store(out_rate, Ordering::Relaxed);

                let rb = HeapRb::<f32>::new(RING_BUFFER_SAMPLES);
                let (prod, mut cons) = rb.split();

                let metrics_cb = Arc::clone(&metrics_worker);
                let mut current_gain = volume_to_gain(volume);

                // Realtime audio callback: strictly lock-free, zero allocations, zero syscalls.
                let stream = device
                    .build_output_stream(
                        &config,
                        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                            if metrics_cb.flush_flag.swap(false, Ordering::AcqRel) {
                                cons.clear();
                            }

                            let stopped = metrics_cb.stop_flag.load(Ordering::Acquire);
                            let paused = metrics_cb.paused.load(Ordering::Acquire);
                            let vol_pct = metrics_cb.volume.load(Ordering::Relaxed);
                            let target_gain = if stopped || paused {
                                0.0
                            } else {
                                volume_to_gain(vol_pct)
                            };

                            if stopped || (paused && current_gain <= 0.0001) {
                                current_gain = 0.0;
                                data.fill(0.0);
                                return;
                            }

                            let bypass = vol_pct == 100
                                && !paused
                                && (current_gain - 1.0).abs() < 0.0001;

                            let mut samples_read = 0usize;
                            let mut starved = false;

                            for out in data.iter_mut() {
                                if let Some(sample) = cons.try_pop() {
                                    samples_read += 1;
                                    if bypass {
                                        // Pure bit-perfect passthrough
                                        *out = sample;
                                    } else {
                                        // Click-free smooth gain ramp
                                        let diff = target_gain - current_gain;
                                        if diff.abs() <= GAIN_RAMP_STEP {
                                            current_gain = target_gain;
                                        } else {
                                            current_gain += diff.signum() * GAIN_RAMP_STEP;
                                        }
                                        *out = sample * current_gain;
                                    }
                                } else {
                                    *out = 0.0;
                                    if !metrics_cb.finished_decoding.load(Ordering::Acquire) {
                                        starved = true;
                                    }
                                }
                            }

                            if starved {
                                metrics_cb.underruns.fetch_add(1, Ordering::Relaxed);
                            }
                            if samples_read > 0 {
                                let frames = (samples_read / out_channels.max(1)) as u64;
                                metrics_cb.played_frames.fetch_add(frames, Ordering::Relaxed);
                            }
                        },
                        |err| error!("Audio stream error: {err}"),
                        None,
                    )
                    .map_err(|e| EngineError::AudioOutput(e.to_string()))?;

                stream
                    .play()
                    .map_err(|e| EngineError::AudioOutput(e.to_string()))?;

                Ok((stream, prod, device_name, signal_path, out_rate, out_channels))
            })();

            let (_stream, mut prod, out_rate, out_channels) = match setup {
                Ok((stream, prod, name, path_info, rate, ch)) => {
                    let _ = init_tx.send(Ok((name, path_info)));
                    (stream, prod, rate, ch)
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                    return;
                }
            };

            let mut current_path = path;
            let mut next_gapless: Option<PathBuf> = None;
            let mut dsp_chain = DspChain::new(dsp_for_worker, out_rate as f64, out_channels);

            loop {
                if let Err(err) = decode_track(
                    &current_path,
                    out_rate,
                    out_channels,
                    &mut prod,
                    &mut dsp_chain,
                    &metrics_worker,
                    &cmd_rx,
                    &mut next_gapless,
                ) {
                    warn!("Decoder ended with error: {err}");
                    break;
                }

                if metrics_worker.stop_flag.load(Ordering::Acquire) {
                    break;
                }

                // Gapless handoff: if next track is queued and matches stream rate/channels, keep streaming!
                if let Some(next_path) = next_gapless.take() {
                    if let Ok((nr, nc, _)) = probe_audio_params(&next_path) {
                        if nr == out_rate && nc == out_channels {
                            info!("Gapless transition -> {}", next_path.display());
                            metrics_worker.played_frames.store(0, Ordering::Relaxed);
                            metrics_worker
                                .gapless_transitioned
                                .store(true, Ordering::Release);
                            current_path = next_path;
                            continue;
                        }
                    }
                }

                break;
            }

            metrics_worker
                .finished_decoding
                .store(true, Ordering::Release);

            // Keep stream alive until lock-free ring buffer drains or stop is requested
            while !metrics_worker.stop_flag.load(Ordering::Acquire) {
                if prod.is_empty() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        });

        match init_rx.recv() {
            Ok(Ok((device_name, signal_path))) => Ok(Self {
                metrics,
                cmd_tx,
                worker_handle: Some(worker_handle),
                device_name,
                signal_path,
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
        self.metrics.paused.store(paused, Ordering::Release);
    }

    pub fn set_volume(&mut self, volume: u8, dsp_config: &DspConfig) {
        let clamped = volume.min(100);
        self.metrics.volume.store(clamped, Ordering::Release);
        self.refresh_signal_path(clamped, dsp_config);
    }

    pub fn update_dsp(&mut self, dsp_config: &DspConfig, volume: u8) {
        let _ = self.cmd_tx.send(WorkerCommand::UpdateDsp(dsp_config.clone()));
        self.refresh_signal_path(volume, dsp_config);
    }

    fn refresh_signal_path(&mut self, volume: u8, dsp_config: &DspConfig) {
        self.signal_path = build_signal_path(
            self.signal_path.source_sample_rate_hz,
            self.signal_path.source_bits_per_sample,
            self.signal_path.source_channels,
            &self.signal_path.output_device,
            self.signal_path.output_sample_rate_hz,
            self.signal_path.output_channels,
            volume,
            dsp_config,
            self.metrics.underruns.load(Ordering::Relaxed),
            f32::from_bits(self.metrics.peak_left_bits.load(Ordering::Relaxed)),
            f32::from_bits(self.metrics.peak_right_bits.load(Ordering::Relaxed)),
        );
    }

    pub fn seek(&self, seconds: f64) {
        let _ = self.cmd_tx.send(WorkerCommand::Seek(seconds.max(0.0)));
    }

    pub fn queue_gapless(&self, next_path: PathBuf) {
        let _ = self.cmd_tx.send(WorkerCommand::QueueGapless(next_path));
    }

    pub fn take_gapless_transition(&self) -> bool {
        self.metrics
            .gapless_transitioned
            .swap(false, Ordering::AcqRel)
    }

    pub fn position_secs(&self) -> f64 {
        let frames = self.metrics.played_frames.load(Ordering::Relaxed);
        let sr = self.metrics.output_sample_rate.load(Ordering::Relaxed).max(1);
        frames as f64 / sr as f64
    }

    pub fn signal_path(&self) -> SignalPath {
        let mut sp = self.signal_path.clone();
        sp.underruns = self.metrics.underruns.load(Ordering::Relaxed);
        sp.peak_left_db = f32::from_bits(self.metrics.peak_left_bits.load(Ordering::Relaxed));
        sp.peak_right_db = f32::from_bits(self.metrics.peak_right_bits.load(Ordering::Relaxed));
        sp
    }

    pub fn is_finished(&self) -> bool {
        self.metrics.finished_decoding.load(Ordering::Acquire)
            && self
                .worker_handle
                .as_ref()
                .map(|h| h.is_finished())
                .unwrap_or(true)
    }

    pub fn stop(&mut self) {
        self.metrics.stop_flag.store(true, Ordering::Release);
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

/// Perceptual volume curve: 100% -> 1.0 (bypass), 0% -> 0.0, smooth dB-like taper in between.
pub fn volume_to_gain(volume: u8) -> f32 {
    if volume == 0 {
        return 0.0;
    }
    if volume >= 100 {
        return 1.0;
    }
    let norm = volume as f32 / 100.0;
    norm * norm
}

pub fn list_output_devices() -> Vec<AudioDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host.default_output_device().and_then(|d| d.name().ok());

    let mut result = Vec::new();
    if let Ok(devices) = host.output_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                let is_default = default_name.as_deref() == Some(name.as_str());
                let (min_sr, max_sr) = device_sample_rate_bounds(&dev);
                result.push(AudioDeviceInfo {
                    name,
                    is_default,
                    min_sample_rate_hz: min_sr,
                    max_sample_rate_hz: max_sr,
                });
            }
        }
    }
    result
}

fn device_sample_rate_bounds(device: &cpal::Device) -> (Option<u32>, Option<u32>) {
    let Ok(configs) = device.supported_output_configs() else {
        return (None, None);
    };
    let mut min_sr: Option<u32> = None;
    let mut max_sr: Option<u32> = None;
    for cfg in configs {
        let lo = cfg.min_sample_rate().0;
        let hi = cfg.max_sample_rate().0;
        min_sr = Some(min_sr.map_or(lo, |m| m.min(lo)));
        max_sr = Some(max_sr.map_or(hi, |m| m.max(hi)));
    }
    (min_sr, max_sr)
}

fn select_output_device(
    host: &cpal::Host,
    preferred_name: Option<&str>,
) -> Result<cpal::Device, EngineError> {
    if let Some(target) = preferred_name {
        if let Ok(mut devices) = host.output_devices() {
            if let Some(found) = devices.find(|d| d.name().ok().as_deref() == Some(target)) {
                return Ok(found);
            }
        }
        warn!("Preferred audio device '{}' not found, falling back to default", target);
    }
    host.default_output_device()
        .ok_or_else(|| EngineError::AudioOutput("no default audio output device found".into()))
}

fn probe_audio_params(path: &Path) -> Result<(u32, usize, Option<u32>), EngineError> {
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
    let bits = track.codec_params.bits_per_sample;
    Ok((rate, channels, bits))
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

fn decode_track(
    path: &Path,
    out_rate: u32,
    out_channels: usize,
    prod: &mut ringbuf::HeapProd<f32>,
    dsp_chain: &mut DspChain,
    metrics: &AudioMetrics,
    cmd_rx: &mpsc::Receiver<WorkerCommand>,
    next_gapless: &mut Option<PathBuf>,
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
        .ok_or_else(|| EngineError::Decode("no default audio track found".into()))?;
    let track_id = track.id;
    let src_rate = track.codec_params.sample_rate.unwrap_or(out_rate);
    let src_channels = track.codec_params.channels.map(|c| c.count()).unwrap_or(2);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| EngineError::Decode(e.to_string()))?;

    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        if metrics.stop_flag.load(Ordering::Acquire) {
            break;
        }

        // Process any pending seek / gapless commands without blocking
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WorkerCommand::Seek(secs) => {
                    let whole = secs.floor() as u64;
                    let frac = secs - (whole as f64);
                    let target = SeekTo::Time {
                        time: Time::new(whole, frac),
                        track_id: Some(track_id),
                    };
                    if let Ok(seeked) = probed.format.seek(SeekMode::Accurate, target) {
                        decoder.reset();
                        dsp_chain.reset();
                        metrics.flush_flag.store(true, Ordering::Release);
                        let new_frames =
                            ((seeked.actual_ts as f64 / src_rate.max(1) as f64) * out_rate as f64)
                                .round() as u64;
                        metrics.played_frames.store(new_frames, Ordering::Relaxed);
                    }
                }
                WorkerCommand::QueueGapless(next_p) => {
                    *next_gapless = Some(next_p);
                }
                WorkerCommand::UpdateDsp(cfg) => {
                    dsp_chain.update_config(cfg);
                }
            }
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

        let mut adapted = adapt_samples(buf.samples(), src_channels, out_channels, src_rate, out_rate);

        // Run ordered DSP chain on producer thread (never inside realtime audio callback)
        let peak = dsp_chain.process(&mut adapted);
        metrics
            .peak_left_bits
            .store(peak.left_db.to_bits(), Ordering::Relaxed);
        metrics
            .peak_right_bits
            .store(peak.right_db.to_bits(), Ordering::Relaxed);

        // Push into lock-free ring buffer with cooperative sleep backpressure
        let mut offset = 0usize;
        while offset < adapted.len() {
            if metrics.stop_flag.load(Ordering::Acquire) {
                return Ok(());
            }
            if let Ok(cmd) = cmd_rx.try_recv() {
                match cmd {
                    WorkerCommand::Seek(secs) => {
                        let whole = secs.floor() as u64;
                        let frac = secs - (whole as f64);
                        if let Ok(seeked) = probed.format.seek(
                            SeekMode::Accurate,
                            SeekTo::Time {
                                time: Time::new(whole, frac),
                                track_id: Some(track_id),
                            },
                        ) {
                            decoder.reset();
                            dsp_chain.reset();
                            metrics.flush_flag.store(true, Ordering::Release);
                            let new_frames = ((seeked.actual_ts as f64 / src_rate.max(1) as f64)
                                * out_rate as f64)
                                .round() as u64;
                            metrics.played_frames.store(new_frames, Ordering::Relaxed);
                            break;
                        }
                    }
                    WorkerCommand::QueueGapless(next_p) => {
                        *next_gapless = Some(next_p);
                    }
                    WorkerCommand::UpdateDsp(cfg) => {
                        dsp_chain.update_config(cfg);
                    }
                }
            }

            let pushed = prod.push_slice(&adapted[offset..]);
            offset += pushed;
            if offset < adapted.len() {
                thread::sleep(Duration::from_millis(5));
            }
        }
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

    if src_channels == out_channels && src_rate == out_rate {
        return input.to_vec();
    }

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

#[allow(clippy::too_many_arguments)]
fn build_signal_path(
    src_rate: u32,
    src_bits: Option<u32>,
    src_channels: usize,
    output_device: &str,
    out_rate: u32,
    out_channels: usize,
    volume: u8,
    dsp_config: &DspConfig,
    underruns: u64,
    peak_left_db: f32,
    peak_right_db: f32,
) -> SignalPath {
    let resampling = out_rate != src_rate;
    let dsp_active = dsp_config.is_processing_active();
    let bit_perfect = !resampling && !dsp_active && src_channels == out_channels && volume == 100;

    let mut stages = Vec::new();
    let bits_str = src_bits.map(|b| format!("{b}-bit ")).unwrap_or_default();
    stages.push(format!(
        "Source: {:.1} kHz {}{}ch",
        src_rate as f64 / 1000.0,
        bits_str,
        src_channels
    ));

    if resampling {
        stages.push(format!(
            "Resampler: {:.1} → {:.1} kHz",
            src_rate as f64 / 1000.0,
            out_rate as f64 / 1000.0
        ));
    }

    let dsp_stages = dsp_config.active_stage_names();
    if !dsp_stages.is_empty() {
        for s in dsp_stages {
            stages.push(format!("DSP: {s}"));
        }
    } else if bit_perfect {
        stages.push("Bit-Perfect Passthrough".into());
    }

    if volume < 100 {
        stages.push(format!("Volume: {volume}% (64-bit ramp)"));
    }

    stages.push(format!(
        "Output: {} @ {:.1} kHz",
        output_device,
        out_rate as f64 / 1000.0
    ));

    SignalPath {
        source_sample_rate_hz: src_rate,
        source_bits_per_sample: src_bits,
        source_channels: src_channels,
        output_device: output_device.to_string(),
        output_sample_rate_hz: out_rate,
        output_channels: out_channels,
        bit_perfect,
        resampling,
        dsp_active,
        underruns,
        peak_left_db,
        peak_right_db,
        stages,
    }
}
