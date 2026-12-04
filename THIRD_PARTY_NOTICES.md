# Third-Party Open-Source Notices

Plintha is licensed under the [MIT License](LICENSE). It builds upon the following open-source libraries, tools, and technical references:

## Rust Backend (`crates/plintha-engine`, `crates/plintha-server`)

| Project | License | Role |
| :--- | :--- | :--- |
| [Symphonia](https://github.com/pdeljanov/Symphonia) | MPL-2.0 | Pure-Rust audio demuxing and decoding (FLAC, WAV, ALAC, MP3, OGG, AAC) |
| [cpal](https://github.com/RustAudio/cpal) | Apache-2.0 | Cross-platform audio I/O (ALSA on Linux, CoreAudio on macOS) |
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
- **Neural Amp Modeler (NAM) / A2 WaveNet Architecture:** Pure-Rust NAM A2 engine and `.nam` specification following Steven Atkinson's [NeuralAmpModelerCore](https://github.com/sdatkinson/NeuralAmpModelerCore) (MIT License). Bundled 48 kHz tube models (`assets/models/tubes/*.nam`) are contributed under the MIT License.
- **Neural Tape GRU Modeling:** Pure-Rust stereo-packed GRU magnetic tape engine and `.ntape` format inspired by Mikkonen et al., DAFx 2023 ([neural-tape-modeling](https://github.com/mikkoneno/neural-tape-modeling), MIT License). Bundled 48 kHz tape models (`assets/models/tapes/*.ntape`) are contributed under the MIT License.
