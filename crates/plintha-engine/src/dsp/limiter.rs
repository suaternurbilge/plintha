/// Stereo-linked smooth peak limiter placed at the end of the DSP chain
/// to prevent downstream digital clipping when EQ, preamp, or compressor boosts gain.
/// Uses an early-return bit-perfect fast path when the entire block sits below ceiling.
#[derive(Debug, Clone)]
pub struct PeakLimiter {
    ceiling_linear: f32,
    envelope: f32,
    attack_coeff: f32,
    release_coeff: f32,
}

impl PeakLimiter {
    pub fn new(ceiling_db: f32, sample_rate: f64) -> Self {
        let sr = sample_rate.max(8_000.0) as f32;
        let ceiling_linear = 10.0_f32.powf(ceiling_db.clamp(-24.0, -0.1) / 20.0);
        // Fast 0.2ms attack, smooth 80ms release
        let attack_coeff = (-1.0 / (0.0002 * sr)).exp();
        let release_coeff = (-1.0 / (0.080 * sr)).exp();
        Self {
            ceiling_linear,
            envelope: 0.0,
            attack_coeff,
            release_coeff,
        }
    }

    pub fn reset(&mut self) {
        self.envelope = 0.0;
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        if self.envelope <= self.ceiling_linear {
            let mut block_peak = 0.0_f32;
            for &s in samples.iter() {
                let a = s.abs();
                if a > block_peak {
                    block_peak = a;
                }
            }
            if block_peak <= self.ceiling_linear {
                self.envelope = 0.0;
                return;
            }
        }

        let ch = channels.max(1);
        for frame in samples.chunks_exact_mut(ch) {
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

            let gain = if self.envelope > self.ceiling_linear {
                self.ceiling_linear / self.envelope
            } else {
                1.0
            };

            for s in frame.iter_mut() {
                *s = (*s * gain).clamp(-self.ceiling_linear, self.ceiling_linear);
            }
        }
    }
}
