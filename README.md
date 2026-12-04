<p align="center">
  <img src="assets/logo.png" alt="Plintha logo" width="240" />
</p>

<h1 align="center">Plintha</h1>

<p align="center">
  An open-source, lightweight, audiophile-grade audio player built to run on Raspberry Pi, Orange Pi, and any Linux SBC.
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

- Low-overhead, rock-solid playback on any Linux SBC (Raspberry Pi, Orange Pi, NanoPi, Banana Pi, Radxa, x86)
- High-resolution audio decoding (FLAC, WAV, ALAC, MP3, OGG, AAC)
- Bit-perfect ALSA / USB & I2S DAC output path
- Modern, fast Web UI controllable from any device on the local network

## Distribution Strategy

- **Raspberry Pi (Zero 2 W, Pi 3, Pi 4, Pi 5):** Official ready-to-flash SD card image (`.img.xz`) with `plintha` preconfigured out of the box.
- **Other Linux SBCs & x86 (Orange Pi, NanoPi, Banana Pi, Armbian, Debian):** Self-install via a single command (`curl -sSL https://plintha.stream/install.sh | sh`) or build the single self-contained Rust binary from source.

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

## License

MIT — see [LICENSE](LICENSE).
