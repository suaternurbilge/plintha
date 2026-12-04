use crate::EngineError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TapeModelId {
    #[serde(rename = "revox_7_5ips")]
    Revox75ips,
    #[serde(rename = "studer_15ips")]
    Studer15ips,
    #[serde(rename = "cassette_cro2")]
    CassetteCro2,
    #[serde(rename = "cassette_metal")]
    CassetteMetal,
}

impl Default for TapeModelId {
    fn default() -> Self {
        Self::Revox75ips
    }
}

impl TapeModelId {
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Revox75ips => "Revox 7.5 ips",
            Self::Studer15ips => "Studer 15 ips",
            Self::CassetteCro2 => "Cassette CrO2",
            Self::CassetteMetal => "Cassette Metal",
        }
    }

    pub fn embedded_json(self) -> &'static str {
        match self {
            Self::Revox75ips => include_str!("../../../../assets/models/tapes/revox-7_5ips.ntape"),
            Self::Studer15ips => include_str!("../../../../assets/models/tapes/studer-15ips.ntape"),
            Self::CassetteCro2 => include_str!("../../../../assets/models/tapes/cassette-cro2.ntape"),
            Self::CassetteMetal => include_str!("../../../../assets/models/tapes/cassette-metal.ntape"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TapeConfig {
    pub enabled: bool,
    pub model: TapeModelId,
    /// Parallel wet/dry blend (0.0 = dry, 1.0 = 100% tape). Default: 0.75.
    pub wet_mix: f32,
}

impl Default for TapeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: TapeModelId::Revox75ips,
            wet_mix: 0.75,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NtapeJson {
    hidden_size: usize,
    input_scale: f32,
    output_scale: f32,
    weights: NtapeWeightsJson,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NtapeWeightsJson {
    #[serde(rename = "weightIH")]
    weight_ih: Vec<f32>,
    #[serde(rename = "weightHH")]
    weight_hh: Vec<f32>,
    #[serde(rename = "biasIH")]
    bias_ih: Vec<f32>,
    #[serde(rename = "biasHH")]
    bias_hh: Vec<f32>,
    output_weight: Vec<f32>,
    output_bias: Vec<f32>,
}

#[inline]
fn fast_tanh(v: f32) -> f32 {
    if v >= 4.5 {
        return 1.0;
    }
    if v <= -4.5 {
        return -1.0;
    }
    let v2 = v * v;
    v * (27.0 + v2) / (27.0 + 9.0 * v2)
}

#[inline]
fn fast_sigmoid(v: f32) -> f32 {
    if v >= 9.0 {
        return 1.0;
    }
    if v <= -9.0 {
        return 0.0;
    }
    0.5 + 0.5 * fast_tanh(0.5 * v)
}

/// Pure-Rust stereo-packed Neural Tape GRU processor supporting any `hiddenSize` (e.g. H=32 or H=64).
/// Dual-channel packing processes Left and Right simultaneously per sample, halving `weight_hh` bandwidth.
pub struct TapeGruProcessor {
    pub model_id: TapeModelId,
    hidden_size: usize,
    input_scale: f32,
    output_scale: f32,
    output_bias: f32,
    weight_ih: Vec<f32>,
    /// Pre-transposed `[prev][3*H]` for contiguous vector accumulation.
    weight_hh_t: Vec<f32>,
    bias_ih: Vec<f32>,
    bias_hh: Vec<f32>,
    output_weight: Vec<f32>,
    hidden_l: Vec<f32>,
    hidden_r: Vec<f32>,
    rec_l: Vec<f32>,
    rec_r: Vec<f32>,
    wet_mix: f32,
}

impl TapeGruProcessor {
    pub fn from_config(cfg: &TapeConfig) -> Result<Self, EngineError> {
        let mut proc = Self::from_json(cfg.model, cfg.model.embedded_json())?;
        proc.set_wet_mix(cfg.wet_mix);
        Ok(proc)
    }

    pub fn from_json(model_id: TapeModelId, json_str: &str) -> Result<Self, EngineError> {
        let parsed: NtapeJson = serde_json::from_str(json_str)
            .map_err(|e| EngineError::Decode(format!("invalid .ntape JSON: {e}")))?;

        let h = parsed.hidden_size;
        let gates = 3 * h;
        let w = parsed.weights;

        if h == 0
            || h > 512
            || w.weight_ih.len() != gates
            || w.weight_hh.len() != gates * h
            || w.bias_ih.len() != gates
            || w.bias_hh.len() != gates
            || w.output_weight.len() != h
            || w.output_bias.is_empty()
        {
            return Err(EngineError::Decode(
                "invalid .ntape GRU weight dimensions".into(),
            ));
        }

        // Transpose PyTorch weightHH [3*H, H] -> [H, 3*H]
        let mut weight_hh_t = vec![0.0_f32; gates * h];
        for gate_unit in 0..gates {
            for prev in 0..h {
                weight_hh_t[prev * gates + gate_unit] = w.weight_hh[gate_unit * h + prev];
            }
        }

        let mut proc = Self {
            model_id,
            hidden_size: h,
            input_scale: parsed.input_scale,
            output_scale: parsed.output_scale,
            output_bias: w.output_bias[0],
            weight_ih: w.weight_ih,
            weight_hh_t,
            bias_ih: w.bias_ih,
            bias_hh: w.bias_hh,
            output_weight: w.output_weight,
            hidden_l: vec![0.0; h],
            hidden_r: vec![0.0; h],
            rec_l: vec![0.0; gates],
            rec_r: vec![0.0; gates],
            wet_mix: 0.75,
        };
        proc.prewarm();
        Ok(proc)
    }

    pub fn set_wet_mix(&mut self, wet_mix: f32) {
        self.wet_mix = wet_mix.clamp(0.0, 1.0);
    }

    pub fn reset(&mut self) {
        self.hidden_l.fill(0.0);
        self.hidden_r.fill(0.0);
        self.prewarm();
    }

    fn prewarm(&mut self) {
        let mut silence = [0.0_f32; 2048];
        self.process_stereo_raw(&mut silence, 2, false);
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        self.process_stereo_raw(samples, channels, true);
    }

    fn process_stereo_raw(&mut self, samples: &mut [f32], channels: usize, blend_wet: bool) {
        let ch = channels.max(1);
        let h = self.hidden_size;
        let gates = 3 * h;
        let wet = if blend_wet { self.wet_mix } else { 1.0 };
        let dry = 1.0 - wet;

        if ch == 1 {
            for s in samples.iter_mut() {
                let wet_out = self.step_mono(*s);
                *s = *s * dry + wet_out * wet;
            }
            return;
        }

        for frame in samples.chunks_exact_mut(ch) {
            let xl = frame[0] * self.input_scale;
            let xr = frame[1] * self.input_scale;

            self.rec_l.fill(0.0);
            self.rec_r.fill(0.0);

            // Stereo dual-channel pack: read each W_hh row once, update both L and R
            for prev in 0..h {
                let hl = self.hidden_l[prev];
                let hr = self.hidden_r[prev];
                let w_row = &self.weight_hh_t[prev * gates..(prev + 1) * gates];
                for u in 0..gates {
                    let w = w_row[u];
                    self.rec_l[u] += w * hl;
                    self.rec_r[u] += w * hr;
                }
            }

            let mut out_l = self.output_bias;
            let mut out_r = self.output_bias;

            for u in 0..h {
                // PyTorch GRU gate order: reset (0..H), update (H..2H), new (2H..3H)
                let b_r = self.bias_ih[u] + self.bias_hh[u];
                let r_l = fast_sigmoid(b_r + self.weight_ih[u] * xl + self.rec_l[u]);
                let r_r = fast_sigmoid(b_r + self.weight_ih[u] * xr + self.rec_r[u]);

                let b_z = self.bias_ih[h + u] + self.bias_hh[h + u];
                let z_l = fast_sigmoid(b_z + self.weight_ih[h + u] * xl + self.rec_l[h + u]);
                let z_r = fast_sigmoid(b_z + self.weight_ih[h + u] * xr + self.rec_r[h + u]);

                let n_l = fast_tanh(
                    self.bias_ih[2 * h + u]
                        + self.weight_ih[2 * h + u] * xl
                        + r_l * (self.bias_hh[2 * h + u] + self.rec_l[2 * h + u]),
                );
                let n_r = fast_tanh(
                    self.bias_ih[2 * h + u]
                        + self.weight_ih[2 * h + u] * xr
                        + r_r * (self.bias_hh[2 * h + u] + self.rec_r[2 * h + u]),
                );

                let next_l = (1.0 - z_l) * n_l + z_l * self.hidden_l[u];
                let next_r = (1.0 - z_r) * n_r + z_r * self.hidden_r[u];
                self.hidden_l[u] = next_l;
                self.hidden_r[u] = next_r;

                let ow = self.output_weight[u];
                out_l += ow * next_l;
                out_r += ow * next_r;
            }

            let wet_l = out_l * self.output_scale;
            let wet_r = out_r * self.output_scale;
            frame[0] = frame[0] * dry + wet_l * wet;
            frame[1] = frame[1] * dry + wet_r * wet;
        }
    }

    fn step_mono(&mut self, input: f32) -> f32 {
        let h = self.hidden_size;
        let gates = 3 * h;
        let x = input * self.input_scale;

        self.rec_l.fill(0.0);
        for prev in 0..h {
            let hl = self.hidden_l[prev];
            let w_row = &self.weight_hh_t[prev * gates..(prev + 1) * gates];
            for u in 0..gates {
                self.rec_l[u] += w_row[u] * hl;
            }
        }

        let mut out = self.output_bias;
        for u in 0..h {
            let r = fast_sigmoid(
                self.bias_ih[u] + self.bias_hh[u] + self.weight_ih[u] * x + self.rec_l[u],
            );
            let z = fast_sigmoid(
                self.bias_ih[h + u]
                    + self.bias_hh[h + u]
                    + self.weight_ih[h + u] * x
                    + self.rec_l[h + u],
            );
            let n = fast_tanh(
                self.bias_ih[2 * h + u]
                    + self.weight_ih[2 * h + u] * x
                    + r * (self.bias_hh[2 * h + u] + self.rec_l[2 * h + u]),
            );
            let next = (1.0 - z) * n + z * self.hidden_l[u];
            self.hidden_l[u] = next;
            out += self.output_weight[u] * next;
        }
        out * self.output_scale
    }
}
