pub mod biquad;
pub mod compressor;
pub mod leveller;
pub mod limiter;
pub mod nam_a2;
pub mod r2r;
pub mod tape_gru;

pub use biquad::{BiquadFilter, EqBand, FilterKind};
pub use compressor::{CompressorConfig, StereoCompressor};
pub use leveller::{Leveller, LevellerConfig};
pub use limiter::PeakLimiter;
pub use nam_a2::{StereoTubeProcessor, TubeConfig, TubeModelId};
pub use r2r::{R2rConfig, R2rDacModel, R2rModel};
pub use tape_gru::{TapeConfig, TapeGruProcessor, TapeModelId};

use serde::{Deserialize, Serialize};
use tracing::warn;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DspConfig {
    /// Master DSP switch. When false, the entire DSP chain is bypassed (bit-perfect path).
    pub enabled: bool,
    /// Static ReplayGain / Leveller stage.
    #[serde(default)]
    pub leveller: LevellerConfig,
    /// Preamp / headroom gain in dB (-12.0 to +6.0).
    pub preamp_db: f32,
    /// Enable parametric EQ stage.
    pub eq_enabled: bool,
    /// Ordered parametric EQ bands (default: 10-band ISO octave centers).
    pub eq_bands: Vec<EqBand>,
    /// Stereo-linked soft-knee compressor.
    #[serde(default)]
    pub compressor: CompressorConfig,
    /// Neural magnetic tape saturation (GRU).
    #[serde(default)]
    pub tape: TapeConfig,
    /// Physical resistor-ladder R2R DAC modeling.
    #[serde(default)]
    pub r2r: R2rConfig,
    /// Neural vacuum tube modeling (NAM A2 WaveNet).
    #[serde(default)]
    pub tube: TubeConfig,
    /// User-configurable brickwall limiter.
    pub limiter_enabled: bool,
    /// Limiter ceiling in dBFS (default -0.3 dBFS).
    pub limiter_ceiling_db: f32,
}

pub fn default_10_band_eq() -> Vec<EqBand> {
    vec![
        EqBand { enabled: true, kind: FilterKind::LowShelf, freq_hz: 31.0, gain_db: 0.0, q: 0.707 },
        EqBand { enabled: true, kind: FilterKind::Peaking, freq_hz: 62.0, gain_db: 0.0, q: 1.0 },
        EqBand { enabled: true, kind: FilterKind::Peaking, freq_hz: 125.0, gain_db: 0.0, q: 1.0 },
        EqBand { enabled: true, kind: FilterKind::Peaking, freq_hz: 250.0, gain_db: 0.0, q: 1.0 },
        EqBand { enabled: true, kind: FilterKind::Peaking, freq_hz: 500.0, gain_db: 0.0, q: 1.0 },
        EqBand { enabled: true, kind: FilterKind::Peaking, freq_hz: 1000.0, gain_db: 0.0, q: 1.0 },
        EqBand { enabled: true, kind: FilterKind::Peaking, freq_hz: 2000.0, gain_db: 0.0, q: 1.0 },
        EqBand { enabled: true, kind: FilterKind::Peaking, freq_hz: 4000.0, gain_db: 0.0, q: 1.0 },
        EqBand { enabled: true, kind: FilterKind::Peaking, freq_hz: 8000.0, gain_db: 0.0, q: 1.0 },
        EqBand { enabled: true, kind: FilterKind::HighShelf, freq_hz: 16000.0, gain_db: 0.0, q: 0.707 },
    ]
}

impl Default for DspConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            leveller: LevellerConfig::default(),
            preamp_db: 0.0,
            eq_enabled: true,
            eq_bands: default_10_band_eq(),
            compressor: CompressorConfig::default(),
            tape: TapeConfig::default(),
            r2r: R2rConfig::default(),
            tube: TubeConfig::default(),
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
        let has_leveller = self.leveller.enabled && self.leveller.gain_db.abs() > 0.01;
        let has_preamp = self.preamp_db.abs() > 0.01;
        let has_eq = self.eq_enabled
            && self
                .eq_bands
                .iter()
                .any(|b| b.enabled && b.gain_db.abs() > 0.01);
        has_leveller
            || has_preamp
            || has_eq
            || self.compressor.enabled
            || self.tape.enabled
            || self.r2r.enabled
            || self.tube.enabled
            || self.limiter_enabled
    }

    pub fn active_stage_names(&self) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let mut stages = Vec::new();
        if self.leveller.enabled && self.leveller.gain_db.abs() > 0.01 {
            stages.push(format!("Leveller ({:+.1} dB)", self.leveller.gain_db));
        }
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
                stages.push(format!(
                    "Parametric EQ ({active_bands}/{} bands)",
                    self.eq_bands.len()
                ));
            }
        }
        if self.compressor.enabled {
            stages.push(format!(
                "Compressor ({:.0} dB, {:.1}:1)",
                self.compressor.threshold_db, self.compressor.ratio
            ));
        }
        if self.tape.enabled {
            stages.push(format!("Tape ({})", self.tape.model.display_label()));
        }
        if self.r2r.enabled {
            stages.push(format!("R2R DAC ({})", self.r2r.model.display_label()));
        }
        if self.tube.enabled {
            stages.push(format!("Tube NAM A2 ({})", self.tube.model.display_label()));
        }
        if self.limiter_enabled {
            stages.push(format!("Limiter ({:.1} dBFS)", self.limiter_ceiling_db));
        } else if !stages.is_empty() {
            stages.push("Safety Limiter (-0.3 dBFS)".into());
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
/// Canonical order:
///   Leveller → Preamp → 10-Band EQ → Compressor → Tape Machine (GRU) → R2R DAC → Tube Modeling (NAM A2) → Limiter / Safety Ceiling → Stereo Peak Meter.
pub struct DspChain {
    config: DspConfig,
    sample_rate: f64,
    channels: usize,
    leveller: Leveller,
    preamp_linear: f32,
    filters: Vec<BiquadFilter>,
    compressor: StereoCompressor,
    tape: Option<TapeGruProcessor>,
    r2r: R2rDacModel,
    tube: Option<StereoTubeProcessor>,
    limiter: PeakLimiter,
    safety_limiter: PeakLimiter,
}

impl DspChain {
    pub fn new(config: DspConfig, sample_rate: f64, channels: usize) -> Self {
        let mut chain = Self {
            leveller: Leveller::new(&config.leveller),
            preamp_linear: 1.0,
            filters: Vec::new(),
            compressor: StereoCompressor::new(&config.compressor, sample_rate),
            tape: None,
            r2r: R2rDacModel::new(&config.r2r, sample_rate, channels),
            tube: None,
            limiter: PeakLimiter::new(config.limiter_ceiling_db, sample_rate),
            safety_limiter: PeakLimiter::new(-0.3, sample_rate),
            config,
            sample_rate: sample_rate.max(8_000.0),
            channels: channels.max(1),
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
        self.compressor.reset();
        if let Some(tape) = &mut self.tape {
            tape.reset();
        }
        self.r2r.reset();
        if let Some(tube) = &mut self.tube {
            tube.reset();
        }
        self.limiter.reset();
        self.safety_limiter.reset();
    }

    fn rebuild(&mut self) {
        self.leveller = Leveller::new(&self.config.leveller);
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
        self.compressor = StereoCompressor::new(&self.config.compressor, self.sample_rate);
        self.r2r = R2rDacModel::new(&self.config.r2r, self.sample_rate, self.channels);
        self.limiter = PeakLimiter::new(self.config.limiter_ceiling_db, self.sample_rate);
        self.safety_limiter = PeakLimiter::new(-0.3, self.sample_rate);

        // Lazily load and cache Tape GRU processor only when enabled
        if self.config.enabled && self.config.tape.enabled {
            let needs_reload = self
                .tape
                .as_ref()
                .map(|t| t.model_id != self.config.tape.model)
                .unwrap_or(true);
            if needs_reload {
                match TapeGruProcessor::from_config(&self.config.tape) {
                    Ok(proc) => self.tape = Some(proc),
                    Err(err) => {
                        warn!("Failed to load Tape GRU model: {err}");
                        self.tape = None;
                    }
                }
            } else if let Some(tape) = &mut self.tape {
                tape.set_wet_mix(self.config.tape.wet_mix);
            }
        } else {
            self.tape = None;
        }

        // Lazily load and cache Tube NAM A2 processor only when enabled
        if self.config.enabled && self.config.tube.enabled {
            let needs_reload = self
                .tube
                .as_ref()
                .map(|t| t.model_id != self.config.tube.model)
                .unwrap_or(true);
            if needs_reload {
                match StereoTubeProcessor::from_config(&self.config.tube) {
                    Ok(proc) => self.tube = Some(proc),
                    Err(err) => {
                        warn!("Failed to load Tube NAM A2 model: {err}");
                        self.tube = None;
                    }
                }
            } else if let Some(tube) = &mut self.tube {
                tube.set_wet_mix(self.config.tube.wet_mix);
            }
        } else {
            self.tube = None;
        }
    }

    /// Processes interleaved f32 PCM samples in-place and returns the post-chain stereo peak readout.
    /// When `config.enabled == false`, samples are untouched (bit-perfect passthrough) and only metered.
    pub fn process(&mut self, samples: &mut [f32]) -> PeakMeterReadout {
        if self.config.enabled {
            let mut modified = false;

            if self.leveller.is_active() {
                self.leveller.process_interleaved(samples);
                modified = true;
            }
            if self.config.preamp_db.abs() > 0.01 {
                for s in samples.iter_mut() {
                    *s *= self.preamp_linear;
                }
                modified = true;
            }
            if !self.filters.is_empty() {
                for filter in &mut self.filters {
                    filter.process_interleaved(samples, self.channels);
                }
                modified = true;
            }
            if self.config.compressor.enabled {
                self.compressor.process_interleaved(samples, self.channels);
                modified = true;
            }
            if let Some(tape) = &mut self.tape {
                tape.process_interleaved(samples, self.channels);
                modified = true;
            }
            if self.config.r2r.enabled {
                self.r2r.process_interleaved(samples, self.channels);
                modified = true;
            }
            if let Some(tube) = &mut self.tube {
                tube.process_interleaved(samples, self.channels);
                modified = true;
            }

            if self.config.limiter_enabled {
                self.limiter.process_interleaved(samples, self.channels);
            } else if modified {
                self.safety_limiter
                    .process_interleaved(samples, self.channels);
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
    fn early_return_limiter_is_bit_identical_below_ceiling() {
        let mut limiter = PeakLimiter::new(-0.3, 48_000.0);
        let original = vec![0.1_f32, -0.2, 0.3, -0.4];
        let mut buf = original.clone();
        limiter.process_interleaved(&mut buf, 2);
        assert_eq!(buf, original);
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
            assert!(
                s.abs() <= ceiling + 1e-4,
                "sample {s} exceeded ceiling {ceiling}"
            );
        }
    }

    #[test]
    fn compressor_attenuates_loud_signal_and_spares_quiet_signal() {
        let cfg = CompressorConfig {
            enabled: true,
            threshold_db: -12.0,
            ratio: 4.0,
            knee_db: 2.0,
            attack_ms: 1.0,
            release_ms: 50.0,
            makeup_db: 0.0,
        };
        let mut comp = StereoCompressor::new(&cfg, 48_000.0);
        let mut quiet = vec![0.05_f32; 256];
        comp.process_interleaved(&mut quiet, 2);
        assert!((quiet[200] - 0.05).abs() < 1e-4);

        let mut loud = vec![0.8_f32; 1024];
        comp.process_interleaved(&mut loud, 2);
        assert!(loud[1000] < 0.5, "expected compression, got {}", loud[1000]);
    }

    #[test]
    fn leveller_applies_gain_and_bypasses_at_zero() {
        let off = Leveller::new(&LevellerConfig {
            enabled: true,
            gain_db: 0.0,
        });
        assert!(!off.is_active());

        let minus_6db = Leveller::new(&LevellerConfig {
            enabled: true,
            gain_db: -6.0206,
        });
        let mut buf = vec![1.0_f32, -1.0];
        minus_6db.process_interleaved(&mut buf);
        assert!((buf[0] - 0.5).abs() < 1e-3);
    }

    #[test]
    fn r2r_handles_full_scale_extremes_and_models_differ() {
        let input = vec![-1.0_f32, 1.0, 0.25, -0.25, 0.0, -0.5, 0.5, 0.001];

        let mut out_precise = input.clone();
        R2rDacModel::new(
            &R2rConfig {
                enabled: true,
                model: R2rModel::Precise,
            },
            48_000.0,
            2,
        )
        .process_interleaved(&mut out_precise, 2);

        let mut out_warm = input.clone();
        R2rDacModel::new(
            &R2rConfig {
                enabled: true,
                model: R2rModel::Warm,
            },
            48_000.0,
            2,
        )
        .process_interleaved(&mut out_warm, 2);

        let mut out_vintage = input.clone();
        R2rDacModel::new(
            &R2rConfig {
                enabled: true,
                model: R2rModel::Vintage,
            },
            48_000.0,
            2,
        )
        .process_interleaved(&mut out_vintage, 2);

        for s in out_precise
            .iter()
            .chain(out_warm.iter())
            .chain(out_vintage.iter())
        {
            assert!(s.is_finite(), "non-finite R2R sample output");
        }
        assert_ne!(out_precise, out_warm);
        assert_ne!(out_warm, out_vintage);
    }

    #[test]
    fn nam_a2_loads_embedded_12ax7a_and_processes_audio() {
        let mut tube = StereoTubeProcessor::from_config(&TubeConfig {
            enabled: true,
            model: TubeModelId::Tube12ax7a,
            wet_mix: 0.75,
        })
        .expect("embedded 12ax7a.nam should load");

        let frames = 512;
        let mut buf = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = 0.25 * (2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48_000.0).sin();
            buf.push(s);
            buf.push(s);
        }
        tube.process_interleaved(&mut buf, 2);

        let mut energy = 0.0_f32;
        for f in 0..frames {
            let l = buf[f * 2];
            let r = buf[f * 2 + 1];
            assert!(l.is_finite() && r.is_finite());
            assert!((l - r).abs() < 1e-6, "stereo L/R mismatch at frame {f}");
            energy += l * l;
        }
        assert!(energy > 0.1, "expected non-zero tube output energy");
    }

    #[test]
    fn tape_gru_loads_embedded_revox_and_processes_audio() {
        let mut tape = TapeGruProcessor::from_config(&TapeConfig {
            enabled: true,
            model: TapeModelId::Revox75ips,
            wet_mix: 0.75,
        })
        .expect("embedded revox-7_5ips.ntape should load");

        let frames = 512;
        let mut buf = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = 0.25 * (2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48_000.0).sin();
            buf.push(s);
            buf.push(s);
        }
        tape.process_interleaved(&mut buf, 2);

        let mut energy = 0.0_f32;
        for f in 0..frames {
            let l = buf[f * 2];
            let r = buf[f * 2 + 1];
            assert!(l.is_finite() && r.is_finite());
            assert!((l - r).abs() < 1e-6, "stereo L/R mismatch at frame {f}");
            energy += l * l;
        }
        assert!(energy > 0.1, "expected non-zero tape output energy");
    }
}
