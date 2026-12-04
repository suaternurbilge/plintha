pub mod dsp;
pub mod hardware;
pub mod library;
pub mod playback;

use dsp::DspConfig;
use hardware::HardwareInfo;
use playback::PlaybackSession;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("failed to open audio file: {0}")]
    Io(#[from] std::io::Error),
    #[error("unsupported or invalid audio format: {0}")]
    Decode(String),
    #[error("audio output error: {0}")]
    AudioOutput(String),
    #[error("no track available to play")]
    EmptyQueue,
    #[error("invalid queue index")]
    InvalidIndex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    Off,
    All,
    One,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub path: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub sample_rate_hz: Option<u32>,
    pub channels: Option<usize>,
    pub bits_per_sample: Option<u32>,
    pub duration_secs: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub min_sample_rate_hz: Option<u32>,
    pub max_sample_rate_hz: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalPath {
    pub source_sample_rate_hz: u32,
    pub source_bits_per_sample: Option<u32>,
    pub source_channels: usize,
    pub output_device: String,
    pub output_sample_rate_hz: u32,
    pub output_channels: usize,
    pub bit_perfect: bool,
    pub resampling: bool,
    pub dsp_active: bool,
    pub underruns: u64,
    pub peak_left_db: f32,
    pub peak_right_db: f32,
    pub stages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerStatus {
    pub state: PlaybackState,
    pub volume: u8,
    pub repeat: RepeatMode,
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub current_track: Option<TrackInfo>,
    pub queue_len: usize,
    pub queue_index: Option<usize>,
    pub output_device: Option<String>,
    pub preferred_device: Option<String>,
    pub signal_path: Option<SignalPath>,
    pub dsp: DspConfig,
    pub hardware: HardwareInfo,
}

pub struct PlayerEngine {
    state: PlaybackState,
    volume: u8,
    repeat: RepeatMode,
    music_dir: PathBuf,
    library: Vec<TrackInfo>,
    queue: Vec<TrackInfo>,
    queue_index: Option<usize>,
    preferred_device: Option<String>,
    dsp_config: DspConfig,
    hardware: HardwareInfo,
    session: Option<PlaybackSession>,
}

impl Default for PlayerEngine {
    fn default() -> Self {
        Self::new(PathBuf::from("./music"))
    }
}

impl PlayerEngine {
    pub fn new(music_dir: PathBuf) -> Self {
        let library = library::scan_directory(&music_dir);
        let queue = library.clone();
        Self {
            state: PlaybackState::Stopped,
            volume: 100, // Default to 100% for bit-perfect passthrough
            repeat: RepeatMode::Off,
            music_dir,
            library,
            queue,
            queue_index: None,
            preferred_device: None,
            dsp_config: DspConfig::default(),
            hardware: hardware::detect_hardware(),
            session: None,
        }
    }

    pub fn music_dir(&self) -> &Path {
        &self.music_dir
    }

    pub fn library(&self) -> &[TrackInfo] {
        &self.library
    }

    pub fn queue(&self) -> &[TrackInfo] {
        &self.queue
    }

    pub fn rescan_library(&mut self) -> usize {
        self.library = library::scan_directory(&self.music_dir);
        if self.queue.is_empty() {
            self.queue = self.library.clone();
        }
        self.library.len()
    }

    pub fn output_devices(&self) -> Vec<AudioDeviceInfo> {
        playback::list_output_devices()
    }

    pub fn set_output_device(&mut self, device_name: Option<String>) -> Result<PlayerStatus, EngineError> {
        self.preferred_device = device_name.filter(|s| !s.trim().is_empty());
        // If currently playing, reopen the stream on the newly selected DAC/device cleanly
        if self.state == PlaybackState::Playing {
            let pos = self
                .session
                .as_ref()
                .map(|s| s.position_secs())
                .unwrap_or(0.0);
            self.start_current_track()?;
            if pos > 0.5 {
                if let Some(session) = &self.session {
                    session.seek(pos);
                }
            }
        }
        Ok(self.status())
    }

    pub fn dsp_config(&self) -> &DspConfig {
        &self.dsp_config
    }

    pub fn set_dsp_config(&mut self, config: DspConfig) -> PlayerStatus {
        self.dsp_config = config;
        if let Some(session) = &mut self.session {
            session.update_dsp(&self.dsp_config, self.volume);
        }
        self.status()
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) -> PlayerStatus {
        self.repeat = mode;
        self.arm_next_gapless();
        self.status()
    }

    pub fn enqueue_path(&mut self, path: &Path) -> Result<usize, EngineError> {
        let track = library::probe_track(path)?;
        self.queue.push(track);
        self.arm_next_gapless();
        Ok(self.queue.len())
    }

    pub fn clear_queue(&mut self) -> PlayerStatus {
        self.stop();
        self.queue.clear();
        self.queue_index = None;
        self.status()
    }

    pub fn jump_to(&mut self, index: usize) -> Result<PlayerStatus, EngineError> {
        if index >= self.queue.len() {
            return Err(EngineError::InvalidIndex);
        }
        self.queue_index = Some(index);
        self.start_current_track()
    }

    pub fn status(&mut self) -> PlayerStatus {
        // Handle gapless transitions that already happened inside the audio worker
        if self.state == PlaybackState::Playing {
            let transitioned = self
                .session
                .as_ref()
                .map(|s| s.take_gapless_transition())
                .unwrap_or(false);
            if transitioned {
                if let Some(next_idx) = self.next_queue_index() {
                    self.queue_index = Some(next_idx);
                    self.arm_next_gapless();
                }
            }

            let finished = self
                .session
                .as_ref()
                .map(|s| s.is_finished())
                .unwrap_or(false);
            if finished {
                if self.next().is_err() {
                    self.stop();
                }
            }
        }

        let current_track = self
            .queue_index
            .and_then(|idx| self.queue.get(idx))
            .cloned();
        let position_secs = self
            .session
            .as_ref()
            .map(|s| s.position_secs())
            .unwrap_or(0.0);
        let duration_secs = current_track.as_ref().and_then(|t| t.duration_secs);
        let output_device = self
            .session
            .as_ref()
            .map(|s| s.device_name.clone())
            .or_else(|| self.preferred_device.clone());
        let signal_path = self.session.as_ref().map(|s| s.signal_path());

        PlayerStatus {
            state: self.state,
            volume: self.volume,
            repeat: self.repeat,
            position_secs,
            duration_secs,
            current_track,
            queue_len: self.queue.len(),
            queue_index: self.queue_index,
            output_device,
            preferred_device: self.preferred_device.clone(),
            signal_path,
            dsp: self.dsp_config.clone(),
            hardware: self.hardware.clone(),
        }
    }

    pub fn play_path(&mut self, path: &Path) -> Result<PlayerStatus, EngineError> {
        let track = library::probe_track(path)?;

        if let Some(idx) = self.queue.iter().position(|t| t.path == track.path) {
            self.queue_index = Some(idx);
        } else {
            self.queue.push(track);
            self.queue_index = Some(self.queue.len() - 1);
        }

        self.start_current_track()
    }

    pub fn play(&mut self) -> Result<PlayerStatus, EngineError> {
        if self.state == PlaybackState::Paused {
            if let Some(session) = &self.session {
                session.set_paused(false);
                self.state = PlaybackState::Playing;
                return Ok(self.status());
            }
        }

        if self.state == PlaybackState::Playing && self.session.is_some() {
            return Ok(self.status());
        }

        if self.queue.is_empty() {
            return Err(EngineError::EmptyQueue);
        }
        if self.queue_index.is_none() {
            self.queue_index = Some(0);
        }

        self.start_current_track()
    }

    pub fn pause(&mut self) -> PlayerStatus {
        if self.state == PlaybackState::Playing {
            if let Some(session) = &self.session {
                session.set_paused(true);
            }
            self.state = PlaybackState::Paused;
        }
        self.status()
    }

    pub fn stop(&mut self) -> PlayerStatus {
        if let Some(mut session) = self.session.take() {
            session.stop();
        }
        self.state = PlaybackState::Stopped;
        self.status()
    }

    pub fn seek(&mut self, seconds: f64) -> PlayerStatus {
        if let Some(session) = &self.session {
            session.seek(seconds);
        }
        self.status()
    }

    pub fn next(&mut self) -> Result<PlayerStatus, EngineError> {
        let Some(next_idx) = self.next_queue_index() else {
            return Err(EngineError::EmptyQueue);
        };
        self.queue_index = Some(next_idx);
        self.start_current_track()
    }

    pub fn prev(&mut self) -> Result<PlayerStatus, EngineError> {
        if self.queue.is_empty() {
            return Err(EngineError::EmptyQueue);
        }
        let prev_idx = match self.queue_index {
            Some(i) if i > 0 => i - 1,
            Some(0) if self.repeat == RepeatMode::All => self.queue.len() - 1,
            _ => 0,
        };
        self.queue_index = Some(prev_idx);
        self.start_current_track()
    }

    pub fn set_volume(&mut self, volume: u8) -> PlayerStatus {
        self.volume = volume.min(100);
        if let Some(session) = &mut self.session {
            session.set_volume(self.volume, &self.dsp_config);
        }
        self.status()
    }

    fn next_queue_index(&self) -> Option<usize> {
        if self.queue.is_empty() {
            return None;
        }
        match self.repeat {
            RepeatMode::One => self.queue_index.or(Some(0)),
            RepeatMode::All => match self.queue_index {
                Some(i) => Some((i + 1) % self.queue.len()),
                None => Some(0),
            },
            RepeatMode::Off => match self.queue_index {
                Some(i) if i + 1 < self.queue.len() => Some(i + 1),
                _ => None,
            },
        }
    }

    fn arm_next_gapless(&self) {
        let Some(session) = &self.session else {
            return;
        };
        if let Some(next_idx) = self.next_queue_index() {
            if let Some(next_track) = self.queue.get(next_idx) {
                session.queue_gapless(PathBuf::from(&next_track.path));
            }
        }
    }

    fn start_current_track(&mut self) -> Result<PlayerStatus, EngineError> {
        let Some(idx) = self.queue_index else {
            return Err(EngineError::EmptyQueue);
        };
        let Some(track) = self.queue.get(idx) else {
            return Err(EngineError::EmptyQueue);
        };

        if let Some(mut old) = self.session.take() {
            old.stop();
        }

        let session = PlaybackSession::start(
            PathBuf::from(&track.path),
            self.preferred_device.clone(),
            self.volume,
            self.dsp_config.clone(),
        )?;
        self.session = Some(session);
        self.state = PlaybackState::Playing;
        self.arm_next_gapless();
        Ok(self.status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_is_clamped_and_bit_perfect_at_100() {
        let mut engine = PlayerEngine::new(PathBuf::from("/nonexistent/plintha/test"));
        assert_eq!(engine.status().volume, 100);
        assert_eq!(engine.set_volume(150).volume, 100);
        assert_eq!(playback::volume_to_gain(100), 1.0);
        assert_eq!(playback::volume_to_gain(0), 0.0);
        assert!(playback::volume_to_gain(50) < 0.5);
    }

    #[test]
    fn play_on_empty_queue_returns_error() {
        let mut engine = PlayerEngine::new(PathBuf::from("/nonexistent/plintha/test"));
        assert!(matches!(engine.play(), Err(EngineError::EmptyQueue)));
        assert_eq!(engine.status().state, PlaybackState::Stopped);
    }

    #[test]
    fn repeat_mode_next_index_logic() {
        let mut engine = PlayerEngine::new(PathBuf::from("/nonexistent/plintha/test"));
        engine.queue = vec![
            TrackInfo {
                path: "/a.flac".into(),
                title: "A".into(),
                artist: None,
                album: None,
                sample_rate_hz: Some(44100),
                channels: Some(2),
                bits_per_sample: Some(16),
                duration_secs: Some(10.0),
            },
            TrackInfo {
                path: "/b.flac".into(),
                title: "B".into(),
                artist: None,
                album: None,
                sample_rate_hz: Some(44100),
                channels: Some(2),
                bits_per_sample: Some(16),
                duration_secs: Some(10.0),
            },
        ];
        engine.queue_index = Some(1);

        assert_eq!(engine.next_queue_index(), None);
        engine.set_repeat(RepeatMode::All);
        assert_eq!(engine.next_queue_index(), Some(0));
        engine.set_repeat(RepeatMode::One);
        assert_eq!(engine.next_queue_index(), Some(1));
    }

    #[test]
    fn supported_extensions_are_recognized() {
        assert!(library::is_supported_audio(Path::new("song.flac")));
        assert!(library::is_supported_audio(Path::new("track.WAV")));
        assert!(library::is_supported_audio(Path::new("album.m4a")));
        assert!(!library::is_supported_audio(Path::new("cover.jpg")));
    }
}
