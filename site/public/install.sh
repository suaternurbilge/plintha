#!/usr/bin/env sh
set -eu

REPO="suaternurbilge/plintha"
INSTALL_BIN="/usr/local/bin/plintha"
DATA_DIR="/var/lib/plintha"
MUSIC_DIR="${PLINTHA_MUSIC_DIR:-$DATA_DIR/music}"
SERVICE_FILE="/etc/systemd/system/plintha.service"
VERSION="${PLINTHA_VERSION:-latest}"

log() {
  printf '[plintha] %s\n' "$1"
}

fail() {
  printf '[plintha] ERROR: %s\n' "$1" >&2
  exit 1
}

if [ "$(uname -s)" != "Linux" ]; then
  fail "This installer supports Linux (Raspberry Pi OS, Armbian, Debian, Ubuntu, etc.)."
fi

if [ "$(id -u)" -eq 0 ]; then
  SUDO=""
else
  command -v sudo >/dev/null 2>&1 || fail "Please run as root or install sudo."
  SUDO="sudo"
fi

if [ -r /proc/device-tree/model ]; then
  BOARD="$(tr -d '\0' < /proc/device-tree/model)"
  log "Detected board: $BOARD"
  case "$BOARD" in
    "Raspberry Pi Zero 2"*|"Raspberry Pi 3"*)
      log "Tier 2 board detected ($BOARD): Bit-Perfect playback, 10-band EQ, Compressor, Leveller, and R2R DAC Modeling are fully supported."
      log "Note: Neural DSP models (NAM A2-Full / Tape GRU) require a Tier 1 device (Raspberry Pi 4/5, Orange Pi 5, or x86_64)."
      ;;
    "Raspberry Pi Zero"*|"Raspberry Pi 2"*|"Raspberry Pi Model"*)
      if [ "${PLINTHA_FORCE_INSTALL:-0}" != "1" ]; then
        fail "Unsupported board: $BOARD (Plintha requires 64-bit hardware: Raspberry Pi Zero 2 W / Pi 3B+ / Pi 4 / Pi 5, Orange Pi 5, or x86_64)"
      fi
      ;;
  esac
fi

RAW_ARCH="$(uname -m)"
case "$RAW_ARCH" in
  aarch64|arm64) ARCH="aarch64" ;;
  x86_64|amd64) ARCH="x86_64" ;;
  *) fail "Unsupported architecture: $RAW_ARCH (Plintha requires 64-bit Linux: aarch64 [Raspberry Pi Zero 2 W / Pi 3B+ / Pi 4 / Pi 5, Orange Pi 5] or x86_64)" ;;
esac

ASSET="plintha-linux-${ARCH}"
if [ "$VERSION" = "latest" ]; then
  BASE_URL="https://github.com/${REPO}/releases/latest/download"
else
  BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
fi

command -v curl >/dev/null 2>&1 || fail "curl is required."

# Ensure ALSA runtime library is available on Debian/Ubuntu/Raspberry Pi OS/Armbian
if command -v apt-get >/dev/null 2>&1; then
  if ! ldconfig -p 2>/dev/null | grep -q 'libasound\.so\.2'; then
    log "Installing ALSA runtime library..."
    $SUDO apt-get update -qq
    $SUDO apt-get install -y -qq libasound2t64 >/dev/null 2>&1 || $SUDO apt-get install -y -qq libasound2 >/dev/null 2>&1 || true
  fi
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

log "Downloading ${ASSET} (${VERSION})..."
if ! curl -fsSL "${BASE_URL}/${ASSET}" -o "${TMP_DIR}/${ASSET}"; then
  fail "Could not download ${BASE_URL}/${ASSET}. Check https://github.com/${REPO}/releases"
fi

if curl -fsSL "${BASE_URL}/SHA256SUMS" -o "${TMP_DIR}/SHA256SUMS" 2>/dev/null; then
  if command -v sha256sum >/dev/null 2>&1; then
    log "Verifying SHA256 checksum..."
    (cd "$TMP_DIR" && grep " ${ASSET}$" SHA256SUMS | sha256sum -c - >/dev/null) || fail "Checksum verification failed!"
  fi
fi

log "Installing binary to ${INSTALL_BIN}..."
$SUDO install -m 0755 "${TMP_DIR}/${ASSET}" "${INSTALL_BIN}"

if ! id -u plintha >/dev/null 2>&1; then
  log "Creating system user 'plintha' (audio group)..."
  $SUDO useradd --system --home-dir "$DATA_DIR" --shell /usr/sbin/nologin --groups audio plintha 2>/dev/null \
    || $SUDO adduser --system --home "$DATA_DIR" --shell /usr/sbin/nologin --ingroup audio plintha 2>/dev/null \
    || true
fi

$SUDO mkdir -p "$MUSIC_DIR"
$SUDO chown -R plintha:audio "$DATA_DIR" 2>/dev/null || true

if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  log "Configuring systemd service..."
  $SUDO tee "$SERVICE_FILE" >/dev/null <<EOF
[Unit]
Description=Plintha Audio Player
After=network-online.target sound.target
Wants=network-online.target

[Service]
Type=simple
User=plintha
Group=audio
SupplementaryGroups=audio
Environment=PLINTHA_ADDR=0.0.0.0:8080
Environment=PLINTHA_MUSIC_DIR=${MUSIC_DIR}
Environment=RUST_LOG=plintha_server=info,plintha_engine=info
ExecStart=${INSTALL_BIN}
Restart=on-failure
RestartSec=3
NoNewPrivileges=true

[Install]
WantedBy=multi-user.target
EOF

  $SUDO systemctl daemon-reload
  $SUDO systemctl enable --now plintha.service
  log "Plintha service is running!"
else
  log "systemd not detected. Start manually with: PLINTHA_MUSIC_DIR=${MUSIC_DIR} ${INSTALL_BIN}"
fi

HOST_NAME="$(hostname 2>/dev/null || echo 'localhost')"
IP_ADDR="$(hostname -I 2>/dev/null | awk '{print $1}' || true)"

printf '\n'
log "Installation complete!"
log "Music folder : ${MUSIC_DIR}"
log "Web UI       : http://${HOST_NAME}.local:8080"
if [ -n "$IP_ADDR" ]; then
  log "Local IP     : http://${IP_ADDR}:8080"
fi
