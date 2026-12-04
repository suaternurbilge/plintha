use crate::EngineError;
use serde::{Deserialize, Serialize};

const NUM_LAYERS: usize = 23;
const HEAD_KERNEL_SIZE: usize = 16;
const LEAKY_SLOPE: f32 = 0.01;
const MAX_CHUNK: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TubeModelId {
    #[serde(rename = "12ax7a")]
    Tube12ax7a,
    #[serde(rename = "12at7")]
    Tube12at7,
    #[serde(rename = "5654w")]
    Tube5654w,
    #[serde(rename = "5670w")]
    Tube5670w,
}

impl Default for TubeModelId {
    fn default() -> Self {
        Self::Tube12ax7a
    }
}

impl TubeModelId {
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Tube12ax7a => "12AX7A",
            Self::Tube12at7 => "12AT7",
            Self::Tube5654w => "JAN 5654W",
            Self::Tube5670w => "JAN 5670W",
        }
    }

    pub fn embedded_json(self) -> &'static str {
        match self {
            Self::Tube12ax7a => include_str!("../../../../assets/models/tubes/12ax7a.nam"),
            Self::Tube12at7 => include_str!("../../../../assets/models/tubes/12at7.nam"),
            Self::Tube5654w => include_str!("../../../../assets/models/tubes/5654w.nam"),
            Self::Tube5670w => include_str!("../../../../assets/models/tubes/5670w.nam"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TubeConfig {
    pub enabled: bool,
    pub model: TubeModelId,
    /// Parallel wet/dry blend (0.0 = dry, 1.0 = 100% tube). Default: 0.75.
    pub wet_mix: f32,
}

impl Default for TubeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: TubeModelId::Tube12ax7a,
            wet_mix: 0.75,
        }
    }
}

#[derive(Deserialize)]
struct NamFileJson {
    architecture: String,
    config: NamWaveNetConfigJson,
    weights: Vec<f32>,
}

#[derive(Deserialize)]
struct NamWaveNetConfigJson {
    layers: Vec<NamLayerArrayJson>,
}

#[derive(Deserialize)]
struct NamHeadJson {
    kernel_size: usize,
}

#[derive(Deserialize)]
struct NamLayerArrayJson {
    channels: usize,
    kernel_sizes: Vec<usize>,
    dilations: Vec<usize>,
    head: NamHeadJson,
}

#[derive(Clone)]
struct A2Layer {
    kernel_size: usize,
    dilation: usize,
    conv_w: Vec<f32>, // [k * C * C + inp * C + out]
    conv_b: Vec<f32>, // [C]
    mixin_w: Vec<f32>,
    l1x1_w: Vec<f32>, // [inp * C + out]
    l1x1_b: Vec<f32>,
    history: Vec<f32>,
    pow2_size: usize,
    pow2_mask: usize,
    write_pos: usize,
}

impl A2Layer {
    fn write_ring(&mut self, src: &[f32], num_frames: usize, ch: usize) {
        let wp = self.write_pos & self.pow2_mask;
        let first = (self.pow2_size - wp).min(num_frames);
        self.history[wp * ch..(wp + first) * ch].copy_from_slice(&src[..first * ch]);
        if wp < MAX_CHUNK {
            let mirror_count = (MAX_CHUNK - wp).min(first);
            self.history
                [(self.pow2_size + wp) * ch..(self.pow2_size + wp + mirror_count) * ch]
                .copy_from_slice(&src[..mirror_count * ch]);
        }
        let rem = num_frames - first;
        if rem > 0 {
            self.history[0..rem * ch].copy_from_slice(&src[first * ch..num_frames * ch]);
            let mirror_count = MAX_CHUNK.min(rem);
            self.history[self.pow2_size * ch..(self.pow2_size + mirror_count) * ch]
                .copy_from_slice(&src[first * ch..(first + mirror_count) * ch]);
        }
        self.write_pos = self.write_pos.wrapping_add(num_frames);
    }

    fn reset(&mut self) {
        self.history.fill(0.0);
        self.write_pos = 0;
    }
}

/// Pure-Rust NAM A2 WaveNet engine supporting both A2-Full (`C=8`) and A2-Lite (`C=3`).
#[derive(Clone)]
pub struct NamA2Mono {
    channels: usize,
    rechannel_w: Vec<f32>,
    layers: Vec<A2Layer>,
    head_w: Vec<f32>, // [k * C + c]
    head_b: f32,
    head_scale: f32,
    head_history: Vec<f32>,
    head_pow2_size: usize,
    head_pow2_mask: usize,
    head_write_pos: usize,
    layer_in: Vec<f32>,
    head_sum: Vec<f32>,
    z: Vec<f32>,
    cond: Vec<f32>,
}

impl NamA2Mono {
    pub fn from_json(json_str: &str) -> Result<Self, EngineError> {
        let parsed: NamFileJson = serde_json::from_str(json_str)
            .map_err(|e| EngineError::Decode(format!("invalid .nam JSON: {e}")))?;

        if parsed.architecture != "WaveNet" || parsed.config.layers.len() != 1 {
            return Err(EngineError::Decode(
                "only single-array WaveNet NAM A2 models are supported".into(),
            ));
        }

        let arr = &parsed.config.layers[0];
        let c = arr.channels;
        if c != 8 && c != 3 {
            return Err(EngineError::Decode(format!(
                "unsupported NAM A2 channel count: {c} (expected 8 or 3)"
            )));
        }
        if arr.kernel_sizes.len() != NUM_LAYERS || arr.dilations.len() != NUM_LAYERS {
            return Err(EngineError::Decode(format!(
                "expected {NUM_LAYERS} A2 layers, got {}",
                arr.kernel_sizes.len()
            )));
        }
        if arr.head.kernel_size != HEAD_KERNEL_SIZE {
            return Err(EngineError::Decode(format!(
                "expected head kernel_size={HEAD_KERNEL_SIZE}, got {}",
                arr.head.kernel_size
            )));
        }

        let mut w_iter = parsed.weights.into_iter();
        let mut take = || -> Result<f32, EngineError> {
            w_iter
                .next()
                .ok_or_else(|| EngineError::Decode("NAM A2 weight stream truncated".into()))
        };

        let mut rechannel_w = Vec::with_capacity(c);
        for _ in 0..c {
            rechannel_w.push(take()?);
        }

        let mut layers = Vec::with_capacity(NUM_LAYERS);
        for li in 0..NUM_LAYERS {
            let k_size = arr.kernel_sizes[li];
            let dilation = arr.dilations[li];

            let mut conv_w = vec![0.0_f32; k_size * c * c];
            for out in 0..c {
                for inp in 0..c {
                    for k in 0..k_size {
                        conv_w[k * c * c + inp * c + out] = take()?;
                    }
                }
            }

            let mut conv_b = Vec::with_capacity(c);
            for _ in 0..c {
                conv_b.push(take()?);
            }

            let mut mixin_w = Vec::with_capacity(c);
            for _ in 0..c {
                mixin_w.push(take()?);
            }

            let mut l1x1_w = vec![0.0_f32; c * c];
            for out in 0..c {
                for inp in 0..c {
                    l1x1_w[inp * c + out] = take()?;
                }
            }

            let mut l1x1_b = Vec::with_capacity(c);
            for _ in 0..c {
                l1x1_b.push(take()?);
            }

            let max_delay = (k_size - 1) * dilation;
            let pow2_size = (max_delay + MAX_CHUNK).next_power_of_two();
            let pow2_mask = pow2_size - 1;
            let history = vec![0.0_f32; (pow2_size + MAX_CHUNK) * c];

            layers.push(A2Layer {
                kernel_size: k_size,
                dilation,
                conv_w,
                conv_b,
                mixin_w,
                l1x1_w,
                l1x1_b,
                history,
                pow2_size,
                pow2_mask,
                write_pos: 0,
            });
        }

        let mut head_w = vec![0.0_f32; HEAD_KERNEL_SIZE * c];
        for j in 0..c {
            for k in 0..HEAD_KERNEL_SIZE {
                head_w[k * c + j] = take()?;
            }
        }
        let head_b = take()?;
        let head_scale = take()?;

        if w_iter.next().is_some() {
            return Err(EngineError::Decode(
                "NAM A2 weight stream has unexpected trailing weights".into(),
            ));
        }

        let head_pow2_size = ((HEAD_KERNEL_SIZE - 1) + MAX_CHUNK).next_power_of_two();
        let head_pow2_mask = head_pow2_size - 1;

        let mut model = Self {
            channels: c,
            rechannel_w,
            layers,
            head_w,
            head_b,
            head_scale,
            head_history: vec![0.0_f32; (head_pow2_size + MAX_CHUNK) * c],
            head_pow2_size,
            head_pow2_mask,
            head_write_pos: 0,
            layer_in: vec![0.0_f32; MAX_CHUNK * c],
            head_sum: vec![0.0_f32; MAX_CHUNK * c],
            z: vec![0.0_f32; MAX_CHUNK * c],
            cond: vec![0.0_f32; MAX_CHUNK],
        };
        model.prewarm();
        Ok(model)
    }

    pub fn reset(&mut self) {
        for layer in &mut self.layers {
            layer.reset();
        }
        self.head_history.fill(0.0);
        self.head_write_pos = 0;
        self.prewarm();
    }

    fn prewarm(&mut self) {
        let silence = [0.0_f32; MAX_CHUNK];
        let mut sink = [0.0_f32; MAX_CHUNK];
        let mut remaining = 6_400_usize;
        while remaining > 0 {
            let n = remaining.min(MAX_CHUNK);
            self.process_chunk(&silence[..n], &mut sink[..n]);
            remaining -= n;
        }
    }

    pub fn process_slice(&mut self, input: &[f32], output: &mut [f32]) {
        let mut offset = 0;
        while offset < input.len() {
            let n = (input.len() - offset).min(MAX_CHUNK);
            self.process_chunk(&input[offset..offset + n], &mut output[offset..offset + n]);
            offset += n;
        }
    }

    fn process_chunk(&mut self, input: &[f32], output: &mut [f32]) {
        let n = input.len();
        let c = self.channels;
        debug_assert!(n <= MAX_CHUNK && output.len() == n);

        // Input rechannel: layer_in[f, c] = rechannel_w[c] * input[f]
        for f in 0..n {
            let x = input[f];
            self.cond[f] = x;
            let base = f * c;
            for ch in 0..c {
                self.layer_in[base + ch] = self.rechannel_w[ch] * x;
            }
        }
        self.head_sum[..n * c].fill(0.0);

        for layer in &mut self.layers {
            layer.write_ring(&self.layer_in, n, c);

            let z = &mut self.z[..n * c];
            z.fill(0.0);

            let k_len = layer.kernel_size;
            let dilation = layer.dilation;
            let mask = layer.pow2_mask;

            if c == 8 {
                for k in 0..k_len {
                    let tap_base = layer
                        .write_pos
                        .wrapping_sub(n)
                        .wrapping_sub((k_len - 1 - k) * dilation)
                        & mask;
                    let wk = &layer.conv_w[k * 64..(k + 1) * 64];
                    for f in 0..n {
                        let src = &layer.history[(tap_base + f) * 8..(tap_base + f + 1) * 8];
                        let zf = &mut z[f * 8..(f + 1) * 8];
                        for inp in 0..8 {
                            let s = src[inp];
                            let w_col = &wk[inp * 8..(inp + 1) * 8];
                            for out in 0..8 {
                                zf[out] += w_col[out] * s;
                            }
                        }
                    }
                }

                for f in 0..n {
                    let cf = self.cond[f];
                    let zf = &mut z[f * 8..(f + 1) * 8];
                    let hsum = &mut self.head_sum[f * 8..(f + 1) * 8];
                    for ch in 0..8 {
                        let v = zf[ch] + layer.conv_b[ch] + layer.mixin_w[ch] * cf;
                        let act = if v < 0.0 { v * LEAKY_SLOPE } else { v };
                        zf[ch] = act;
                        hsum[ch] += act;
                    }

                    let lin = &mut self.layer_in[f * 8..(f + 1) * 8];
                    for out in 0..8 {
                        lin[out] += layer.l1x1_b[out];
                    }
                    for inp in 0..8 {
                        let a = zf[inp];
                        let lw = &layer.l1x1_w[inp * 8..(inp + 1) * 8];
                        for out in 0..8 {
                            lin[out] += lw[out] * a;
                        }
                    }
                }
            } else {
                // Channels == 3 (A2-Lite)
                for k in 0..k_len {
                    let tap_base = layer
                        .write_pos
                        .wrapping_sub(n)
                        .wrapping_sub((k_len - 1 - k) * dilation)
                        & mask;
                    let wk = &layer.conv_w[k * 9..(k + 1) * 9];
                    for f in 0..n {
                        let src = &layer.history[(tap_base + f) * 3..(tap_base + f + 1) * 3];
                        let zf = &mut z[f * 3..(f + 1) * 3];
                        for inp in 0..3 {
                            let s = src[inp];
                            let w_col = &wk[inp * 3..(inp + 1) * 3];
                            for out in 0..3 {
                                zf[out] += w_col[out] * s;
                            }
                        }
                    }
                }

                for f in 0..n {
                    let cf = self.cond[f];
                    let zf = &mut z[f * 3..(f + 1) * 3];
                    let hsum = &mut self.head_sum[f * 3..(f + 1) * 3];
                    for ch in 0..3 {
                        let v = zf[ch] + layer.conv_b[ch] + layer.mixin_w[ch] * cf;
                        let act = if v < 0.0 { v * LEAKY_SLOPE } else { v };
                        zf[ch] = act;
                        hsum[ch] += act;
                    }

                    let lin = &mut self.layer_in[f * 3..(f + 1) * 3];
                    for out in 0..3 {
                        lin[out] += layer.l1x1_b[out];
                    }
                    for inp in 0..3 {
                        let a = zf[inp];
                        let lw = &layer.l1x1_w[inp * 3..(inp + 1) * 3];
                        for out in 0..3 {
                            lin[out] += lw[out] * a;
                        }
                    }
                }
            }
        }

        self.write_head_ring(n);
        output.fill(self.head_b);
        for k in 0..HEAD_KERNEL_SIZE {
            let tap_base = self
                .head_write_pos
                .wrapping_sub(n)
                .wrapping_sub(HEAD_KERNEL_SIZE - 1 - k)
                & self.head_pow2_mask;
            let wk = &self.head_w[k * c..(k + 1) * c];
            for f in 0..n {
                let src = &self.head_history[(tap_base + f) * c..(tap_base + f + 1) * c];
                let mut acc = 0.0_f32;
                for ch in 0..c {
                    acc += wk[ch] * src[ch];
                }
                output[f] += acc;
            }
        }
        for out in output.iter_mut() {
            *out *= self.head_scale;
        }
    }

    fn write_head_ring(&mut self, num_frames: usize) {
        let ch = self.channels;
        let wp = self.head_write_pos & self.head_pow2_mask;
        let first = (self.head_pow2_size - wp).min(num_frames);
        self.head_history[wp * ch..(wp + first) * ch].copy_from_slice(&self.head_sum[..first * ch]);
        if wp < MAX_CHUNK {
            let mirror_count = (MAX_CHUNK - wp).min(first);
            self.head_history[(self.head_pow2_size + wp) * ch
                ..(self.head_pow2_size + wp + mirror_count) * ch]
                .copy_from_slice(&self.head_sum[..mirror_count * ch]);
        }
        let rem = num_frames - first;
        if rem > 0 {
            self.head_history[0..rem * ch]
                .copy_from_slice(&self.head_sum[first * ch..num_frames * ch]);
            let mirror_count = MAX_CHUNK.min(rem);
            self.head_history[self.head_pow2_size * ch..(self.head_pow2_size + mirror_count) * ch]
                .copy_from_slice(&self.head_sum[first * ch..(first + mirror_count) * ch]);
        }
        self.head_write_pos = self.head_write_pos.wrapping_add(num_frames);
    }
}

/// Stereo NAM A2 processor running Left and Right channels in parallel on 2 cores when worthwhile.
pub struct StereoTubeProcessor {
    pub model_id: TubeModelId,
    left: NamA2Mono,
    right: NamA2Mono,
    wet_mix: f32,
    in_l: Vec<f32>,
    in_r: Vec<f32>,
    out_l: Vec<f32>,
    out_r: Vec<f32>,
}

impl StereoTubeProcessor {
    pub fn from_config(cfg: &TubeConfig) -> Result<Self, EngineError> {
        let left = NamA2Mono::from_json(cfg.model.embedded_json())?;
        let right = left.clone();
        Ok(Self {
            model_id: cfg.model,
            left,
            right,
            wet_mix: cfg.wet_mix.clamp(0.0, 1.0),
            in_l: Vec::new(),
            in_r: Vec::new(),
            out_l: Vec::new(),
            out_r: Vec::new(),
        })
    }

    pub fn set_wet_mix(&mut self, wet_mix: f32) {
        self.wet_mix = wet_mix.clamp(0.0, 1.0);
    }

    pub fn reset(&mut self) {
        self.left.reset();
        self.right.reset();
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        let ch = channels.max(1);
        let frames = samples.len() / ch;
        if frames == 0 {
            return;
        }

        let wet = self.wet_mix;
        let dry = 1.0 - wet;

        if ch == 1 {
            self.in_l.resize(frames, 0.0);
            self.out_l.resize(frames, 0.0);
            self.in_l.copy_from_slice(samples);
            self.left.process_slice(&self.in_l, &mut self.out_l);
            for (s, &w) in samples.iter_mut().zip(self.out_l.iter()) {
                *s = *s * dry + w * wet;
            }
            return;
        }

        self.in_l.resize(frames, 0.0);
        self.in_r.resize(frames, 0.0);
        self.out_l.resize(frames, 0.0);
        self.out_r.resize(frames, 0.0);

        for (f, frame) in samples.chunks_exact(ch).enumerate() {
            self.in_l[f] = frame[0];
            self.in_r[f] = frame[1];
        }

        if frames >= 256 {
            let left = &mut self.left;
            let right = &mut self.right;
            let in_l = &self.in_l;
            let in_r = &self.in_r;
            let out_l = &mut self.out_l;
            let out_r = &mut self.out_r;

            std::thread::scope(|s| {
                s.spawn(|| left.process_slice(in_l, out_l));
                right.process_slice(in_r, out_r);
            });
        } else {
            self.left.process_slice(&self.in_l, &mut self.out_l);
            self.right.process_slice(&self.in_r, &mut self.out_r);
        }

        for (f, frame) in samples.chunks_exact_mut(ch).enumerate() {
            frame[0] = frame[0] * dry + self.out_l[f] * wet;
            frame[1] = frame[1] * dry + self.out_r[f] * wet;
        }
    }
}
