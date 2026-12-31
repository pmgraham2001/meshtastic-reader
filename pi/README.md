# Raspberry Pi logging server

Logs the Meshtastic topic around the clock, shares the logs on the home network,
and reports when a node needs attention. For 64-bit Raspberry Pi OS.

## Install

```bash
sudo apt update && sudo apt install -y git
git clone https://github.com/pmgraham2001/meshtastic-reader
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

## Web page for other people (optional)

A read-only page with each node's status, recent alerts and the daily logs. It
leaves out positions and text messages, and needs a username and password.

```bash
./pi/install-web.sh
```

The page can then only be opened on the Pi itself. To put it on the internet with
[Tailscale Funnel](https://tailscale.com/kb/1223/funnel), create an account, then:

```bash
curl -fsSL https://tailscale.com/install.sh | sh
sudo tailscale up
sudo tailscale funnel --bg 8080
```

It prints the address, which includes the Pi's name and is listed publicly, so
the password is what protects the page. `sudo tailscale funnel reset` takes it
off the internet. Run `install-web.sh` again to change the password.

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
sudo systemctl disable --now meshtastic-logger meshtastic-watcher meshtastic-compress.timer meshtastic-web
sudo rm /etc/systemd/system/meshtastic-* /etc/samba/meshtastic.conf /etc/meshtastic-web.auth
sudo sed -i '\|/etc/samba/meshtastic.conf|d' /etc/samba/smb.conf
sudo systemctl restart smbd
```

The logs stay in `/var/log/meshtastic`.
