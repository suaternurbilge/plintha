#!/usr/bin/env sh
set -eu

cat <<'EOF'
 ____  _ _       _   _
|  _ \| (_)_ __ | |_| |__   __ _
| |_) | | | '_ \| __| '_ \ / _` |
|  __/| | | | | | |_| | | | (_| |
|_|   |_|_|_| |_|\__|_| |_|\__,_|

Plintha — Open-source audio player for Raspberry Pi, Orange Pi & any Linux SBC.

Prebuilt multi-arch binaries (aarch64 / armv7 / x86_64) are coming soon.
In the meantime, build from source:

  git clone https://github.com/suaternurbilge/plintha.git
  cd plintha
  cargo run -p plintha-server

GitHub: https://github.com/suaternurbilge/plintha
GitLab: https://gitlab.com/ernurbilge/plintha
EOF
