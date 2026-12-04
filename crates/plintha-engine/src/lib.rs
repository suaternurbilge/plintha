pub mod library;
pub mod playback;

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerStatus {
    pub state: PlaybackState,
    pub volume: u8,
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub current_track: Option<TrackInfo>,
    pub queue_len: usize,
    pub queue_index: Option<usize>,
    pub output_device: Option<String>,
}

pub struct PlayerEngine {
    state: PlaybackState,
    volume: u8,
    music_dir: PathBuf,
    library: Vec<TrackInfo>,
    queue: Vec<TrackInfo>,
    queue_index: Option<usize>,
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
            volume: 80,
            music_dir,
            library,
            queue,
            queue_index: None,
            session: None,
        }
    }

    pub fn music_dir(&self) -> &Path {
        &self.music_dir
    }

    pub fn library(&self) -> &[TrackInfo] {
        &self.library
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

    pub fn status(&mut self) -> PlayerStatus {
        // Auto-advance if current track finished playing
        if self.state == PlaybackState::Playing {
            if let Some(session) = &self.session {
                if session.is_finished() {
                    if self.next().is_err() {
                        self.stop();
                    }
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
        let output_device = self.session.as_ref().map(|s| s.device_name.clone());

        PlayerStatus {
            state: self.state,
            volume: self.volume,
            position_secs,
            duration_secs,
            current_track,
            queue_len: self.queue.len(),
            queue_index: self.queue_index,
            output_device,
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

    pub fn next(&mut self) -> Result<PlayerStatus, EngineError> {
        if self.queue.is_empty() {
            return Err(EngineError::EmptyQueue);
        }
        let next_idx = match self.queue_index {
            Some(i) if i + 1 < self.queue.len() => i + 1,
            _ => return Err(EngineError::EmptyQueue),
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
            _ => 0,
        };
        self.queue_index = Some(prev_idx);
        self.start_current_track()
    }

    pub fn set_volume(&mut self, volume: u8) -> PlayerStatus {
        self.volume = volume.min(100);
        if let Some(session) = &self.session {
            session.set_volume(self.volume);
        }
        self.status()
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

        let session = PlaybackSession::start(PathBuf::from(&track.path), self.volume)?;
        self.session = Some(session);
        self.state = PlaybackState::Playing;
        Ok(self.status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_is_clamped_to_100() {
        let mut engine = PlayerEngine::new(PathBuf::from("/nonexistent/plintha/test"));
        let status = engine.set_volume(150);
        assert_eq!(status.volume, 100);
    }

    #[test]
    fn play_on_empty_queue_returns_error() {
        let mut engine = PlayerEngine::new(PathBuf::from("/nonexistent/plintha/test"));
        assert!(matches!(engine.play(), Err(EngineError::EmptyQueue)));
        assert_eq!(engine.status().state, PlaybackState::Stopped);
    }

    #[test]
    fn supported_extensions_are_recognized() {
        assert!(library::is_supported_audio(Path::new("song.flac")));
        assert!(library::is_supported_audio(Path::new("track.WAV")));
        assert!(library::is_supported_audio(Path::new("album.m4a")));
        assert!(!library::is_supported_audio(Path::new("cover.jpg")));
    }
}
