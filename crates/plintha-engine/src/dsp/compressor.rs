use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompressorConfig {
    pub enabled: bool,
    /// Threshold in dBFS (-40.0 to 0.0).
    pub threshold_db: f32,
    /// Compression ratio (1.0 to 20.0).
    pub ratio: f32,
    /// Soft knee width in dB (0.0 to 12.0).
    pub knee_db: f32,
    /// Attack time in milliseconds (0.5 to 100.0).
    pub attack_ms: f32,
    /// Release time in milliseconds (10.0 to 1000.0).
    pub release_ms: f32,
    /// Output makeup gain in dB (-6.0 to +18.0).
    pub makeup_db: f32,
}

impl Default for CompressorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: -18.0,
            ratio: 3.0,
            knee_db: 6.0,
            attack_ms: 10.0,
            release_ms: 120.0,
            makeup_db: 0.0,
        }
    }
}

/// Stereo-linked feed-forward soft-knee compressor with high-sample-rate envelope decimation.
#[derive(Debug, Clone)]
pub struct StereoCompressor {
    threshold_db: f32,
    ratio: f32,
    knee_db: f32,
    makeup_linear: f32,
    attack_coeff: f32,
    release_coeff: f32,
    decimation: usize,
    envelope: f32,
    current_gain: f32,
}

impl StereoCompressor {
    pub fn new(cfg: &CompressorConfig, sample_rate: f64) -> Self {
        let sr = sample_rate.max(8_000.0);
        // Decimate envelope updates at hi-res rates (88.2kHz+: 4x, 176.4kHz+: 8x)
        let decimation = if sr >= 176_000.0 {
            8
        } else if sr >= 88_000.0 {
            4
        } else {
            1
        };
        let eff_sr = (sr / decimation as f64) as f32;

        let attack_s = cfg.attack_ms.clamp(0.5, 100.0) * 0.001;
        let release_s = cfg.release_ms.clamp(10.0, 1000.0) * 0.001;

        Self {
            threshold_db: cfg.threshold_db.clamp(-40.0, 0.0),
            ratio: cfg.ratio.clamp(1.0, 20.0),
            knee_db: cfg.knee_db.clamp(0.0, 12.0),
            makeup_linear: 10.0_f32.powf(cfg.makeup_db.clamp(-6.0, 18.0) / 20.0),
            attack_coeff: (-1.0 / (attack_s * eff_sr)).exp(),
            release_coeff: (-1.0 / (release_s * eff_sr)).exp(),
            decimation,
            envelope: 0.0,
            current_gain: 1.0,
        }
    }

    pub fn reset(&mut self) {
        self.envelope = 0.0;
        self.current_gain = 1.0;
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        let ch = channels.max(1);
        let half_knee = self.knee_db * 0.5;
        let inv_ratio_delta = (1.0 / self.ratio) - 1.0;

        for (frame_idx, frame) in samples.chunks_exact_mut(ch).enumerate() {
            if frame_idx % self.decimation == 0 {
                let mut peak = 0.0_f32;
                for &s in frame.iter() {
                    let a = s.abs();
                    if a > peak {
                        peak = a;
                    }
                }

                if peak > self.envelope {
                    self.envelope =
                        self.attack_coeff * self.envelope + (1.0 - self.attack_coeff) * peak;
                } else {
                    self.envelope =
                        self.release_coeff * self.envelope + (1.0 - self.release_coeff) * peak;
                }

                let env_db = if self.envelope <= 1e-6 {
                    -120.0
                } else {
                    20.0 * self.envelope.log10()
                };

                let over_db = env_db - self.threshold_db;
                let reduction_db = if self.knee_db > 0.01 && over_db.abs() < half_knee {
                    let x = over_db + half_knee;
                    inv_ratio_delta * (x * x) / (2.0 * self.knee_db)
                } else if over_db > 0.0 {
                    over_db * inv_ratio_delta
                } else {
                    0.0
                };

                self.current_gain = 10.0_f32.powf(reduction_db / 20.0) * self.makeup_linear;
            }

            let g = self.current_gain;
            for s in frame.iter_mut() {
                *s *= g;
            }
        }
    }
}
