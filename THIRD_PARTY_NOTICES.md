# Third-Party Open-Source Notices

Plintha is licensed under the [MIT License](LICENSE). It builds upon the following open-source libraries, tools, and technical references:

## Rust Backend (`crates/plintha-engine`, `crates/plintha-server`)

| Project | License | Role |
| :--- | :--- | :--- |
| [Symphonia](https://github.com/pdeljanov/Symphonia) | MPL-2.0 | Pure-Rust audio demuxing and decoding (FLAC, WAV, ALAC, MP3, OGG, AAC) |
| [cpal](https://github.com/RustAudio/cpal) | Apache-2.0 | Cross-platform audio I/O (ALSA on Linux, CoreAudio on macOS) |
| [image](https://github.com/image-rs/image) | MIT / Apache-2.0 | Pure-Rust album artwork decoding, thumbnail downscaling, and JPEG encoding |
| [ringbuf](https://github.com/agerasev/ringbuf) | MIT / Apache-2.0 | Lock-free SPSC ring buffer for realtime audio output callbacks |
| [Axum](https://github.com/tokio-rs/axum) | MIT | HTTP & WebSocket server framework |
| [Tokio](https://github.com/tokio-rs/tokio) | MIT | Asynchronous runtime |
| [tower-http](https://github.com/tower-rs/tower-http) | MIT | HTTP middleware (CORS, tracing, static file serving) |
| [rust-embed](https://github.com/pyros2097/rust-embed) | MIT | Embeds built Web UI assets into a single self-contained binary |
| [serde](https://github.com/serde-rs/serde) & `serde_json` | MIT / Apache-2.0 | Serialization / deserialization |
| [thiserror](https://github.com/dtolnay/thiserror) | MIT / Apache-2.0 | Error derivation |
| [tracing](https://github.com/tokio-rs/tracing) & `tracing-subscriber` | MIT | Structured diagnostics and logging |
| [walkdir](https://github.com/BurntSushi/walkdir) & `mime_guess` | MIT / Unlicense | Recursive library directory scanning and MIME lookup |

## Web UI (`web/`)

| Project | License | Role |
| :--- | :--- | :--- |
| [React](https://react.dev/) & `react-dom` | MIT | Web UI component framework |
| [Vite](https://vite.dev/) | MIT | Frontend bundler and dev server |
| [TypeScript](https://www.typescriptlang.org/) | Apache-2.0 | Type-safe JavaScript |

## Packaging & System Images

| Project | License | Role |
| :--- | :--- | :--- |
| [pi-gen](https://github.com/RPi-Distro/pi-gen) | BSD-3-Clause | Official Raspberry Pi OS image builder used to generate 64-bit Plintha SD card images |

## DSP & Modeling References

- **Parametric EQ:** Direct Form II Transposed biquad design following Robert Bristow-Johnson's *Cookbook Formulae for Audio EQ Biquad Filter Coefficients*.
- **Neural Amp Modeler & NeuralAmpModelerCore** — Steven Atkinson (`Copyright © 2023`, MIT License):
  - Runtime inference architecture & `.nam` specification: [sdatkinson/NeuralAmpModelerCore](https://github.com/sdatkinson/NeuralAmpModelerCore) (MIT License).
  - Training framework used to generate Plintha's bundled 48 kHz `.nam` tube models (`assets/models/tubes/*.nam`): [sdatkinson/neural-amp-modeler](https://github.com/sdatkinson/neural-amp-modeler) (MIT License).
- **Neural Tape Modeling** — `01tot10` (MIT License):
  - Recurrent GRU neural tape hysteresis & saturation core: [01tot10/neural-tape-modeling](https://github.com/01tot10/neural-tape-modeling) (MIT License). Bundled 48 kHz `.ntape` tape models (`assets/models/tapes/*.ntape`) are contributed under the MIT License.
