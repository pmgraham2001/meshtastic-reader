#!/usr/bin/env python3
"""Read-only web page for the logs: node status, alerts and daily files.

    web.py set-password AUTH_FILE USER    choose the login
    web.py serve LOG_DIR AUTH_FILE [PORT]

Listens on this computer only, so something that adds HTTPS, such as Tailscale
Funnel, has to pass visitors on. Only the kinds of message in SHOWN leave the
Pi: positions and text messages are left out of the page and the downloads.
"""
import base64
import getpass
import gzip
import hashlib
import hmac
import json
import os
import re
import sys
import threading
import time
from datetime import datetime
from html import escape
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

LOG_NAME = re.compile(r"meshtastic-(\d{4}-\d\d-\d\d)\.log(\.gz)?")
LINE = re.compile(r"(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d) ([A-Z]+) +\[[^\]]*\] (.*)")
SENDER = re.compile(r"(?:(.*?) \()?(![0-9a-f]{8})\)? -> ")
SHOWN = {"TELEMETRY", "NODEINFO"}
QUIET = 75 * 60  # the least frequent reports come once an hour
ROUNDS = 300_000
MAX_FAILURES = 20  # wrong logins a minute, from everyone together

STYLE = """
:root { color-scheme: light dark; --line: #8884; --soft: #777; --ok: #18794e; --bad: #c62a2f }
@media (prefers-color-scheme: dark) { :root { --soft: #aaa; --ok: #4cc38a; --bad: #ff8589 } }
body { font: 16px/1.5 system-ui, sans-serif; max-width: 56rem; margin: 0 auto; padding: 1.5rem 1rem }
h1 { font-size: 1.5rem; margin: 0 } h2 { font-size: 1.1rem; margin: 2rem 0 .5rem }
.soft { color: var(--soft) } .ok { color: var(--ok) } .bad { color: var(--bad); font-weight: 600 }
.wide { overflow-x: auto } table { border-collapse: collapse; width: 100% }
th, td { text-align: left; padding: .5rem .75rem .5rem 0; border-bottom: 1px solid var(--line); white-space: nowrap }
th { font-weight: 600 } ul { list-style: none; padding: 0 } li { padding: .25rem 0; overflow-wrap: anywhere }
"""


def parse(line):
    """Splits a log line into time, kind and message, if it may be shown."""
    match = LINE.fullmatch(line)
    if not match:
        return None
    when, kind, message = match.groups()
    if kind == "RAW" and message.startswith('{"diag"'):
        try:
            report = json.loads(message)
        except ValueError:
            return None
        return (when, "DIAG", report) if isinstance(report, dict) else None
    return (when, kind, message) if kind in SHOWN else None


def open_log(path):
    opener = gzip.open if path.suffix == ".gz" else open
    return opener(path, "rt", encoding="utf-8", errors="replace", newline="\n")


def shareable(path):
    with open_log(path) as file:
        return "".join(line for line in file if parse(line.rstrip("\n"))).encode()


def log_files(directory):
    """Newest first."""
    return sorted((f for f in directory.iterdir() if LOG_NAME.fullmatch(f.name)), reverse=True)


def seconds(when):
    return datetime.strptime(when, "%Y-%m-%d %H:%M:%S").timestamp()


def read_nodes(paths):
    nodes = {}
    for path in paths:
        with open_log(path) as file:
            for line in file:
                parsed = parse(line.rstrip("\n"))
                if not parsed:
                    continue
                when, kind, message = parsed
                name = up = climate = None
                if kind == "DIAG":
                    node_id = message.get("node")
                    if not re.fullmatch(r"![0-9a-f]{8}", str(node_id)):
                        continue
                    if isinstance(message.get("uptime"), (int, float)):
                        up = message["uptime"]
                else:
                    sender = SENDER.match(message)
                    if not sender:
                        continue
                    name, node_id = sender.groups()
                    if kind == "TELEMETRY":
                        found = re.search(r"\| up (\d+)h", message)
                        up = int(found[1]) * 3600 if found else None
                        found = re.search(r"(-?\d+\.\d°C)(?: \| (\d+% RH))?", message)
                        climate = " · ".join(filter(None, found.groups())) if found else None
                node = nodes.setdefault(node_id, {"name": "", "up": None, "climate": None})
                node["heard"] = when
                node["name"] = name or node["name"]
                if up is not None:
                    node["up"] = (up, when)
                if climate:
                    node["climate"] = (climate, when)
    return nodes


def ago(age):
    minutes = max(0, int(age // 60))
    if minutes < 1:
        return "just now"
    if minutes < 120:
        return f"{minutes} min ago"
    return f"{minutes // 60} h ago" if minutes < 2880 else f"{minutes // 1440} days ago"


def duration(length):
    hours = int(length // 3600)
    return f"{hours} h" if hours < 72 else f"{hours // 24} days"


def page(directory, now):
    files = log_files(directory)
    nodes = read_nodes(reversed(files[:2]))
    rows = []
    for node_id, node in sorted(nodes.items(), key=lambda item: item[1]["name"] or item[0]):
        age = now - seconds(node["heard"])
        quiet = age > QUIET
        climate = "–"
        if node["climate"]:
            value, when = node["climate"]
            climate = f'{escape(value)} <span class="soft">{ago(now - seconds(when))}</span>'
        up = "–"
        if node["up"] and not quiet:
            value, when = node["up"]
            up = duration(value + now - seconds(when))
        label = escape(node["name"] or node_id)
        detail = f' <span class="soft">{node_id}</span>' if node["name"] else ""
        state = '<span class="bad">Quiet</span>' if quiet else '<span class="ok">Running</span>'
        rows.append(f"<tr><td>{label}{detail}<td>{state}<td>{ago(age)}<td>{up}<td>{climate}")
    table = (
        '<div class="wide"><table><tr><th>Node<th>Status<th>Last heard<th>Running for<th>Temperature'
        + "".join(rows) + "</table></div>"
        if rows else "<p>No node has been heard today or yesterday.</p>"
    )
    try:
        lines = (directory / "alerts.log").read_text("utf-8", "replace").splitlines()[-15:]
    except FileNotFoundError:
        lines = []
    alerts = "".join(f"<li>{escape(line)}" for line in reversed(lines)) or "<li>None yet."
    links = "".join(
        f'<li><a href="/logs/{day}">{day}</a>' for day in (LOG_NAME.fullmatch(f.name)[1] for f in files)
    ) or "<li>None yet."
    return (
        '<!DOCTYPE html><html lang="en"><meta charset="utf-8">'
        '<meta name="viewport" content="width=device-width, initial-scale=1">'
        '<meta http-equiv="refresh" content="60"><title>Meshtastic nodes</title>'
        f"<style>{STYLE}</style><h1>Meshtastic nodes</h1>"
        f'<p class="soft">Updated {datetime.fromtimestamp(now):%d %b %Y, %H:%M}. Refreshes every minute.</p>'
        f"{table}<h2>Recent alerts</h2><ul>{alerts}</ul>"
        f'<h2>Daily logs</h2><p class="soft">Positions and text messages are left out.</p><ul>{links}</ul>'
    ).encode()


def hash_password(password, salt):
    return hashlib.pbkdf2_hmac("sha256", password.encode(), salt, ROUNDS)


class Login:
    """Checks the login, and stops checking for a while after many failures."""

    def __init__(self, text):
        self.user, salt, digest = text.strip().split(":")
        self.salt, self.digest = bytes.fromhex(salt), bytes.fromhex(digest)
        self.good = None  # the last accepted header, to avoid hashing every time
        self.failures = []
        self.lock = threading.Lock()

    def check(self, header, now):
        """Returns the status to answer with: 200, 401 or 429."""
        if not header or not header.startswith("Basic "):
            return 401
        with self.lock:
            if self.good and hmac.compare_digest(header.encode(), self.good):
                return 200
            self.failures = [t for t in self.failures if now - t < 60]
            if len(self.failures) >= MAX_FAILURES:
                return 429
            try:
                user, _, password = base64.b64decode(header[6:], validate=True).decode().partition(":")
            except ValueError:
                user = password = ""
            right_password = hmac.compare_digest(hash_password(password, self.salt), self.digest)
            if right_password and hmac.compare_digest(user.encode(), self.user.encode()):
                self.good = header.encode()
                return 200
            self.failures.append(now)
            return 401


def make_server(directory, login, port):
    class Handler(BaseHTTPRequestHandler):
        timeout = 20
        server_version, sys_version = "web", ""

        def do_GET(self):
            status = login.check(self.headers.get("Authorization"), time.monotonic())
            if status == 401:
                return self.answer(401, b"Please sign in.", extra={"WWW-Authenticate": 'Basic realm="Meshtastic logs"'})
            if status == 429:
                return self.answer(429, b"Too many wrong logins. Try again in a minute.", extra={"Retry-After": "60"})
            if self.path == "/":
                return self.answer(200, page(directory, time.time()), "text/html")
            day = re.fullmatch(r"/logs/(\d{4}-\d\d-\d\d)", self.path)
            if day:
                for path in log_files(directory):
                    if LOG_NAME.fullmatch(path.name)[1] == day[1]:
                        name = f'attachment; filename="meshtastic-{day[1]}.log"'
                        return self.answer(200, shareable(path), extra={"Content-Disposition": name})
            self.answer(404, b"Not found.")

        def answer(self, status, body, kind="text/plain", extra=None):
            self.send_response(status)
            headers = {
                "Content-Type": f"{kind}; charset=utf-8",
                "Content-Length": str(len(body)),
                "Cache-Control": "no-store",
                "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'",
                "X-Content-Type-Options": "nosniff",
                "X-Robots-Tag": "noindex",
                "Referrer-Policy": "no-referrer",
                **(extra or {}),
            }
            for name, value in headers.items():
                self.send_header(name, value)
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    return ThreadingHTTPServer(("127.0.0.1", port), Handler)


def set_password(path, user):
    if not re.fullmatch(r"[\w.-]+", user):
        sys.exit("Use only letters, numbers, dots, dashes and underscores in the username.")
    password = getpass.getpass(f"New web password for '{user}' (12 characters or more): ")
    if len(password) < 12:
        sys.exit("That is too short, as this page can be reached from the internet.")
    if getpass.getpass("Type it again: ") != password:
        sys.exit("The passwords did not match.")
    salt = os.urandom(16)
    with open(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as file:
        file.write(f"{user}:{salt.hex()}:{hash_password(password, salt).hex()}\n")


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "set-password":
        set_password(sys.argv[2], sys.argv[3])
    elif len(sys.argv) in (4, 5) and sys.argv[1] == "serve":
        port = int(sys.argv[4]) if len(sys.argv) == 5 else 8080
        make_server(Path(sys.argv[2]), Login(Path(sys.argv[3]).read_text()), port).serve_forever()
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
