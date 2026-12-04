import { useCallback, useEffect, useState } from "react";

type PlaybackState = "stopped" | "playing" | "paused";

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

interface PlayerStatus {
  state: PlaybackState;
  volume: number;
  position_secs: number;
  duration_secs: number | null;
  current_track: TrackInfo | null;
  queue_len: number;
  queue_index: number | null;
  output_device: string | null;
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

export function App() {
  const [status, setStatus] = useState<PlayerStatus | null>(null);
  const [library, setLibrary] = useState<LibraryResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [rescanning, setRescanning] = useState(false);

  const fetchStatus = useCallback(async () => {
    try {
      const res = await fetch("/api/status");
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      setStatus(await res.json());
      setError(null);
    } catch {
      setError("Backend not reachable (start plintha-server on :8080)");
    }
  }, []);

  const fetchLibrary = useCallback(async () => {
    try {
      const res = await fetch("/api/library");
      if (!res.ok) return;
      setLibrary(await res.json());
    } catch {
      // handled by status fetch
    }
  }, []);

  async function sendPlayback(
    action: "play" | "pause" | "stop" | "next" | "prev",
    body?: Record<string, unknown>
  ) {
    try {
      const res = await fetch(`/api/playback/${action}`, {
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
      setError("Failed to send playback command");
    }
  }

  async function handleRescan() {
    setRescanning(true);
    try {
      const res = await fetch("/api/library/rescan", { method: "POST" });
      if (res.ok) {
        setLibrary(await res.json());
      }
    } finally {
      setRescanning(false);
    }
  }

  async function updateVolume(volume: number) {
    setStatus((prev) => (prev ? { ...prev, volume } : prev));
    try {
      const res = await fetch("/api/volume", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ volume }),
      });
      if (res.ok) {
        setStatus(await res.json());
      }
    } catch {
      setError("Failed to update volume");
    }
  }

  useEffect(() => {
    void fetchStatus();
    void fetchLibrary();
  }, [fetchStatus, fetchLibrary]);

  useEffect(() => {
    if (status?.state !== "playing") return;
    const id = window.setInterval(() => {
      void fetchStatus();
    }, 1000);
    return () => window.clearInterval(id);
  }, [status?.state, fetchStatus]);

  const duration = status?.duration_secs ?? 0;
  const position = status?.position_secs ?? 0;
  const progressPct = duration > 0 ? Math.min(100, (position / duration) * 100) : 0;

  return (
    <main className="shell">
      <header className="header">
        <div className="brand">
          <img src="/logo-wordmark.png" alt="Plintha" className="brand-wordmark" />
        </div>
        <div className="header-meta">
          {status?.output_device && (
            <span className="device-pill" title={status.output_device}>
              {status.output_device}
            </span>
          )}
          <span className={`badge ${error ? "badge-offline" : "badge-online"}`}>
            {error ? "Offline" : status?.state ?? "Connecting..."}
          </span>
        </div>
      </header>

      <section className="card">
        <div className="track-meta">
          <span className="label">NOW PLAYING</span>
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
          <div className="progress-bar">
            <div className="progress-fill" style={{ width: `${progressPct}%` }} />
          </div>
          <div className="time-row">
            <span>{formatTime(position)}</span>
            <span>{formatTime(status?.duration_secs)}</span>
          </div>
        </div>

        <div className="controls">
          <button onClick={() => void sendPlayback("prev")}>Prev</button>
          {status?.state === "playing" ? (
            <button className="btn-accent" onClick={() => void sendPlayback("pause")}>
              Pause
            </button>
          ) : (
            <button className="btn-accent" onClick={() => void sendPlayback("play")}>
              Play
            </button>
          )}
          <button onClick={() => void sendPlayback("stop")}>Stop</button>
          <button onClick={() => void sendPlayback("next")}>Next</button>
        </div>

        <div className="volume">
          <label htmlFor="volume-slider">Volume: {status?.volume ?? 80}%</label>
          <input
            id="volume-slider"
            type="range"
            min={0}
            max={100}
            value={status?.volume ?? 80}
            onChange={(e) => void updateVolume(Number(e.target.value))}
          />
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
                    onClick={() => void sendPlayback("play", { path: track.path })}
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
            No audio files found. Start the server with <code>PLINTHA_MUSIC_DIR=/path/to/music</code>{" "}
            and click Rescan.
          </p>
        )}
      </section>
    </main>
  );
}
