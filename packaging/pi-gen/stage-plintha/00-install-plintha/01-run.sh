#!/bin/bash -e

# Copy prebuilt aarch64 Plintha binary into image rootfs
install -m 0755 files/plintha "${ROOTFS_DIR}/usr/local/bin/plintha"

# Install systemd service
install -m 0644 files/plintha.service "${ROOTFS_DIR}/etc/systemd/system/plintha.service"

# Advertise Plintha Web UI over mDNS (http://plintha.local:8080)
install -d "${ROOTFS_DIR}/etc/avahi/services"
install -m 0644 files/plintha-avahi.service "${ROOTFS_DIR}/etc/avahi/services/plintha.service"

on_chroot << 'EOF'
if ! id -u plintha >/dev/null 2>&1; then
  useradd --system --home-dir /var/lib/plintha --shell /usr/sbin/nologin --groups audio plintha
else
  usermod -aG audio plintha
fi
mkdir -p /var/lib/plintha/music
chown -R plintha:audio /var/lib/plintha
systemctl enable avahi-daemon.service
systemctl enable plintha.service
EOF
