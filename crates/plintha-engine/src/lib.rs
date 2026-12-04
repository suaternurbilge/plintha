use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::Path;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("failed to open audio file: {0}")]
    Io(#[from] std::io::Error),
    #[error("unsupported or invalid audio format: {0}")]
    Decode(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub path: String,
    pub title: String,
    pub sample_rate_hz: Option<u32>,
    pub channels: Option<usize>,
    pub bits_per_sample: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerStatus {
    pub state: PlaybackState,
    pub volume: u8,
    pub current_track: Option<TrackInfo>,
}

#[derive(Debug)]
pub struct PlayerEngine {
    status: PlayerStatus,
}

impl Default for PlayerEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerEngine {
    pub fn new() -> Self {
        Self {
            status: PlayerStatus {
                state: PlaybackState::Stopped,
                volume: 80,
                current_track: None,
            },
        }
    }

    pub fn status(&self) -> PlayerStatus {
        self.status.clone()
    }

    pub fn play(&mut self) -> PlayerStatus {
        self.status.state = PlaybackState::Playing;
        self.status()
    }

    pub fn pause(&mut self) -> PlayerStatus {
        if self.status.state == PlaybackState::Playing {
            self.status.state = PlaybackState::Paused;
        }
        self.status()
    }

    pub fn stop(&mut self) -> PlayerStatus {
        self.status.state = PlaybackState::Stopped;
        self.status()
    }

    pub fn set_volume(&mut self, volume: u8) -> PlayerStatus {
        self.status.volume = volume.min(100);
        self.status()
    }

    pub fn probe_track(path: &Path) -> Result<TrackInfo, EngineError> {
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

        let params = &track.codec_params;
        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown Track")
            .to_string();

        Ok(TrackInfo {
            path: path.display().to_string(),
            title,
            sample_rate_hz: params.sample_rate,
            channels: params.channels.map(|c| c.count()),
            bits_per_sample: params.bits_per_sample,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_is_clamped_to_100() {
        let mut engine = PlayerEngine::new();
        let status = engine.set_volume(150);
        assert_eq!(status.volume, 100);
    }

    #[test]
    fn playback_state_transitions() {
        let mut engine = PlayerEngine::new();
        assert_eq!(engine.status().state, PlaybackState::Stopped);

        assert_eq!(engine.play().state, PlaybackState::Playing);
        assert_eq!(engine.pause().state, PlaybackState::Paused);
        assert_eq!(engine.stop().state, PlaybackState::Stopped);
    }
}
