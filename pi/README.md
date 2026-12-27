# Raspberry Pi logging server

Logs the Meshtastic topic around the clock, shares the logs on the home network,
and reports when a node needs attention. For 64-bit Raspberry Pi OS.

## Install

The repository is private, so sign in to GitHub on the Pi first:

```bash
sudo apt update && sudo apt install -y git gh
gh auth login
gh repo clone pmgraham2001/meshtastic-reader
cd meshtastic-reader
./pi/install.sh
```

If `pi/` is missing, it has not been merged yet: run
`git switch daily-log-files` before the last command.

The script installs build tools, Samba and Rust (from rustup.rs), builds the
client, and starts everything now and at each power-on. It asks you to choose a
password for the shared folder. To update later, run `git pull` and then the
script again; your settings are kept.

## Read the logs

In Finder, choose Go > Connect to Server and enter
`smb://HOSTNAME.local/meshtastic`. The share is read-only.

| File | Contents |
| --- | --- |
| `meshtastic-2026-12-27.log` | One day's messages; compressed to `.log.gz` after about a week |
| `alerts.log` | Nodes that are new, restarted, silent or missing temperature |

Nothing is deleted automatically. Do not forward ports to the Pi from your
router; the share is meant for the home network only.

## Settings

`sudo nano /etc/meshtastic-logger.conf` sets the topic and, optionally, an
[ntfy](https://ntfy.sh) address for phone notifications.

## Check on it

```bash
systemctl status meshtastic-logger meshtastic-watcher
journalctl -u meshtastic-logger -u meshtastic-watcher -n 50
```

## Remove

```bash
sudo systemctl disable --now meshtastic-logger meshtastic-watcher meshtastic-compress.timer
sudo rm /etc/systemd/system/meshtastic-* /etc/samba/meshtastic.conf
sudo sed -i '\|/etc/samba/meshtastic.conf|d' /etc/samba/smb.conf
sudo systemctl restart smbd
```

The logs stay in `/var/log/meshtastic`.
