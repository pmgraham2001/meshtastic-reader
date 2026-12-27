#!/bin/bash
# Sets up a Raspberry Pi as a Meshtastic logging server. Safe to run again,
# for example after `git pull`. Run as your normal user, not with sudo.
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$(id -u)" -eq 0 ]; then
    echo "Run this as your normal user, without sudo. It asks for sudo when needed." >&2
    exit 1
fi
if [ "$(uname -s)" != Linux ] || ! command -v apt-get >/dev/null; then
    echo "This is for Raspberry Pi OS." >&2
    exit 1
fi

echo "== Packages"
sudo apt-get update
sudo apt-get install -y build-essential cmake curl python3 samba

echo "== Rust"
# The packaged Rust can be too old, so use the official installer.
if [ ! -x "$HOME/.cargo/bin/cargo" ]; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi

echo "== Build (a few minutes the first time)"
"$HOME/.cargo/bin/cargo" build --release --locked

echo "== Logger and watcher"
if ! id meshlog >/dev/null 2>&1; then
    sudo useradd --system --no-create-home --shell /usr/sbin/nologin meshlog
fi
sudo install -m 755 target/release/meshtastic-reader /usr/local/bin/meshtastic-reader
sudo install -D -m 644 pi/watch_log.py /usr/local/lib/meshtastic/watch_log.py
# The settings are yours once installed, so never overwrite them.
if [ ! -e /etc/meshtastic-logger.conf ]; then
    sudo install -m 600 pi/meshtastic-logger.conf /etc/meshtastic-logger.conf
fi
sudo install -m 644 pi/systemd/* /etc/systemd/system/
sudo systemctl daemon-reload
# Makes the logger wait for the right time, as it names files by date.
sudo systemctl enable systemd-time-wait-sync.service
sudo systemctl enable meshtastic-logger.service meshtastic-watcher.service
sudo systemctl restart meshtastic-logger.service meshtastic-watcher.service
sudo systemctl enable --now meshtastic-compress.timer

echo "== Shared folder"
sed "s/@USER@/$USER/" pi/samba.conf | sudo tee /etc/samba/meshtastic.conf >/dev/null
include='include = /etc/samba/meshtastic.conf'
if ! grep -qxF "$include" /etc/samba/smb.conf; then
    printf '\n%s\n' "$include" | sudo tee -a /etc/samba/smb.conf >/dev/null
fi
testparm -s >/dev/null
if ! sudo pdbedit -L | grep -q "^$USER:"; then
    echo "Choose a password for opening the shared folder as '$USER':"
    sudo smbpasswd -a "$USER"
fi
sudo systemctl restart smbd

echo "== Check"
sleep 5
systemctl --no-pager --lines=5 status meshtastic-logger.service meshtastic-watcher.service || true
echo
echo "Logs:   /var/log/meshtastic"
echo "Finder: smb://$(hostname).local/meshtastic (user $USER)"
