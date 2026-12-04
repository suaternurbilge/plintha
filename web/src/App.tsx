import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArtworkImage } from "./ArtworkImage";

type PlaybackState = "stopped" | "playing" | "paused";
type RepeatMode = "off" | "all" | "one";
type LibraryTab = "folders" | "albums" | "tracks";

interface TrackInfo {
  path: string;
  title: string;
  artist: string | null;
  album: string | null;
  sample_rate_hz: number | null;
  channels: number | null;
  bits_per_sample: number | null;
  duration_secs: number | null;
  artwork_hash: string | null;
}

interface Breadcrumb {
  name: string;
  path: string;
}

interface FolderEntry {
  name: string;
  path: string;
  artwork_hash: string | null;
  track_count: number;
  subfolder_count: number;
  subtitle: string | null;
}

interface BrowseListing {
  path: string;
  music_dir: string;
  library_version: number;
  breadcrumbs: Breadcrumb[];
  folders: FolderEntry[];
  tracks: TrackInfo[];
  total_subtree_tracks: number;
}

interface AlbumEntry {
  id: string;
  album: string;
  artist: string;
  folder_path: string;
  artwork_hash: string | null;
  track_count: number;
  sample_rate_hz: number | null;
  bits_per_sample: number | null;
}

interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
  min_sample_rate_hz: number | null;
  max_sample_rate_hz: number | null;
}

interface EqBand {
  enabled: boolean;
  kind: "low_shelf" | "peaking" | "high_shelf";
  freq_hz: number;
  gain_db: number;
  q: number;
}

interface LevellerConfig {
  enabled: boolean;
  gain_db: number;
}

interface CompressorConfig {
  enabled: boolean;
  threshold_db: number;
  ratio: number;
  knee_db: number;
  attack_ms: number;
  release_ms: number;
  makeup_db: number;
}

type HardwareTier = "tier1" | "tier2";

interface HardwareInfo {
  tier: HardwareTier;
  board: string;
  arch: string;
  neural_warning: string | null;
}

type R2rModel = "precise" | "warm" | "vintage";

interface R2rConfig {
  enabled: boolean;
  model: R2rModel;
}

type TapeModelId = "revox_7_5ips" | "studer_15ips" | "cassette_cro2" | "cassette_metal";

interface TapeConfig {
  enabled: boolean;
  model: TapeModelId;
  wet_mix: number;
}

type TubeModelId = "12ax7a" | "12at7" | "5654w" | "5670w";

interface TubeConfig {
  enabled: boolean;
  model: TubeModelId;
  wet_mix: number;
}

interface DspConfig {
  enabled: boolean;
  leveller: LevellerConfig;
  preamp_db: number;
  eq_enabled: boolean;
  eq_bands: EqBand[];
  compressor: CompressorConfig;
  tape: TapeConfig;
  r2r: R2rConfig;
  tube: TubeConfig;
  limiter_enabled: boolean;
  limiter_ceiling_db: number;
}

interface SignalPath {
  source_sample_rate_hz: number;
  source_bits_per_sample: number | null;
  source_channels: number;
  output_device: string;
  output_sample_rate_hz: number;
  output_channels: number;
  bit_perfect: boolean;
  resampling: boolean;
  dsp_active: boolean;
  underruns: number;
  peak_left_db: number;
  peak_right_db: number;
  stages: string[];
}

interface PlayerStatus {
  state: PlaybackState;
  volume: number;
  repeat: RepeatMode;
  position_secs: number;
  duration_secs: number | null;
  current_track: TrackInfo | null;
  queue_len: number;
  queue_index: number | null;
  output_device: string | null;
  preferred_device: string | null;
  signal_path: SignalPath | null;
  dsp: DspConfig;
  hardware?: HardwareInfo;
  library_version?: number;
}

interface LibraryResponse {
  music_dir: string;
  tracks: TrackInfo[];
}

function formatTime(secs: number | null | undefined): string {
  if (secs == null || !Number.isFinite(secs) || secs < 0) return "--:--";
  const total = Math.floor(secs);
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${m}:${s.toString().padStart(2, "0")}`;
}

function formatSpecs(track: TrackInfo | null | undefined): string {
  if (!track) return "FLAC · WAV · ALAC · MP3 · OGG · AAC";
  const parts: string[] = [];
  if (track.sample_rate_hz) parts.push(`${(track.sample_rate_hz / 1000).toFixed(1)} kHz`);
  if (track.bits_per_sample) parts.push(`${track.bits_per_sample}-bit`);
  if (track.channels) parts.push(track.channels === 2 ? "Stereo" : `${track.channels} ch`);
  return parts.length > 0 ? parts.join(" · ") : "Lossless Audio";
}

function formatShortSpec(sr: number | null, bits: number | null): string {
  const parts: string[] = [];
  if (sr) parts.push(`${(sr / 1000).toFixed(1)}k`);
  if (bits) parts.push(`${bits}b`);
  return parts.join(" / ");
}

function nextRepeat(current: RepeatMode): RepeatMode {
  if (current === "off") return "all";
  if (current === "all") return "one";
  return "off";
}

function dbToPercent(db: number): number {
  return Math.min(100, Math.max(0, ((db + 60) / 60) * 100));
}

function formatFreq(hz: number): string {
  return hz >= 1000 ? `${(hz / 1000).toFixed(hz % 1000 === 0 ? 0 : 1)}k` : `${hz}`;
}

export function App() {
  const [status, setStatus] = useState<PlayerStatus | null>(null);
  const [library, setLibrary] = useState<LibraryResponse | null>(null);
  const [browse, setBrowse] = useState<BrowseListing | null>(null);
  const [currentFolder, setCurrentFolder] = useState<string>("");
  const [albums, setAlbums] = useState<AlbumEntry[]>([]);
  const [activeTab, setActiveTab] = useState<LibraryTab>("folders");
  const [searchQuery, setSearchQuery] = useState("");
  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [wsConnected, setWsConnected] = useState(false);
  const [rescanning, setRescanning] = useState(false);

  const browseSeqRef = useRef(0);
  const browseAbortRef = useRef<AbortController | null>(null);
  const currentFolderRef = useRef(currentFolder);
  currentFolderRef.current = currentFolder;

  const fetchBrowse = useCallback(async (relPath: string) => {
    const seq = ++browseSeqRef.current;
    browseAbortRef.current?.abort();
    const controller = new AbortController();
    browseAbortRef.current = controller;

    try {
      const qs = relPath ? `?path=${encodeURIComponent(relPath)}` : "";
      const res = await fetch(`/api/browse${qs}`, { signal: controller.signal });
      if (!res.ok) return;
      const data: BrowseListing = await res.json();
      if (seq === browseSeqRef.current) {
        setBrowse(data);
        setCurrentFolder(data.path);
      }
    } catch (err) {
      if ((err as DOMException)?.name !== "AbortError") {
        // ignore transient network errors
      }
    }
  }, []);

  const fetchAlbums = useCallback(async () => {
    try {
      const res = await fetch("/api/albums");
      if (res.ok) setAlbums(await res.json());
    } catch {
      // ignore
    }
  }, []);

  const fetchLibrary = useCallback(async () => {
    try {
      const res = await fetch("/api/library");
      if (res.ok) setLibrary(await res.json());
    } catch {
      // handled by ws/status
    }
  }, []);

  const fetchDevices = useCallback(async () => {
    try {
      const res = await fetch("/api/devices");
      if (res.ok) setDevices(await res.json());
    } catch {
      // ignore
    }
  }, []);

  // Live WebSocket stream with automatic reconnect
  useEffect(() => {
    let ws: WebSocket | null = null;
    let reconnectTimer: number | null = null;
    let disposed = false;

    function connect() {
      if (disposed) return;
      const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
      ws = new WebSocket(`${proto}//${window.location.host}/api/ws`);

      ws.onopen = () => {
        setWsConnected(true);
        setError(null);
      };

      ws.onmessage = (event) => {
        try {
          const data: PlayerStatus = JSON.parse(event.data);
          setStatus(data);
        } catch {
          // ignore malformed frames
        }
      };

      ws.onerror = () => {
        setWsConnected(false);
      };

      ws.onclose = () => {
        setWsConnected(false);
        if (!disposed) {
          reconnectTimer = window.setTimeout(connect, 2000);
        }
      };
    }

    connect();
    void fetchBrowse("");
    void fetchAlbums();
    void fetchLibrary();
    void fetchDevices();

    return () => {
      disposed = true;
      if (reconnectTimer != null) window.clearTimeout(reconnectTimer);
      browseAbortRef.current?.abort();
      ws?.close();
    };
  }, [fetchBrowse, fetchAlbums, fetchLibrary, fetchDevices]);

  // Refresh visible folder, album grid & track list when background artwork warmer bumps library_version
  const libraryVersion = status?.library_version;
  useEffect(() => {
    if (libraryVersion == null) return;
    void fetchBrowse(currentFolderRef.current);
    void fetchAlbums();
    void fetchLibrary();
  }, [libraryVersion, fetchBrowse, fetchAlbums, fetchLibrary]);

  async function postApi(url: string, body?: Record<string, unknown>) {
    try {
      const res = await fetch(url, {
        method: "POST",
        headers: body ? { "Content-Type": "application/json" } : undefined,
        body: body ? JSON.stringify(body) : undefined,
      });
      const data = await res.json();
      if (!res.ok) {
        setError(data.error ?? `HTTP ${res.status}`);
        return;
      }
      setStatus(data);
      setError(null);
    } catch {
      setError("Backend not reachable");
    }
  }

  async function handleRescan() {
    setRescanning(true);
    try {
      const res = await fetch("/api/library/rescan", { method: "POST" });
      if (res.ok) {
        setLibrary(await res.json());
        void fetchBrowse(currentFolderRef.current);
        void fetchAlbums();
      }
    } finally {
      setRescanning(false);
    }
  }

  function handleSeekClick(e: React.MouseEvent<HTMLDivElement>) {
    const duration = status?.duration_secs ?? 0;
    if (duration <= 0) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const ratio = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
    void postApi("/api/playback/seek", { seconds: ratio * duration });
  }

  const duration = status?.duration_secs ?? 0;
  const position = status?.position_secs ?? 0;
  const progressPct = duration > 0 ? Math.min(100, (position / duration) * 100) : 0;
  const sp = status?.signal_path;
  const dsp = status?.dsp;

  function updateDsp(next: DspConfig) {
    setStatus((prev) => (prev ? { ...prev, dsp: next } : prev));
    void postApi("/api/dsp", next as unknown as Record<string, unknown>);
  }

  function updateEqGain(idx: number, gainDb: number) {
    if (!dsp) return;
    const bands = dsp.eq_bands.map((b, i) => (i === idx ? { ...b, gain_db: gainDb } : b));
    updateDsp({ ...dsp, eq_bands: bands });
  }

  function resetEqFlat() {
    if (!dsp) return;
    updateDsp({
      ...dsp,
      leveller: { ...dsp.leveller, gain_db: 0 },
      preamp_db: 0,
      eq_bands: dsp.eq_bands.map((b) => ({ ...b, gain_db: 0 })),
    });
  }

  const q = searchQuery.trim().toLowerCase();

  const filteredFolders = useMemo(() => {
    if (!browse) return [];
    if (!q) return browse.folders;
    return browse.folders.filter(
      (f) =>
        f.name.toLowerCase().includes(q) || (f.subtitle?.toLowerCase().includes(q) ?? false)
    );
  }, [browse, q]);

  const filteredDirectTracks = useMemo(() => {
    if (!browse) return [];
    if (!q) return browse.tracks;
    return browse.tracks.filter(
      (t) =>
        t.title.toLowerCase().includes(q) ||
        (t.artist?.toLowerCase().includes(q) ?? false) ||
        (t.album?.toLowerCase().includes(q) ?? false)
    );
  }, [browse, q]);

  // Hide redundant repeated album subtitle inside single-album folders (VMNexus TrackRowView parity)
  const isSingleAlbumFolder = useMemo(() => {
    if (!browse || browse.tracks.length < 2) return false;
    const albumSet = new Set(
      browse.tracks.map((t) => (t.album ?? "").trim().toLowerCase()).filter(Boolean)
    );
    return albumSet.size === 1;
  }, [browse]);

  const filteredAlbums = useMemo(() => {
    if (!q) return albums;
    return albums.filter(
      (a) => a.album.toLowerCase().includes(q) || a.artist.toLowerCase().includes(q)
    );
  }, [albums, q]);

  const filteredAllTracks = useMemo(() => {
    const list = library?.tracks ?? [];
    if (!q) return list;
    return list.filter(
      (t) =>
        t.title.toLowerCase().includes(q) ||
        (t.artist?.toLowerCase().includes(q) ?? false) ||
        (t.album?.toLowerCase().includes(q) ?? false)
    );
  }, [library, q]);

  const totalCount = library?.tracks.length ?? 0;

  return (
    <main className="shell">
      <header className="header">
        <div className="brand">
          <img src="/logo-wordmark.png" alt="Plintha" className="brand-wordmark" />
        </div>
        <div className="header-meta">
          {status?.hardware && (
            <span className="tier-pill" title={status.hardware.board}>
              {status.hardware.tier === "tier1" ? "Tier 1" : "Tier 2"} · {status.hardware.arch}
            </span>
          )}
          <span className={`badge ${!wsConnected ? "badge-offline" : "badge-online"}`}>
            {!wsConnected ? "Offline" : status?.state ?? "Connected"}
          </span>
        </div>
      </header>

      <section className="card">
        <div className="now-playing-hero">
          <ArtworkImage
            hash={status?.current_track?.artwork_hash}
            size="full"
            alt={status?.current_track?.album ?? status?.current_track?.title ?? "Album artwork"}
            className="now-art"
            variant="hero"
          />
          <div className="track-meta">
            <div className="meta-top">
              <span className="label">NOW PLAYING</span>
              {sp && (
                <span className={`signal-pill ${sp.bit_perfect ? "signal-bp" : "signal-dsp"}`}>
                  {sp.bit_perfect
                    ? "BIT-PERFECT"
                    : sp.resampling
                      ? "RESAMPLED"
                      : sp.dsp_active
                        ? "DSP ACTIVE"
                        : "DSP VOLUME"}{" "}
                  · {(sp.output_sample_rate_hz / 1000).toFixed(1)} kHz
                  {sp.underruns > 0 ? ` · ${sp.underruns} xrun` : ""}
                </span>
              )}
            </div>
            <h2>{status?.current_track?.title ?? "No track loaded"}</h2>
            {status?.current_track?.artist && (
              <p className="artist">
                {status.current_track.artist}
                {status.current_track.album ? ` — ${status.current_track.album}` : ""}
              </p>
            )}
            <p className="specs">{formatSpecs(status?.current_track)}</p>
          </div>
        </div>

        <div className="progress-wrap">
          <div
            className="progress-bar"
            onClick={handleSeekClick}
            role="slider"
            aria-label="Playback position"
            aria-valuemin={0}
            aria-valuemax={Math.round(duration)}
            aria-valuenow={Math.round(position)}
          >
            <div className="progress-fill" style={{ width: `${progressPct}%` }} />
          </div>
          <div className="time-row">
            <span>{formatTime(position)}</span>
            <span>{formatTime(status?.duration_secs)}</span>
          </div>
        </div>

        <div className="controls">
          <button onClick={() => void postApi("/api/playback/prev")}>Prev</button>
          {status?.state === "playing" ? (
            <button className="btn-accent" onClick={() => void postApi("/api/playback/pause")}>
              Pause
            </button>
          ) : (
            <button className="btn-accent" onClick={() => void postApi("/api/playback/play")}>
              Play
            </button>
          )}
          <button onClick={() => void postApi("/api/playback/stop")}>Stop</button>
          <button onClick={() => void postApi("/api/playback/next")}>Next</button>
          <button
            className={status?.repeat !== "off" ? "btn-active" : ""}
            onClick={() =>
              void postApi("/api/playback/repeat", {
                mode: nextRepeat(status?.repeat ?? "off"),
              })
            }
            title="Repeat mode"
          >
            Rpt: {(status?.repeat ?? "off").toUpperCase()}
          </button>
        </div>

        <div className="volume">
          <label htmlFor="volume-slider">
            Volume: {status?.volume ?? 100}%
            {(status?.volume ?? 100) === 100 ? " (Bit-Perfect Bypass)" : ""}
          </label>
          <input
            id="volume-slider"
            type="range"
            min={0}
            max={100}
            value={status?.volume ?? 100}
            onChange={(e) => {
              const v = Number(e.target.value);
              setStatus((prev) => (prev ? { ...prev, volume: v } : prev));
              void postApi("/api/volume", { volume: v });
            }}
          />
        </div>

        <div className="device-row">
          <label htmlFor="device-select">Output DAC</label>
          <select
            id="device-select"
            value={status?.preferred_device ?? ""}
            onChange={(e) =>
              void postApi("/api/devices/select", {
                name: e.target.value || null,
              })
            }
          >
            <option value="">System Default</option>
            {devices.map((dev) => (
              <option key={dev.name} value={dev.name}>
                {dev.name}
                {dev.max_sample_rate_hz
                  ? ` (up to ${(dev.max_sample_rate_hz / 1000).toFixed(1)} kHz)`
                  : ""}
              </option>
            ))}
          </select>
        </div>

        {error && <p className="error">{error}</p>}

        {sp && (
          <div className="signal-chain">
            <div className="meter-grid">
              <div className="meter-row">
                <span>L</span>
                <div className="meter-track">
                  <div className="meter-fill" style={{ width: `${dbToPercent(sp.peak_left_db)}%` }} />
                </div>
                <span className="meter-val">{sp.peak_left_db.toFixed(1)} dB</span>
              </div>
              <div className="meter-row">
                <span>R</span>
                <div className="meter-track">
                  <div className="meter-fill" style={{ width: `${dbToPercent(sp.peak_right_db)}%` }} />
                </div>
                <span className="meter-val">{sp.peak_right_db.toFixed(1)} dB</span>
              </div>
            </div>
            <div className="stage-list">
              {sp.stages.map((stage, i) => (
                <span key={`${stage}-${i}`} className="stage-chip">
                  {i > 0 ? "→ " : ""}
                  {stage}
                </span>
              ))}
            </div>
          </div>
        )}
      </section>

      {dsp && (
        <section className="card">
          <div className="library-header">
            <div>
              <span className="label">DSP SIGNAL CHAIN</span>
              <p className="specs">
                {dsp.enabled
                  ? "Leveller → Preamp → 10-Band EQ → Compressor → Tape → R2R → Tube → Limiter"
                  : "Bypassed — pure bit-perfect path"}
              </p>
            </div>
            <div className="dsp-actions">
              <button className="btn-small" onClick={resetEqFlat}>
                Flat
              </button>
              <button
                className={`btn-small ${dsp.enabled ? "btn-active" : ""}`}
                onClick={() => updateDsp({ ...dsp, enabled: !dsp.enabled })}
              >
                {dsp.enabled ? "DSP: ON" : "DSP: BYPASS"}
              </button>
            </div>
          </div>

          {dsp.enabled && (
            <div className="dsp-body">
              <div className="dsp-row">
                <label htmlFor="preamp-slider">
                  Preamp: {dsp.preamp_db >= 0 ? "+" : ""}
                  {dsp.preamp_db.toFixed(1)} dB
                </label>
                <input
                  id="preamp-slider"
                  type="range"
                  min={-12}
                  max={6}
                  step={0.5}
                  value={dsp.preamp_db}
                  onChange={(e) => updateDsp({ ...dsp, preamp_db: Number(e.target.value) })}
                />
              </div>

              <div className="eq-grid">
                {dsp.eq_bands.map((band, idx) => (
                  <div key={band.freq_hz} className="eq-band">
                    <span className="eq-val">
                      {band.gain_db >= 0 ? "+" : ""}
                      {band.gain_db.toFixed(1)}
                    </span>
                    <input
                      type="range"
                      min={-12}
                      max={12}
                      step={0.5}
                      value={band.gain_db}
                      onChange={(e) => updateEqGain(idx, Number(e.target.value))}
                      aria-label={`${formatFreq(band.freq_hz)} Hz`}
                    />
                    <span className="eq-freq">{formatFreq(band.freq_hz)} Hz</span>
                  </div>
                ))}
              </div>

              <div className="dsp-section">
                <div className="dsp-section-head">
                  <label className="dsp-check">
                    <input
                      type="checkbox"
                      checked={dsp.leveller.enabled}
                      onChange={(e) =>
                        updateDsp({
                          ...dsp,
                          leveller: { ...dsp.leveller, enabled: e.target.checked },
                        })
                      }
                    />
                    Leveller (ReplayGain)
                  </label>
                  <span className="eq-val">
                    {dsp.leveller.gain_db >= 0 ? "+" : ""}
                    {dsp.leveller.gain_db.toFixed(1)} dB
                  </span>
                </div>
                {dsp.leveller.enabled && (
                  <div className="dsp-row">
                    <input
                      type="range"
                      min={-20}
                      max={20}
                      step={0.5}
                      value={dsp.leveller.gain_db}
                      onChange={(e) =>
                        updateDsp({
                          ...dsp,
                          leveller: { ...dsp.leveller, gain_db: Number(e.target.value) },
                        })
                      }
                      aria-label="Leveller gain dB"
                    />
                  </div>
                )}
              </div>

              <div className="dsp-section">
                <div className="dsp-section-head">
                  <label className="dsp-check">
                    <input
                      type="checkbox"
                      checked={dsp.compressor.enabled}
                      onChange={(e) =>
                        updateDsp({
                          ...dsp,
                          compressor: { ...dsp.compressor, enabled: e.target.checked },
                        })
                      }
                    />
                    Stereo Compressor
                  </label>
                  <span className="eq-val">
                    {dsp.compressor.threshold_db.toFixed(0)} dB · {dsp.compressor.ratio.toFixed(1)}:1
                  </span>
                </div>
                {dsp.compressor.enabled && (
                  <div className="dsp-inline-grid">
                    <label className="dsp-mini">
                      <span>Threshold ({dsp.compressor.threshold_db.toFixed(0)} dB)</span>
                      <input
                        type="range"
                        min={-40}
                        max={0}
                        step={1}
                        value={dsp.compressor.threshold_db}
                        onChange={(e) =>
                          updateDsp({
                            ...dsp,
                            compressor: {
                              ...dsp.compressor,
                              threshold_db: Number(e.target.value),
                            },
                          })
                        }
                      />
                    </label>
                    <label className="dsp-mini">
                      <span>Ratio ({dsp.compressor.ratio.toFixed(1)}:1)</span>
                      <input
                        type="range"
                        min={1}
                        max={12}
                        step={0.5}
                        value={dsp.compressor.ratio}
                        onChange={(e) =>
                          updateDsp({
                            ...dsp,
                            compressor: { ...dsp.compressor, ratio: Number(e.target.value) },
                          })
                        }
                      />
                    </label>
                    <label className="dsp-mini">
                      <span>
                        Makeup ({dsp.compressor.makeup_db >= 0 ? "+" : ""}
                        {dsp.compressor.makeup_db.toFixed(1)} dB)
                      </span>
                      <input
                        type="range"
                        min={-6}
                        max={12}
                        step={0.5}
                        value={dsp.compressor.makeup_db}
                        onChange={(e) =>
                          updateDsp({
                            ...dsp,
                            compressor: {
                              ...dsp.compressor,
                              makeup_db: Number(e.target.value),
                            },
                          })
                        }
                      />
                    </label>
                  </div>
                )}
              </div>

              <div className="dsp-section">
                <div className="dsp-section-head">
                  <label className="dsp-check">
                    <input
                      type="checkbox"
                      checked={dsp.tape.enabled}
                      onChange={(e) =>
                        updateDsp({
                          ...dsp,
                          tape: { ...dsp.tape, enabled: e.target.checked },
                        })
                      }
                    />
                    Tape Machine (Neural GRU)
                  </label>
                  <select
                    className="dsp-select"
                    value={dsp.tape.model}
                    onChange={(e) =>
                      updateDsp({
                        ...dsp,
                        tape: { ...dsp.tape, model: e.target.value as TapeModelId },
                      })
                    }
                    aria-label="Tape model"
                  >
                    <option value="revox_7_5ips">Revox 7.5 ips (NAB)</option>
                    <option value="studer_15ips">Studer 15 ips (IEC)</option>
                    <option value="cassette_cro2">Cassette CrO2 (Type II)</option>
                    <option value="cassette_metal">Cassette Metal (Type IV)</option>
                  </select>
                </div>
                {dsp.tape.enabled && (
                  <label className="dsp-mini">
                    <span>Tape Mix: {Math.round(dsp.tape.wet_mix * 100)}%</span>
                    <input
                      type="range"
                      min={0}
                      max={100}
                      step={5}
                      value={Math.round(dsp.tape.wet_mix * 100)}
                      onChange={(e) =>
                        updateDsp({
                          ...dsp,
                          tape: { ...dsp.tape, wet_mix: Number(e.target.value) / 100 },
                        })
                      }
                    />
                  </label>
                )}
              </div>

              <div className="dsp-section">
                <div className="dsp-section-head">
                  <label className="dsp-check">
                    <input
                      type="checkbox"
                      checked={dsp.r2r.enabled}
                      onChange={(e) =>
                        updateDsp({
                          ...dsp,
                          r2r: { ...dsp.r2r, enabled: e.target.checked },
                        })
                      }
                    />
                    R2R DAC Modeling
                  </label>
                  <select
                    className="dsp-select"
                    value={dsp.r2r.model}
                    onChange={(e) =>
                      updateDsp({
                        ...dsp,
                        r2r: { ...dsp.r2r, model: e.target.value as R2rModel },
                      })
                    }
                    aria-label="R2R DAC model"
                  >
                    <option value="precise">Precise (20-bit PCM1704)</option>
                    <option value="warm">Warm (20-bit Discrete)</option>
                    <option value="vintage">Vintage (16-bit NOS)</option>
                  </select>
                </div>
              </div>

              <div className="dsp-section">
                <div className="dsp-section-head">
                  <label className="dsp-check">
                    <input
                      type="checkbox"
                      checked={dsp.tube.enabled}
                      onChange={(e) =>
                        updateDsp({
                          ...dsp,
                          tube: { ...dsp.tube, enabled: e.target.checked },
                        })
                      }
                    />
                    Tube Modeling (NAM A2)
                  </label>
                  <select
                    className="dsp-select"
                    value={dsp.tube.model}
                    onChange={(e) =>
                      updateDsp({
                        ...dsp,
                        tube: { ...dsp.tube, model: e.target.value as TubeModelId },
                      })
                    }
                    aria-label="Tube model"
                  >
                    <option value="12ax7a">12AX7A (High-Mu)</option>
                    <option value="12at7">12AT7 (Medium-Mu)</option>
                    <option value="5654w">JAN 5654W</option>
                    <option value="5670w">JAN 5670W</option>
                  </select>
                </div>
                {dsp.tube.enabled && (
                  <label className="dsp-mini">
                    <span>Tube Mix: {Math.round(dsp.tube.wet_mix * 100)}%</span>
                    <input
                      type="range"
                      min={0}
                      max={100}
                      step={5}
                      value={Math.round(dsp.tube.wet_mix * 100)}
                      onChange={(e) =>
                        updateDsp({
                          ...dsp,
                          tube: { ...dsp.tube, wet_mix: Number(e.target.value) / 100 },
                        })
                      }
                    />
                  </label>
                )}
              </div>

              {status?.hardware?.neural_warning && (
                <p className="tier-warn">{status.hardware.neural_warning}</p>
              )}

              <label className="dsp-check">
                <input
                  type="checkbox"
                  checked={dsp.limiter_enabled}
                  onChange={(e) => updateDsp({ ...dsp, limiter_enabled: e.target.checked })}
                />
                Brickwall Limiter ({dsp.limiter_ceiling_db.toFixed(1)} dBFS)
              </label>
            </div>
          )}
        </section>
      )}

      <section className="card library-card">
        <div className="library-header">
          <div>
            <span className="label">LOCAL LIBRARY</span>
            <p className="specs">
              {library
                ? `${totalCount} tracks · ${albums.length} albums · ${library.music_dir}`
                : "Loading..."}
            </p>
          </div>
          <div className="lib-controls-right">
            <input
              type="search"
              className="lib-search"
              placeholder="Filter library..."
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              aria-label="Filter library"
            />
            <button className="btn-small" onClick={() => void handleRescan()} disabled={rescanning}>
              {rescanning ? "Scanning..." : "Rescan"}
            </button>
          </div>
        </div>

        <div className="lib-tabs" role="tablist" aria-label="Library view">
          <button
            role="tab"
            aria-selected={activeTab === "folders"}
            className={`lib-tab ${activeTab === "folders" ? "lib-tab-active" : ""}`}
            onClick={() => setActiveTab("folders")}
          >
            Folders
          </button>
          <button
            role="tab"
            aria-selected={activeTab === "albums"}
            className={`lib-tab ${activeTab === "albums" ? "lib-tab-active" : ""}`}
            onClick={() => setActiveTab("albums")}
          >
            Albums ({albums.length})
          </button>
          <button
            role="tab"
            aria-selected={activeTab === "tracks"}
            className={`lib-tab ${activeTab === "tracks" ? "lib-tab-active" : ""}`}
            onClick={() => setActiveTab("tracks")}
          >
            All Tracks ({totalCount})
          </button>
        </div>

        {activeTab === "folders" && (
          <>
            {browse && (
              <div className="browse-bar">
                <nav className="breadcrumbs" aria-label="Folder breadcrumbs">
                  {browse.breadcrumbs.map((crumb, idx) => (
                    <span key={crumb.path || "root"} className="crumb-item">
                      {idx > 0 && <span className="crumb-sep">/</span>}
                      <button
                        className={`crumb-btn ${
                          idx === browse.breadcrumbs.length - 1 ? "crumb-current" : ""
                        }`}
                        onClick={() => void fetchBrowse(crumb.path)}
                      >
                        {crumb.name}
                      </button>
                    </span>
                  ))}
                </nav>
                {browse.total_subtree_tracks > 0 && (
                  <div className="folder-actions">
                    <button
                      className="btn-small"
                      onClick={() =>
                        void postApi("/api/playback/play-folder", { path: browse.path })
                      }
                    >
                      Play Folder
                    </button>
                    <button
                      className="btn-small"
                      onClick={() =>
                        void postApi("/api/queue/enqueue-folder", { path: browse.path })
                      }
                    >
                      + Queue
                    </button>
                  </div>
                )}
              </div>
            )}

            {filteredFolders.length > 0 && (
              <div className="folder-grid">
                {filteredFolders.map((folder) => (
                  <button
                    key={folder.path}
                    className="folder-card"
                    onClick={() => void fetchBrowse(folder.path)}
                  >
                    <div className="folder-art-wrap">
                      <ArtworkImage
                        hash={folder.artwork_hash}
                        size="thumb"
                        alt={folder.name}
                        className="folder-art"
                        variant="folder"
                      />
                      <span className="folder-count-badge">
                        {folder.subfolder_count > 0
                          ? `${folder.subfolder_count} dir · ${folder.track_count}`
                          : `${folder.track_count} trk`}
                      </span>
                    </div>
                    <span className="folder-title">{folder.name}</span>
                    {folder.subtitle && <span className="folder-sub">{folder.subtitle}</span>}
                  </button>
                ))}
              </div>
            )}

            {filteredDirectTracks.length > 0 && (
              <ul className="track-list">
                {filteredDirectTracks.map((track) => {
                  const isCurrent = status?.current_track?.path === track.path;
                  const sub = isSingleAlbumFolder
                    ? track.artist ?? formatSpecs(track)
                    : track.artist
                      ? track.album
                        ? `${track.artist} · ${track.album}`
                        : track.artist
                      : formatSpecs(track);
                  return (
                    <li key={track.path} className={`track-row ${isCurrent ? "track-row-active" : ""}`}>
                      <button
                        className="track-play-hit"
                        onClick={() =>
                          void postApi("/api/playback/play-folder", {
                            path: browse?.path ?? "",
                            start_track_path: track.path,
                          })
                        }
                      >
                        <ArtworkImage
                          hash={track.artwork_hash}
                          size="thumb"
                          alt={track.title}
                          className="track-thumb"
                          variant="track"
                        />
                        <div className="track-row-main">
                          <span className="track-row-title">{track.title}</span>
                          <span className="track-row-sub">{sub}</span>
                        </div>
                      </button>
                      <div className="track-row-right">
                        <span className="track-spec-pill">
                          {formatShortSpec(track.sample_rate_hz, track.bits_per_sample)}
                        </span>
                        <span className="track-row-time">{formatTime(track.duration_secs)}</span>
                        <button
                          className="btn-icon"
                          title="Add to queue"
                          onClick={() => void postApi("/api/queue/enqueue", { path: track.path })}
                        >
                          +
                        </button>
                      </div>
                    </li>
                  );
                })}
              </ul>
            )}

            {browse &&
              filteredFolders.length === 0 &&
              filteredDirectTracks.length === 0 &&
              totalCount === 0 && (
                <p className="empty-hint">
                  No audio files found. Start the server with{" "}
                  <code>PLINTHA_MUSIC_DIR=/path/to/music</code> and click Rescan.
                </p>
              )}

            {browse &&
              totalCount > 0 &&
              filteredFolders.length === 0 &&
              filteredDirectTracks.length === 0 && (
                <p className="empty-hint">No folders or tracks match "{searchQuery}".</p>
              )}
          </>
        )}

        {activeTab === "albums" && (
          <>
            {filteredAlbums.length > 0 ? (
              <div className="album-grid">
                {filteredAlbums.map((album) => (
                  <div key={album.id} className="album-card">
                    <button
                      className="album-card-open"
                      onClick={() => {
                        setActiveTab("folders");
                        void fetchBrowse(album.folder_path);
                      }}
                    >
                      <div className="folder-art-wrap">
                        <ArtworkImage
                          hash={album.artwork_hash}
                          size="thumb"
                          alt={album.album}
                          className="folder-art"
                          variant="album"
                        />
                        <span className="folder-count-badge">
                          {album.track_count} trk
                        </span>
                      </div>
                      <span className="folder-title">{album.album}</span>
                      <span className="folder-sub">{album.artist}</span>
                    </button>
                    <button
                      className="album-play-btn"
                      onClick={() =>
                        void postApi("/api/playback/play-folder", { path: album.folder_path })
                      }
                    >
                      Play Album
                    </button>
                  </div>
                ))}
              </div>
            ) : (
              <p className="empty-hint">No albums found.</p>
            )}
          </>
        )}

        {activeTab === "tracks" && (
          <>
            {filteredAllTracks.length > 0 ? (
              <ul className="track-list">
                {filteredAllTracks.map((track) => {
                  const isCurrent = status?.current_track?.path === track.path;
                  return (
                    <li key={track.path} className={`track-row ${isCurrent ? "track-row-active" : ""}`}>
                      <button
                        className="track-play-hit"
                        onClick={() => void postApi("/api/playback/play", { path: track.path })}
                      >
                        <ArtworkImage
                          hash={track.artwork_hash}
                          size="thumb"
                          alt={track.title}
                          className="track-thumb"
                          variant="track"
                        />
                        <div className="track-row-main">
                          <span className="track-row-title">{track.title}</span>
                          <span className="track-row-sub">
                            {track.artist
                              ? track.album
                                ? `${track.artist} · ${track.album}`
                                : track.artist
                              : formatSpecs(track)}
                          </span>
                        </div>
                      </button>
                      <div className="track-row-right">
                        <span className="track-spec-pill">
                          {formatShortSpec(track.sample_rate_hz, track.bits_per_sample)}
                        </span>
                        <span className="track-row-time">{formatTime(track.duration_secs)}</span>
                        <button
                          className="btn-icon"
                          title="Add to queue"
                          onClick={() => void postApi("/api/queue/enqueue", { path: track.path })}
                        >
                          +
                        </button>
                      </div>
                    </li>
                  );
                })}
              </ul>
            ) : (
              <p className="empty-hint">
                No audio files found. Start the server with{" "}
                <code>PLINTHA_MUSIC_DIR=/path/to/music</code> and click Rescan.
              </p>
            )}
          </>
        )}
      </section>

      <footer className="footer-credits">
        <span>Plintha (MIT)</span>
        <span>·</span>
        <a
          href="https://github.com/sdatkinson/NeuralAmpModelerCore"
          target="_blank"
          rel="noreferrer"
        >
          NeuralAmpModelerCore
        </a>
        <span>/</span>
        <a
          href="https://github.com/sdatkinson/neural-amp-modeler"
          target="_blank"
          rel="noreferrer"
        >
          neural-amp-modeler
        </a>
        <span>(Steven Atkinson, MIT)</span>
        <span>·</span>
        <a
          href="https://github.com/01tot10/neural-tape-modeling"
          target="_blank"
          rel="noreferrer"
        >
          neural-tape-modeling
        </a>
        <span>(01tot10, MIT)</span>
        <span>·</span>
        <a href="https://github.com/pdeljanov/Symphonia" target="_blank" rel="noreferrer">
          Symphonia
        </a>
      </footer>
    </main>
  );
}
