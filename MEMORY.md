# Plintha — Session Handoff & Architecture Memory

> Last updated: 2026-12-04  
> Living technical memory & roadmap for continuing **Plintha** development across sessions.

---

## 1. Project Identity, Paths, Remotes & Live Site

- **Project:** **Plintha** — Open-source (MIT License), lightweight, audiophile-grade 64-bit audio player and DSP engine for Raspberry Pi, ARM64 SBCs, and `x86_64` Linux (with full native macOS `arm64` CoreAudio support for local Mac Mini testing).
- **Local Workspace:** `/Users/seb/Builds/plintha`
- **Reference Codebase (read-only inspiration):** `/Users/seb/Builds/nexus-audio-transport` (**VMNexus**)
- **Git Remotes (always push both):**
  - `github`: `https://github.com/suaternurbilge/plintha`
  - `gitlab`: `https://gitlab.com/ernurbilge/plintha`
- **Live Website:** `https://plintha.stream` & `https://www.plintha.stream`
  - Deployed from `/Users/seb/Builds/plintha/site` via `wrangler deploy` (Cloudflare Workers Static Assets, account `ErnurBilge` / `1cc8f49c6da7fac21a2023f86b6c0a0f`, serves `index.html` and universal `install.sh`).
- **macOS `arm64` (Mac Mini) Local Build & Run:**
  ```bash
  cd /Users/seb/Builds/plintha
  cd web && pnpm build && cd ..
  PLINTHA_MUSIC_DIR="/path/to/your/music" cargo run --release -p plintha-server
  # Open http://127.0.0.1:8080
  ```

---

## 2. Non-Negotiable Rules & Boundaries

### Commercial Boundary (STRICT — NEVER violate)
- **NEVER port to Plintha:** Real-time **`PCM → DSD`** (Sigma-Delta Modulation) and **`DSP over DSD`**. These remain commercial/paid exclusives in VMNexus.
- **Approved for Plintha (MIT):**
  - Bit-perfect PCM playback (`FLAC`, `WAV`, `ALAC`, `MP3`, `OGG`, `AAC`)
  - **Native DSD & DST playback** (`.dsf`, `.dff`, DST-compressed DSD → Native DSD / DoP 1.1 passthrough + `dsd2pcm` fallback when DAC lacks DSD/DoP — passthrough only!)
  - Full 64-bit DSP chain (`Leveller → Preamp → 10-Band EQ → Stereo Compressor → Tape GRU → R2R DAC → Tube NAM A2 → Early-Return Safety Limiter → Stereo Peak Meter`)
  - Bundled 48 kHz `.nam` tube models & `.ntape` tape models (explicitly released by the author under MIT)
  - NAS (SMB), DLNA / UPnP, CUE sheets, Queue, Instant Artwork Cache, VMNexus-style Web UI

### 64-Bit Two-Tier Hardware Policy (`aarch64` & `x86_64` ONLY; `armv7`/`armv6` dropped)
- **Tier 1 — Full Neural DSP (Recommended):** Raspberry Pi 4 / Pi 5, Orange Pi 5 / RK3588, Radxa Rock 5, NanoPi R5/R6, `x86_64` Linux, macOS `arm64`.
- **Tier 2 — Bit-Perfect & Core DSP (`aarch64` 64-bit OS required):** Raspberry Pi Zero 2 W, Raspberry Pi 3B / 3B+, Orange Pi Zero 3 (Cortex-A53).
- Ships as a single 64-bit Raspberry Pi image (`plintha-rpi-arm64.img.xz`) plus `install.sh`.
- **Never lock out Neural Tube/Tape on Tier 2:** expose `hardware.neural_warning` and the live `xrun` counter so Tier 2 users can experiment if they wish.

### Open-Source Attribution Policy (STRICT — NEVER omit)
Every crate, neural architecture, DSP model, and decoder MUST be accurately credited in `THIRD_PARTY_NOTICES.md`, `README.md`, and the Web UI footer / Settings Acknowledgements view:
- **Neural Amp Modeler & NeuralAmpModelerCore:** Steven Atkinson (`Copyright © 2023`, MIT) — [`sdatkinson/NeuralAmpModelerCore`](https://github.com/sdatkinson/NeuralAmpModelerCore) (runtime architecture) and [`sdatkinson/neural-amp-modeler`](https://github.com/sdatkinson/neural-amp-modeler) (training repo used to produce Plintha's `.nam` models).
- **Neural Tape Modeling:** `01tot10` (MIT) — [`01tot10/neural-tape-modeling`](https://github.com/01tot10/neural-tape-modeling) (recurrent GRU neural tape core).
- **Audio & Image Crates:** `Symphonia` (MPL-2.0), `cpal` (Apache-2.0), `ringbuf` (MIT/Apache-2.0), `image` (MIT/Apache-2.0), `Axum` (MIT), `Tokio` (MIT), plus future crates when added (`mdns-sd`, `smb`, `quick-xml`, `reqwest`, `dsd2pcm` BSD, DST decoder, etc.).

### Code Review & Quality Gate
- Review the full scoped `git diff` read-only and verify both `web` build (`pnpm build`) and `cargo test` (0 warnings) + live behavior before committing or pushing.

---

## 3. Completed & Verified Work

- **Audio Output & Core Engine (`crates/plintha-engine/src/playback.rs`, `hardware.rs`):**
  - Lock-free SPSC ring buffer (`ringbuf`), click-free volume ramp with bit-perfect bypass at 100%, native sample-rate negotiation + fallback resampling, Symphonia accurate seek + ring flush, gapless track chaining, xrun counter, atomic L/R peak meter, ordered `SignalPath.stages`, `/proc/device-tree/model` Tier 1/Tier 2 detection.
- **64-Bit DSP Chain (`crates/plintha-engine/src/dsp/`):**
  - `leveller.rs` (ReplayGain `±20 dB`, unity bypass)
  - `biquad.rs` (64-bit TDF-II RBJ filters; 10-band ISO octave default EQ in `mod.rs`)
  - `compressor.rs` (stereo-linked soft-knee feed-forward + `4×`/`8×` hi-res decimation)
  - `tape_gru.rs` (pure-Rust stereo-packed GRU supporting any `hiddenSize`; note bundled 48 kHz `.ntape` files in `assets/models/tapes/` are `H=64` right now while user prefers `H=32` weights for Pi 4 when available — `H=32` drops in with zero code change)
  - `r2r.rs` (`Precise` 20-bit sign-magnitude / `Warm` 20-bit discrete / `Vintage` 16-bit NOS + 5 Hz DC blocker + 3-tap NOS FIR)
  - `nam_a2.rs` (pure-Rust NAM A2 WaveNet supporting `C=8` and `C=3`, pow2 tail-mirrored ring buffers, 2-core L/R parallel via `std::thread::scope`, 4 bundled 48 kHz `.nam` tube models)
  - `limiter.rs` (early-return bit-perfect fast-path peak limiter + `-0.3 dBFS` safety ceiling)
- **Instant Album Art Cache (`crates/plintha-engine/src/artwork.rs`):**
  - FNV-1a 64-bit content addressing (`fnv64_hex`), two pre-scaled JPEG tiers on disk (`320px` q=85 `thumb`, `800px` q=88 `full`), 64 MB / 2,000-item L1 RAM cache, persistent positive + negative folder `mtime` index (`folder_map.json`).
  - Sidecar lookup (`cover`, `folder`, `front`, `artwork`, `albumart`, `albumartsmall`, `album`, `thumb` + `Artwork/`/`Scans/`/`Art/`) + transparent folder grandparent climb (`Stereo`, `SACD`, `CD1`, `Disc 2`, `24bit 96kHz`, etc.) + Symphonia `Visual` & DSF header offset-20 ID3v2 `APIC` extractor.
- **Non-Recursive Library Index & HTTP Server (`library.rs`, `lib.rs`, `plintha-server/src/main.rs`):**
  - Strict non-recursive `LibraryIndex::browse` with 3-ancestor representative cover propagation (`folder_rep_artwork`), bounded 4-worker background pre-warmer (`spawn_artwork_prewarmer`) pushing `library_version` updates over WebSocket.
  - Lock-free endpoints (`GET /api/browse`, `GET /api/albums`, `GET /api/artwork/{hash}?size=thumb|full` with `Cache-Control: public, max-age=31536000, immutable` & `ETag` `304`), `POST /api/playback/play-folder`, `POST /api/queue/enqueue-folder`.
- **Current Web UI (`web/src/`):**
  - `Folders | Albums | All Tracks` tabs, breadcrumbs, responsive cover grids, Now Playing hero art, DSP controls, signal path chips, open-source footer credits. *(MVP single-scroll layout — targeted for full VMNexus visual & feature upgrade in Phase A below.)*
- **Branding, Packaging, CI & Docs:**
  - `assets/logo.png`, trimmed `assets/logo-wordmark.png`, `site/public/index.html` + `install.sh` (includes DSD/DST + Two-Tier compat table), `.github/workflows/ci.yml` (verified passing), `release.yml` (`x86_64` + `aarch64`), `pi-image.yml` (native `ubuntu-24.04-arm`, needs `v0.2.0` CI verification run).

---

## 4. VMNexus Research Blueprint (Ready for Next Session)

Reference files & screenshots inside `/Users/seb/Builds/nexus-audio-transport/`:
- **Screenshots:** `MACOS SCREEN CAPS/01-now-playing-transport.png`, `02-music-library-search.png`, `04-nas-smb-network-storage.png`, `05-dlna-media-servers.png`, `08-signal-integrity-audit.png`, `09-studio-neural-dsp-suite.png`
- **Views:** `Sources/App/DSPSettingsMacView.swift`, `Sources/Shared/SignalChainHUDView.swift`, `Sources/App/QueueColumnView.swift`, `Sources/App/CUEContentView.swift`, `Sources/App/SettingsModalView.swift`, `Sources/App/OpenSourceAcknowledgementsView.swift`, `Sources/App/SourcesViewMac.swift`, `Sources/App/NexusDashboardView.swift`

### A. NAS (SMB) Discovery & Connectivity
- **Crates (pure Rust, compiles on both macOS `arm64` & Linux `aarch64`/`x86_64`):** `mdns-sd`, `if-addrs`, `smb` (`rust-smb`, Tokio async), `chacha20poly1305` + `rand` (`0600` local keyfile).
- **Discovery:** Browse `_smb._tcp.local.` + `_adisk._tcp.local.` (plus optional `_nfs._tcp.local.`). Prefer **IPv4** and strip `%enX` zone IDs; filter out the local host's own IPs/hostname (`if-addrs`); fall back to `<instance>.local`.
- **3-Step Wizard (`Connect → Shares → Folders`):**
  1. Strip `smb://` / `cifs://`, probe TCP `:445`, try `IPC$` share enumeration (3s timeout, filter `$` shares), fallback to parallel probing of well-known share names (`Public`, `Music`, `media`, `Multimedia`, `homes`, `share`, `Volume1`, `DataVol1`, etc.) + manual share chips.
  2. **Credentials:** Trim whitespace on `username` ONLY — **never trim `password`**. Fallback sequence: user creds → `("guest", "")` → `("anonymous", "")` → `("", "")`.
  3. **Directory listing:** Filter hidden/OS junk (`.`, `..`, `._*`, `.Apple*`, `.~*`, `.DS_Store`, `.Trashes`, `.Spotlight-V100`, `Thumbs.db`). Allow indexing at current folder or per-row direct index.

### B. DLNA / UPnP Discovery, Browsing & Playback
- **Crates (pure Rust):** `socket2` + `tokio::net::UdpSocket` + `if-addrs`, `reqwest` (`rustls-tls`), `quick-xml`, `url`.
- **SSDP M-SEARCH (`239.255.255.250:1900`):** Send 5 queries (`AVTransport:1`, `MediaRenderer:1`, `MediaServer:1`, `upnp:rootdevice`, `ssdp:all`), `MX: 2`, refresh every 20–30s; deduplicate multi-NIC replies by bare IP + location URL.
- **Device Description & ControlURL:** Fetch `LOCATION` XML → parse `<friendlyName>`, `<modelName>`, and `urn:schemas-upnp-org:service:ContentDirectory:1` `<controlURL>`.
- **SOAP Browse & Pagination:** Call `BrowseDirectChildren` (`StartingIndex`, `RequestedCount = 200..500`), deduplicate by `id`, advance by `max(numberReturned, containers + items)`. **CRITICAL (VMNexus Build 643):** Do **not** stop early when `returned < pageSize` (Twonky caps pages at 100 even when 500 requested); stop only on `returned == 0`, `added == 0`, or `totalMatches > 0 && start >= totalMatches`.
- **DIDL-Lite Parsing & Playback:** Map opaque `objectID`s onto synthetic breadcrumb paths (`0/...`). Pick highest-quality lossless `<res>` (`sampleFrequency`, `bitsPerSample`, `duration`, `protocolInfo`, audio HTTP URL). Stream via HTTP Range (with temp-file fallback if server omits `Accept-Ranges`) into Symphonia/Plintha. Expose SSRF-safe `/api/dlna/art?url=...` proxy allowlisted strictly to discovered LAN DLNA hosts with RAM LRU cache.

### C. VMNexus-Grade Web UI Parity (Obsidian Dark `#0B0F14` + Plintha Cyan `#00E5FF`)
1. **App Shell:**
   - Top bar: Plintha wordmark left · centered pill nav (`Now Playing | Library | Sources`) · right status/quick controls (`DSP`, `SIG-CHAIN`, `DAC`, `Settings` gear, Tier pill).
   - Persistent **Bottom Mini-Player Dock** (hidden when Now Playing hero is active, or always quick-accessible) with **clickable status badges** matching VMNexus (`FLAC` / `DSD64`, `BIT-PERFECT` / `DSP ACTIVE`, `DSP`, `SIG-CHAIN`, `DAC`), scrubber, circular Play/Pause, Volume, and `Up Next` Queue drawer toggle.
2. **Full-Screen Now Playing + `Up Next` Queue Drawer:**
   - Ambient radial cyan glow behind large album cover + subtle reflection, centered title/artist/album, **clickable transport & DSP pills** (`FORMAT`, `BIT-PERFECT`/`DSP`, `DSP Studio`, `SIG-CHAIN`, `CUE` if sheet active), full-width seek bar, transport controls, and collapsible `Up Next` right-hand Queue drawer (jump, remove, reorder, clear).
3. **Studio Neural DSP Suite View / Modal (`DSPSettingsMacView.swift` parity):**
   - Live horizontal **`DSP SIGNAL FLOW`** diagram (`IN → LEVELLER → EQ → COMP → TAPE → R2R → TUBE → GUARD → OUT`).
   - **NEURAL TAPE MODELING:** 4 illustrated glowing SVG **Tape Machine Halo** cards (`7.5 IPS REEL 1/2"`, `CrO2 CHROME`, `METAL TYPE IV`, `15 IPS STUDIO`) with spools/cassette window + active stage badge + `FORMULATION:` + mix slider + Reset.
   - **R2R DAC MODELING:** 3 descriptive radio rows (`Precise`, `Warm`, `Vintage`).
   - **NEURAL TUBE MODELING:** 4 illustrated glowing SVG **Vacuum Tube Halo** cards (`12AX7A`, `12AT7`, `5654W`, `5670W`) with glowing filaments, plates & pins + `FORMULATION:` + mix slider + Reset.
   - **10-Band EQ** with interactive SVG frequency-response curve, **Stereo Compressor** with interactive SVG transfer curve, **Leveller & Peak Guard** card.
4. **Signal Chain Integrity Audit HUD (`SignalChainHUDView.swift` parity):**
   - `SIGNAL INTEGRITY AUDIT` summary table + horizontal flow + numbered vertical stages (`1. Source` → `2. Plintha 64-Bit Transport` → `3. DSP Chain` → `4. DAC Endpoint`) + live L/R peak meters & `xrun` counter.
5. **Sources Hub (`Local Folders` | `NAS (SMB)` | `DLNA / UPnP`) + Settings (`SettingsModalView.swift` parity):**
   - **Sources:** Manage Local Music directories from the UI (persisted in config, not just `PLINTHA_MUSIC_DIR` env var), launch NAS (SMB) discovery wizard, discover & connect/disconnect DLNA servers. Connected sources show as top source pills in `Library`.
   - **Settings Modal:** Output DAC & exclusive/bit-perfect preference, DSD output mode (`Native DSD` / `DoP 1.1` / `DSD2PCM`), Local Folders list, Artwork cache size/clear/rescan, Hardware Tier telemetry, Theme switcher, and Open-Source Acknowledgements (`OpenSourceAcknowledgementsView.swift` parity).
6. **CUE Sheet View (`CUEContentView.swift` parity):**
   - `.cue` parser + virtual track rows inside Folder Browser + dedicated CUE sheet track view with accurate virtual `INDEX 01` start/end seek boundaries.

---

## 5. Prioritized Roadmap for Next Session

1. **Phase A — VMNexus-Grade Web UI Overhaul & Settings / Mini-Player Badges / DSP Studio / Signal Chain / Queue:**
   - Build the complete Obsidian + Cyan App Shell, Top Nav, Mini-Player Dock + Now Playing clickable badges, Full-Screen Now Playing + `Up Next` Queue drawer, Studio Neural DSP Suite (Tube/Tape Halos, R2R radio cards, EQ/Compressor SVG curves, live flow strip), Signal Chain Integrity Audit HUD, Sources Hub shell (including persistent Local Music Folder add/remove API), and Settings modal (with Open-Source Acknowledgements).
2. **Phase B — NAS (SMB) & DLNA / UPnP Backend Engine:**
   - Implement `mdns-sd` NAS discovery + `smb` share/folder explorer & stream reader + SSDP M-SEARCH discovery + UPnP SOAP `ContentDirectory` paginated browse + HTTP Range streaming + `/api/dlna/art` proxy + `chacha20poly1305` credential store.
3. **Phase C — CUE Sheet Support (`.cue`):**
   - Backend `.cue` parser + virtual track seek/duration clamping in `playback.rs` + CUE view in Web UI.
4. **Phase D — Native DSD & DST Playback:**
   - `.dsf` / `.dff` demuxer + DST lossless DSD frame decoder + ALSA Native DSD / DoP 1.1 passthrough + `dsd2pcm` fallback (**strictly NO `PCM → DSD` modulation and NO `DSP over DSD`**). Update `THIRD_PARTY_NOTICES.md` with `dsd2pcm` (BSD) & DST decoder notices.
5. **Phase E — Release `v0.2.0` & Pi ARM64 Image Verification:**
   - Verify `.github/workflows/pi-image.yml` on native `ubuntu-24.04-arm`, ship updated 64-bit `x86_64` + `aarch64` releases, refresh `plintha.stream`.

---

## 6. Build & Environment Reminders
- **Web embed rule:** Always run `cd /Users/seb/Builds/plintha/web && pnpm build` BEFORE `cargo build` or `cargo test` because `plintha-server` embeds `web/dist` at compile time via `rust-embed`.
- **macOS Homebrew PATH:** `export PATH="/opt/homebrew/bin:$PATH"` (`rustc`, `cargo`, `node`, `pnpm`, `gh`, `glab`, `wrangler`, `cloudflared`).
- **pnpm v12 note:** Uses `web/pnpm-workspace.yaml` with `allowBuilds: { esbuild: true }`.
