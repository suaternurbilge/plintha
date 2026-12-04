use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum R2rModel {
    /// Sign-magnitude laser-trimmed 20-bit ladder (PCM1704-style).
    Precise,
    /// Discrete 0.03% resistor offset-binary 20-bit ladder.
    Warm,
    /// 16-bit non-oversampling offset-binary ladder (TDA1541 era) + NOS sinc roll-off.
    Vintage,
}

impl Default for R2rModel {
    fn default() -> Self {
        Self::Precise
    }
}

impl R2rModel {
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Precise => "Precise",
            Self::Warm => "Warm",
            Self::Vintage => "Vintage",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct R2rConfig {
    pub enabled: bool,
    pub model: R2rModel,
}

impl Default for R2rConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: R2rModel::Precise,
        }
    }
}

/// Deterministic fixed-seed SplitMix64 PRNG for resistor-ladder tolerance initialization.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1_u64 << 53) as f64))
    }

    fn next_gaussian(&mut self) -> f64 {
        let u1 = self.next_unit().max(1e-300);
        let u2 = self.next_unit();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }
}

#[derive(Debug, Clone)]
struct R2rLadder {
    bits: u32,
    sign_magnitude: bool,
    low_bits: u32,
    full_scale: f32,
    low_error: Vec<f32>,
    high_error: Vec<f32>,
}

impl R2rLadder {
    fn for_model(model: R2rModel) -> Self {
        match model {
            R2rModel::Precise => Self::build(20, true, 1e-5, 0x9E37_79B9_7F4A_7C15),
            R2rModel::Warm => Self::build(20, false, 3e-4, 0xC2B2_AE3D_27D4_EB4F),
            R2rModel::Vintage => Self::build(16, false, 1.5e-3, 0x1656_67B1_9E37_79F9),
        }
    }

    fn build(bits: u32, sign_magnitude: bool, sigma: f64, seed: u64) -> Self {
        const TRIMMED_TOP_BITS: u32 = 4;
        const TRIM_FACTOR: f64 = 0.1;

        let full_scale = (1_u32 << (bits - 1)) as f32;
        let ladder_bits = if sign_magnitude { bits - 1 } else { bits };
        let low_bits = ladder_bits / 2;
        let high_bits = ladder_bits - low_bits;

        let mut rng = SplitMix64::new(seed);
        let mut mismatch = vec![0.0_f64; ladder_bits as usize];
        for (b, slot) in mismatch.iter_mut().enumerate() {
            let trimmed = (b as u32) >= ladder_bits.saturating_sub(TRIMMED_TOP_BITS);
            let scale = if trimmed { TRIM_FACTOR } else { 1.0 };
            *slot = rng.next_gaussian() * sigma * scale;
        }

        let norm_scale = 1.0 / ((1_u32 << (bits - 1)) as f64);
        let low_error = Self::build_table(0, low_bits, &mismatch, norm_scale);
        let high_error = Self::build_table(low_bits, high_bits, &mismatch, norm_scale);

        Self {
            bits,
            sign_magnitude,
            low_bits,
            full_scale,
            low_error,
            high_error,
        }
    }

    fn build_table(bit_offset: u32, width: u32, mismatch: &[f64], norm_scale: f64) -> Vec<f32> {
        let size = 1_usize << width;
        let mut table = Vec::with_capacity(size);
        for code in 0..size {
            let mut err = 0.0_f64;
            for b in 0..width {
                if (code & (1_usize << b)) != 0 {
                    let bit = (bit_offset + b) as usize;
                    err += ((1_u32 << bit) as f64) * mismatch[bit];
                }
            }
            table.push((err * norm_scale) as f32);
        }
        table
    }

    fn convert_in_place(&self, samples: &mut [f32]) {
        let fs = self.full_scale;
        let offset = 1_i32 << (self.bits - 1);
        let max_code = offset - 1;
        let min_code = if self.sign_magnitude { -max_code } else { -offset };
        let low_mask = (1_i32 << self.low_bits) - 1;

        for s in samples.iter_mut() {
            let raw = (*s * fs).round();
            let code = if raw >= max_code as f32 {
                max_code
            } else if raw <= min_code as f32 {
                min_code
            } else {
                raw as i32
            };

            let ideal = (code as f32) / fs;
            let err = if self.sign_magnitude {
                let mag = code.abs();
                let hi = (mag >> self.low_bits) as usize;
                let lo = (mag & low_mask) as usize;
                let e = self.high_error[hi] + self.low_error[lo];
                if code < 0 { -e } else { e }
            } else {
                let u = code + offset;
                let hi = (u >> self.low_bits) as usize;
                let lo = (u & low_mask) as usize;
                self.high_error[hi] + self.low_error[lo]
            };

            *s = ideal + err;
        }
    }
}

/// Physical resistor-ladder DAC model with 5 Hz DC coupling and Vintage NOS roll-off FIR.
#[derive(Debug, Clone)]
pub struct R2rDacModel {
    model: R2rModel,
    ladder: R2rLadder,
    dc_r: f32,
    dc_x_prev: Vec<f32>,
    dc_y_prev: Vec<f32>,
    nos_c: f32,
    nos_centre: f32,
    nos_x1: Vec<f32>,
    nos_x2: Vec<f32>,
}

impl R2rDacModel {
    pub fn new(cfg: &R2rConfig, sample_rate: f64, channels: usize) -> Self {
        let sr = sample_rate.max(8_000.0);
        let ch = channels.max(1);

        // ~5 Hz one-pole DC coupling high-pass
        let dc_r = (1.0 - 2.0 * PI * 5.0 / sr) as f32;

        // Symmetric 3-tap FIR [c, 1 - 2c, c] fitted to sinc(f/fs) at 0.45 * fs for NOS mode
        let x = PI * 0.45;
        let sinc_at_fit = x.sin() / x;
        let cos_w = (2.0 * PI * 0.45).cos();
        let nos_c = ((1.0 - sinc_at_fit) / (2.0 - 2.0 * cos_w)) as f32;
        let nos_centre = 1.0 - 2.0 * nos_c;

        Self {
            model: cfg.model,
            ladder: R2rLadder::for_model(cfg.model),
            dc_r,
            dc_x_prev: vec![0.0; ch],
            dc_y_prev: vec![0.0; ch],
            nos_c,
            nos_centre,
            nos_x1: vec![0.0; ch],
            nos_x2: vec![0.0; ch],
        }
    }

    pub fn reset(&mut self) {
        self.dc_x_prev.fill(0.0);
        self.dc_y_prev.fill(0.0);
        self.nos_x1.fill(0.0);
        self.nos_x2.fill(0.0);
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        if samples.is_empty() {
            return;
        }
        let ch_count = channels.max(1).min(self.dc_x_prev.len());

        self.ladder.convert_in_place(samples);

        // 5 Hz DC coupling blocker per channel
        let r = self.dc_r;
        for frame in samples.chunks_exact_mut(channels.max(1)) {
            for ch in 0..ch_count {
                let x = frame[ch];
                let y = x - self.dc_x_prev[ch] + r * self.dc_y_prev[ch];
                self.dc_x_prev[ch] = x;
                self.dc_y_prev[ch] = y;
                frame[ch] = y;
            }
        }

        // Vintage NOS zero-order-hold reconstruction roll-off filter
        if self.model == R2rModel::Vintage {
            let c = self.nos_c;
            let centre = self.nos_centre;
            for frame in samples.chunks_exact_mut(channels.max(1)) {
                for ch in 0..ch_count {
                    let x0 = frame[ch];
                    let x1 = self.nos_x1[ch];
                    let x2 = self.nos_x2[ch];
                    frame[ch] = c * x0 + centre * x1 + c * x2;
                    self.nos_x2[ch] = x1;
                    self.nos_x1[ch] = x0;
                }
            }
        }
    }
}
