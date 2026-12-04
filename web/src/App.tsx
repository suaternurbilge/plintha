import { useCallback, useEffect, useState } from "react";

type PlaybackState = "stopped" | "playing" | "paused";
type RepeatMode = "off" | "all" | "one";

interface TrackInfo {
  path: string;
  title: string;
  artist: string | null;
  album: string | null;
  sample_rate_hz: number | null;
  channels: number | null;
  bits_per_sample: number | null;
  duration_secs: number | null;
}

interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
  min_sample_rate_hz: number | null;
  max_sample_rate_hz: number | null;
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
  underruns: number;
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

function nextRepeat(current: RepeatMode): RepeatMode {
  if (current === "off") return "all";
  if (current === "all") return "one";
  return "off";
}

export function App() {
  const [status, setStatus] = useState<PlayerStatus | null>(null);
  const [library, setLibrary] = useState<LibraryResponse | null>(null);
  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [wsConnected, setWsConnected] = useState(false);
  const [rescanning, setRescanning] = useState(false);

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
    void fetchLibrary();
    void fetchDevices();

    return () => {
      disposed = true;
      if (reconnectTimer != null) window.clearTimeout(reconnectTimer);
      ws?.close();
    };
  }, [fetchLibrary, fetchDevices]);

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
      if (res.ok) setLibrary(await res.json());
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

  return (
    <main className="shell">
      <header className="header">
        <div className="brand">
          <img src="/logo-wordmark.png" alt="Plintha" className="brand-wordmark" />
        </div>
        <div className="header-meta">
          <span className={`badge ${!wsConnected ? "badge-offline" : "badge-online"}`}>
            {!wsConnected ? "Offline" : status?.state ?? "Connected"}
          </span>
        </div>
      </header>

      <section className="card">
        <div className="track-meta">
          <div className="meta-top">
            <span className="label">NOW PLAYING</span>
            {sp && (
              <span className={`signal-pill ${sp.bit_perfect ? "signal-bp" : "signal-dsp"}`}>
                {sp.bit_perfect ? "BIT-PERFECT" : sp.resampling ? "RESAMPLED" : "DSP VOLUME"} ·{" "}
                {(sp.output_sample_rate_hz / 1000).toFixed(1)} kHz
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
      </section>

      <section className="card library-card">
        <div className="library-header">
          <div>
            <span className="label">LOCAL LIBRARY</span>
            <p className="specs">
              {library ? `${library.tracks.length} tracks · ${library.music_dir}` : "Loading..."}
            </p>
          </div>
          <button className="btn-small" onClick={() => void handleRescan()} disabled={rescanning}>
            {rescanning ? "Scanning..." : "Rescan"}
          </button>
        </div>

        {library && library.tracks.length > 0 ? (
          <ul className="track-list">
            {library.tracks.map((track) => {
              const isCurrent = status?.current_track?.path === track.path;
              return (
                <li key={track.path}>
                  <button
                    className={`track-row ${isCurrent ? "track-row-active" : ""}`}
                    onClick={() => void postApi("/api/playback/play", { path: track.path })}
                  >
                    <div className="track-row-main">
                      <span className="track-row-title">{track.title}</span>
                      <span className="track-row-sub">
                        {track.artist ?? formatSpecs(track)}
                      </span>
                    </div>
                    <span className="track-row-time">{formatTime(track.duration_secs)}</span>
                  </button>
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
      </section>
    </main>
  );
}
