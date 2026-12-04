<p align="center">
  <img src="assets/logo.png" alt="Plintha logo" width="240" />
</p>

<h1 align="center">Plintha</h1>

<p align="center">
  An open-source, lightweight, audiophile-grade 64-bit audio player and DSP engine for Raspberry Pi, modern ARM64 SBCs, and x86_64 Linux.
</p>

<p align="center">
  <a href="https://plintha.stream"><strong>plintha.stream</strong></a> ·
  <a href="https://github.com/suaternurbilge/plintha">GitHub</a> ·
  <a href="https://gitlab.com/ernurbilge/plintha">GitLab</a>
</p>

## Architecture

- **`crates/plintha-engine`**: Core audio engine (decoding via Symphonia, playback state, queue management, ALSA / cross-platform audio output).
- **`crates/plintha-server`**: HTTP/WebSocket API server built with Axum, serving control endpoints and the Web UI.
- **`web/`**: Responsive Web UI (React + TypeScript + Vite) designed for mobile, tablet, and desktop control.

## Goals

- Low-overhead, rock-solid playback across two 64-bit hardware tiers (Raspberry Pi 4/5, Orange Pi 5, x86_64, plus 64-bit Pi Zero 2 W & Pi 3B+)
- High-resolution audio decoding (FLAC, WAV, ALAC, MP3, OGG, AAC) and Native DSD / DST playback (`.dsf`, `.dff`, DoP 1.1 passthrough — no real-time PCM→DSD modulation)
- Bit-perfect ALSA / USB & I2S DAC output path
- Modern, fast Web UI controllable from any device on the local network

## Supported Hardware & Performance Tiers

Plintha ships a single 64-bit binary (`aarch64` / `x86_64`) and an official 64-bit Raspberry Pi SD card image, organized into two clear capability tiers:

| Tier | Example Hardware | Architecture | Install Method | Scope |
| :--- | :--- | :--- | :--- | :--- |
| **Tier 1 — Full Neural DSP** *(Recommended)* | Raspberry Pi 4 (B / CM4 / Pi 400), Raspberry Pi 5 (B / CM5 / Pi 500), Orange Pi 5 / RK3588, Radxa Rock 5, NanoPi R5/R6, `x86_64` Linux PCs / Mini-PCs / NUCs | `aarch64` (Cortex-A72/A76+), `x86_64` | Official Pi `.img.xz` or `install.sh` | Bit-Perfect PCM & Native DSD/DST + all DSP + Neural Tube (`NAM A2-Full`) & Tape (`GRU H=32`) |
| **Tier 2 — Bit-Perfect & Core DSP** | Raspberry Pi Zero 2 W, Raspberry Pi 3B / 3B+, Orange Pi Zero 3 (Allwinner H618) | `aarch64` (Cortex-A53, **64-bit OS required**) | Official Pi `.img.xz` or `install.sh` | Bit-Perfect PCM & Native DSD/DST + 10-Band EQ + Compressor + Leveller + R2R DAC + Safety Limiter |
| **Not Supported** | Raspberry Pi 1, Pi Zero / Zero W, Pi 2, 32-bit OS installs | `armv7` / `armv6` | — | Dropped to maintain 64-bit DSP headroom |

### Feature Matrix

| Feature | Tier 1 (Pi 4/5, OPi 5, x86_64) | Tier 2 (Zero 2 W, Pi 3B+, 64-bit) |
| :--- | :---: | :---: |
| Bit-Perfect PCM (FLAC, WAV, ALAC, MP3, OGG, AAC) | ✅ | ✅ |
| Native DSD & DST Playback (`.dsf`, `.dff`, DoP 1.1 Passthrough — *on roadmap*) | ✅ | ✅ |
| 10-Band 64-bit Parametric EQ & Preamp | ✅ | ✅ |
| ReplayGain Leveller, Stereo Compressor & Safety Limiter | ✅ | ✅ |
| R2R DAC Modeling (`Precise` / `Warm` / `Vintage NOS`) | ✅ | ✅ |
| Embedded Web UI, Live WebSocket & Stereo Peak Meter | ✅ | ✅ |
| Neural Tube Modeling (`NAM A2-Full C=8`, Wave 2) | ✅ | ⚠️ Not recommended (Cortex-A53) |
| Neural Tape Modeling (`GRU H=32`, Wave 2) | ✅ | ⚠️ Pi 4+ / `x86_64` recommended |

### Quick Install

- **Raspberry Pi (Zero 2 W / 3B+ / 4 / 5 — 64-bit):** Flash the official `.img.xz` from [GitHub Releases](https://github.com/suaternurbilge/plintha/releases) or run the installer on Raspberry Pi OS (64-bit).
- **Other 64-bit Linux SBCs & `x86_64`:**

```bash
curl -sSL https://plintha.stream/install.sh | sh
```

## Development

### Prerequisites

- Rust (stable toolchain)
- Node.js 20+ & `pnpm` (or `npm`)

### Build Web UI & Run Single Binary

```bash
cd web && pnpm install && pnpm build && cd ..
PLINTHA_MUSIC_DIR=~/Music cargo run -p plintha-server
```

The server embeds `web/dist` directly into the binary and listens on `http://0.0.0.0:8080` by default (`PLINTHA_ADDR` and `PLINTHA_MUSIC_DIR` to override).

### Frontend Dev Mode

```bash
cd web
pnpm dev
```

The Vite dev server runs on `http://127.0.0.1:5173` and proxies `/api` requests to the Rust backend.

## Acknowledgements

Plintha stands on the shoulders of open-source audio & DSP projects:

- **[NeuralAmpModelerCore](https://github.com/sdatkinson/NeuralAmpModelerCore)** & **[neural-amp-modeler](https://github.com/sdatkinson/neural-amp-modeler)** by Steven Atkinson (MIT) — NAM A2 architecture, `.nam` format specification, and training framework used for Plintha's bundled tube models.
- **[neural-tape-modeling](https://github.com/01tot10/neural-tape-modeling)** by `01tot10` (MIT) — Recurrent GRU neural tape hysteresis and saturation modeling.
- **[Symphonia](https://github.com/pdeljanov/Symphonia)** (MPL-2.0) — Pure-Rust multi-format audio demuxing and decoding.

See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for the complete list of third-party crates, tools, and notices.

## License

MIT — see [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
