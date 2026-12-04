# plintha

An open-source, lightweight, audiophile-grade audio player built for Raspberry Pi.

## Architecture

- **`crates/plintha-engine`**: Core audio engine (decoding via Symphonia, playback state, queue management, ALSA / cross-platform audio output).
- **`crates/plintha-server`**: HTTP/WebSocket API server built with Axum, serving control endpoints and the Web UI.
- **`web/`**: Responsive Web UI (React + TypeScript + Vite) designed for mobile, tablet, and desktop control.

## Goals

- Low-overhead, rock-solid playback on Raspberry Pi (Zero 2 W, Pi 3, Pi 4, Pi 5)
- High-resolution audio decoding (FLAC, WAV, ALAC, MP3, OGG, AAC)
- Bit-perfect ALSA / USB & I2S DAC output path
- Modern, fast Web UI controllable from any device on the local network

## Development

### Prerequisites

- Rust (stable toolchain)
- Node.js 20+ & `pnpm` (or `npm`)

### Run Backend

```bash
cargo run -p plintha-server
```

The server listens on `http://127.0.0.1:8080` by default (`PLINTHA_ADDR` to override).

### Run Web UI

```bash
cd web
pnpm install
pnpm dev
```

The Vite dev server runs on `http://127.0.0.1:5173` and proxies `/api` requests to the Rust backend.

## License

MIT — see [LICENSE](LICENSE).
