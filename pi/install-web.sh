#!/bin/bash
# Adds the web page to a Pi already set up with install.sh. The page stays on
# the Pi until something such as Tailscale Funnel passes visitors to it.
# Usage: ./pi/install-web.sh [USERNAME]    Run again to change the password.
set -euo pipefail
cd "$(dirname "$0")"

viewer="${1:-viewer}"
if [ ! -d /var/log/meshtastic ]; then
    echo "Run install.sh first." >&2
    exit 1
fi
sudo install -D -m 644 web.py /usr/local/lib/meshtastic/web.py
sudo python3 /usr/local/lib/meshtastic/web.py set-password /etc/meshtastic-web.auth "$viewer"
sudo install -m 644 systemd-web/meshtastic-web.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable meshtastic-web.service
sudo systemctl restart meshtastic-web.service
sleep 3
status="$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8080/ || true)"
if [ "$status" != 401 ]; then
    echo "The page did not ask for a login as expected (answer: $status)." >&2
    systemctl --no-pager --lines=10 status meshtastic-web.service || true
    exit 1
fi
echo "The page is running on the Pi and asks for a login."
