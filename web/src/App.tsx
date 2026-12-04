import { useEffect, useState } from "react";

type PlaybackState = "stopped" | "playing" | "paused";

interface TrackInfo {
  path: string;
  title: string;
  sample_rate_hz: number | null;
  channels: number | null;
  bits_per_sample: number | null;
}

interface PlayerStatus {
  state: PlaybackState;
  volume: number;
  current_track: TrackInfo | null;
}

export function App() {
  const [status, setStatus] = useState<PlayerStatus | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function fetchStatus() {
    try {
      const res = await fetch("/api/status");
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const data: PlayerStatus = await res.json();
      setStatus(data);
      setError(null);
    } catch {
      setError("Backend not reachable (start plintha-server on :8080)");
    }
  }

  async function sendPlayback(action: "play" | "pause" | "stop") {
    try {
      const res = await fetch(`/api/playback/${action}`, { method: "POST" });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      setStatus(await res.json());
      setError(null);
    } catch {
      setError("Failed to send playback command");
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
  }, []);

  return (
    <main className="shell">
      <header className="header">
        <div className="brand">
          <img src="/logo.jpg" alt="Plintha" className="brand-logo" />
          <div>
            <h1>Plintha</h1>
            <p className="subtitle">Open-source Audio Player</p>
          </div>
        </div>
        <span className={`badge ${error ? "badge-offline" : "badge-online"}`}>
          {error ? "Offline" : status?.state ?? "Connecting..."}
        </span>
      </header>

      <section className="card">
        <div className="track-meta">
          <span className="label">NOW PLAYING</span>
          <h2>{status?.current_track?.title ?? "No track loaded"}</h2>
          <p className="specs">
            {status?.current_track?.sample_rate_hz
              ? `${(status.current_track.sample_rate_hz / 1000).toFixed(1)} kHz • ${status.current_track.bits_per_sample ?? 16}-bit`
              : "Ready for FLAC / WAV / ALAC / MP3 / OGG"}
          </p>
        </div>

        <div className="controls">
          <button onClick={() => void sendPlayback("play")}>Play</button>
          <button onClick={() => void sendPlayback("pause")}>Pause</button>
          <button onClick={() => void sendPlayback("stop")}>Stop</button>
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
    </main>
  );
}
