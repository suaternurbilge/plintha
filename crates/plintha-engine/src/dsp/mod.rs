pub mod biquad;
pub mod limiter;

pub use biquad::{BiquadFilter, EqBand, FilterKind};
pub use limiter::PeakLimiter;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DspConfig {
    /// Master DSP switch. When false, the entire DSP chain is bypassed (bit-perfect path).
    pub enabled: bool,
    /// Preamp / headroom gain in dB (-12.0 to +6.0).
    pub preamp_db: f32,
    /// Enable parametric EQ stage.
    pub eq_enabled: bool,
    /// Ordered parametric EQ bands.
    pub eq_bands: Vec<EqBand>,
    /// Brickwall limiter at the end of the chain to prevent clipping.
    pub limiter_enabled: bool,
    /// Limiter ceiling in dBFS (default -0.3 dBFS).
    pub limiter_ceiling_db: f32,
}

impl Default for DspConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            preamp_db: 0.0,
            eq_enabled: true,
            eq_bands: vec![
                EqBand {
                    enabled: true,
                    kind: FilterKind::LowShelf,
                    freq_hz: 60.0,
                    gain_db: 0.0,
                    q: 0.707,
                },
                EqBand {
                    enabled: true,
                    kind: FilterKind::Peaking,
                    freq_hz: 250.0,
                    gain_db: 0.0,
                    q: 1.0,
                },
                EqBand {
                    enabled: true,
                    kind: FilterKind::Peaking,
                    freq_hz: 1000.0,
                    gain_db: 0.0,
                    q: 1.0,
                },
                EqBand {
                    enabled: true,
                    kind: FilterKind::Peaking,
                    freq_hz: 4000.0,
                    gain_db: 0.0,
                    q: 1.0,
                },
                EqBand {
                    enabled: true,
                    kind: FilterKind::HighShelf,
                    freq_hz: 12000.0,
                    gain_db: 0.0,
                    q: 0.707,
                },
            ],
            limiter_enabled: true,
            limiter_ceiling_db: -0.3,
        }
    }
}

impl DspConfig {
    /// True if at least one active processing stage modifies PCM samples.
    pub fn is_processing_active(&self) -> bool {
        if !self.enabled {
            return false;
        }
        let has_preamp = self.preamp_db.abs() > 0.01;
        let has_eq = self.eq_enabled
            && self
                .eq_bands
                .iter()
                .any(|b| b.enabled && b.gain_db.abs() > 0.01);
        has_preamp || has_eq || self.limiter_enabled
    }

    pub fn active_stage_names(&self) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let mut stages = Vec::new();
        if self.preamp_db.abs() > 0.01 {
            stages.push(format!("Preamp ({:+.1} dB)", self.preamp_db));
        }
        if self.eq_enabled {
            let active_bands = self
                .eq_bands
                .iter()
                .filter(|b| b.enabled && b.gain_db.abs() > 0.01)
                .count();
            if active_bands > 0 {
                stages.push(format!("Parametric EQ ({active_bands} active bands)"));
            }
        }
        if self.limiter_enabled {
            stages.push(format!("Limiter ({:.1} dBFS)", self.limiter_ceiling_db));
        }
        stages
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PeakMeterReadout {
    pub left_db: f32,
    pub right_db: f32,
}

impl Default for PeakMeterReadout {
    fn default() -> Self {
        Self {
            left_db: -96.0,
            right_db: -96.0,
        }
    }
}

/// Ordered DSP processing chain executed on the decoder thread before the lock-free ring buffer.
/// Order: Preamp → Parametric EQ → Brickwall Limiter → Post-Chain Stereo Peak Meter.
pub struct DspChain {
    config: DspConfig,
    sample_rate: f64,
    channels: usize,
    preamp_linear: f32,
    filters: Vec<BiquadFilter>,
    limiter: PeakLimiter,
}

impl DspChain {
    pub fn new(config: DspConfig, sample_rate: f64, channels: usize) -> Self {
        let mut chain = Self {
            config: config.clone(),
            sample_rate: sample_rate.max(8_000.0),
            channels: channels.max(1),
            preamp_linear: 1.0,
            filters: Vec::new(),
            limiter: PeakLimiter::new(config.limiter_ceiling_db, sample_rate),
        };
        chain.rebuild();
        chain
    }

    pub fn update_config(&mut self, config: DspConfig) {
        self.config = config;
        self.rebuild();
    }

    pub fn reset(&mut self) {
        for f in &mut self.filters {
            f.reset();
        }
        self.limiter.reset();
    }

    fn rebuild(&mut self) {
        self.preamp_linear = 10.0_f32.powf(self.config.preamp_db.clamp(-12.0, 6.0) / 20.0);
        self.filters.clear();
        if self.config.eq_enabled {
            for band in &self.config.eq_bands {
                if band.enabled && band.gain_db.abs() > 0.01 {
                    self.filters
                        .push(BiquadFilter::from_band(band, self.sample_rate, self.channels));
                }
            }
        }
        self.limiter = PeakLimiter::new(self.config.limiter_ceiling_db, self.sample_rate);
    }

    /// Processes interleaved f32 PCM samples in-place and returns the post-chain stereo peak readout.
    /// When `config.enabled == false`, samples are untouched (bit-perfect passthrough) and only metered.
    pub fn process(&mut self, samples: &mut [f32]) -> PeakMeterReadout {
        if self.config.enabled {
            if self.config.preamp_db.abs() > 0.01 {
                for s in samples.iter_mut() {
                    *s *= self.preamp_linear;
                }
            }
            for filter in &mut self.filters {
                filter.process_interleaved(samples, self.channels);
            }
            if self.config.limiter_enabled {
                self.limiter.process_interleaved(samples, self.channels);
            }
        }
        measure_stereo_peak(samples, self.channels)
    }
}

fn measure_stereo_peak(samples: &[f32], channels: usize) -> PeakMeterReadout {
    let ch = channels.max(1);
    let mut max_l = 0.0_f32;
    let mut max_r = 0.0_f32;

    for frame in samples.chunks_exact(ch) {
        let l = frame[0].abs();
        let r = if ch > 1 { frame[1].abs() } else { l };
        if l > max_l {
            max_l = l;
        }
        if r > max_r {
            max_r = r;
        }
    }

    PeakMeterReadout {
        left_db: linear_to_db(max_l),
        right_db: linear_to_db(max_r),
    }
}

fn linear_to_db(v: f32) -> f32 {
    if v <= 1e-5 {
        -96.0
    } else {
        (20.0 * v.log10()).clamp(-96.0, 6.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bypassed_dsp_is_bit_identical() {
        let mut chain = DspChain::new(DspConfig::default(), 48_000.0, 2);
        let original = vec![0.25_f32, -0.5, 0.75, -0.125];
        let mut buf = original.clone();
        let peak = chain.process(&mut buf);
        assert_eq!(buf, original);
        assert!(peak.left_db > -5.0 && peak.left_db < 0.0);
    }

    #[test]
    fn limiter_prevents_clipping_above_ceiling() {
        let cfg = DspConfig {
            enabled: true,
            preamp_db: 6.0,
            eq_enabled: false,
            limiter_enabled: true,
            limiter_ceiling_db: -0.5,
            ..Default::default()
        };
        let ceiling = 10.0_f32.powf(-0.5 / 20.0);
        let mut chain = DspChain::new(cfg, 48_000.0, 2);
        let mut buf = vec![0.9_f32; 256];
        chain.process(&mut buf);
        for s in buf {
            assert!(s.abs() <= ceiling + 1e-4, "sample {s} exceeded ceiling {ceiling}");
        }
    }
}
