use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevellerConfig {
    pub enabled: bool,
    /// Static track/album ReplayGain offset in dB (-20.0 to +20.0).
    pub gain_db: f32,
}

impl Default for LevellerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            gain_db: 0.0,
        }
    }
}

/// Static ReplayGain leveller with automatic unity bypass (within 0.001 of 1.0).
#[derive(Debug, Clone)]
pub struct Leveller {
    gain_linear: f32,
    bypass: bool,
}

impl Leveller {
    pub fn new(cfg: &LevellerConfig) -> Self {
        if !cfg.enabled {
            return Self {
                gain_linear: 1.0,
                bypass: true,
            };
        }
        let g = 10.0_f32.powf(cfg.gain_db.clamp(-20.0, 20.0) / 20.0);
        Self {
            gain_linear: g,
            bypass: (g - 1.0).abs() <= 0.001,
        }
    }

    pub fn is_active(&self) -> bool {
        !self.bypass
    }

    pub fn process_interleaved(&self, samples: &mut [f32]) {
        if self.bypass {
            return;
        }
        let g = self.gain_linear;
        for s in samples.iter_mut() {
            *s *= g;
        }
    }
}
