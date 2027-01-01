#!/usr/bin/env python3
"""Watches the daily logs and reports when a node needs attention.

Reports a node that is new, has restarted, has gone quiet, or has stopped
sending temperature, and says when a quiet node or its temperature is back.
Nodes without the diagnostics firmware are covered too, but are slower to be
reported as quiet, and their restarts are only seen once "up" falls.
Alerts are added to alerts.log in the log directory. If NTFY_URL is set, they
are also sent there as phone notifications.
"""
import json
import os
import re
import sys
import time
import urllib.request
from datetime import datetime
from pathlib import Path

POLL = 15  # seconds between looks at the log
QUIET_WIFI = 5 * 60  # nodes on Wi-Fi send diagnostics every minute
QUIET_RADIO = 35 * 60  # nodes reporting by radio send every 15 minutes
QUIET_STANDARD = 75 * 60  # without diagnostics, a node may send only every 30 minutes
NO_TEMPERATURE = 65 * 60  # temperature is sent every 30 minutes

# "2026-12-27 15:44:43 TELEMETRY    [LongFast] Name (!3fd7d364) -> all: ..."
SENDER = re.compile(r"^\S+ \S+ (\S+) +\[[^\]]*\] (?:(.*?) \()?(![0-9a-f]{8})\)? -> ")
TEMPERATURE = re.compile(r"-?\d+\.\d°C")
UPTIME = re.compile(r"\| up (\d+)h")


class Node:
    def __init__(self, boot, now):
        self.boot = boot  # None for a node that sends no diagnostics
        self.radio = False
        self.hours = None
        self.name = ""
        self.heard, self.heard_at, self.quiet = now, "", False
        self.warm, self.warm_at, self.cold = None, "", False

    def quiet_after(self):
        if self.boot is None:
            return QUIET_STANDARD
        return QUIET_RADIO if self.radio else QUIET_WIFI


class Watcher:
    """Turns log lines into alerts. `now` is any clock that counts seconds."""

    def __init__(self):
        self.nodes = {}

    def label(self, node_id):
        name = self.nodes[node_id].name
        return f"{name} ({node_id})" if name else node_id

    def line(self, line, now):
        start = line.find('] {"diag"')
        return self.diagnostics(line, start + 2, now) if start >= 0 else self.packet(line, now)

    def diagnostics(self, line, start, now):
        try:
            report = json.loads(line[start:])
            node_id, boot = report["node"], report["boot_id"]
        except (ValueError, KeyError):
            return []
        alerts = []
        node = self.nodes.get(node_id)
        if node is None:
            node = self.nodes[node_id] = Node(boot, now)
            alerts.append(f"NEW NODE {node_id}, first heard {line[:19]}")
        elif node.boot not in (None, boot):
            alerts.append(
                f"RESTARTED {self.label(node_id)}, seen {line[:19]}: "
                f"reset reason {report.get('reset_reason')}, up {report.get('uptime')} s"
            )
        node.boot = boot
        node.radio = report.get("transport") == "lora"
        return alerts + self.heard(node_id, line, now)

    def packet(self, line, now):
        match = SENDER.match(line)
        if not match:
            return []
        kind, name, node_id = match.groups()
        new = node_id not in self.nodes
        node = self.nodes.setdefault(node_id, Node(None, now))
        node.name = name or node.name
        # On Wi-Fi only diagnostics count, as they are sent far more often.
        alerts = self.heard(node_id, line, now) if node.radio or node.boot is None else []
        if new:
            alerts.append(f"NEW NODE {self.label(node_id)}, first heard {line[:19]}")
        uptime = UPTIME.search(line) if kind == "TELEMETRY" else None
        if uptime:
            hours = int(uptime[1])
            # A message that arrives late can be an hour behind without a restart.
            fell = node.hours is not None and hours < node.hours and (hours == 0 or hours < node.hours - 1)
            if fell and node.boot is None:
                alerts.append(f"RESTARTED {self.label(node_id)}, seen {line[:19]}: up {hours} h, was {node.hours} h")
            node.hours = hours
        if kind == "TELEMETRY" and TEMPERATURE.search(line):
            if node.cold:
                alerts.append(f"TEMPERATURE BACK {self.label(node_id)} at {line[:19]}")
            node.warm, node.warm_at, node.cold = now, line[:19], False
        return alerts

    def heard(self, node_id, line, now):
        node = self.nodes[node_id]
        alerts = [f"BACK {self.label(node_id)} at {line[:19]}"] if node.quiet else []
        node.heard, node.heard_at, node.quiet = now, line[:19], False
        return alerts

    def check(self, now):
        """Finds what is overdue. Each problem is reported once until it ends."""
        alerts = []
        for node_id, node in self.nodes.items():
            if not node.quiet and now - node.heard >= node.quiet_after():
                node.quiet = True
                alerts.append(f"SILENT {self.label(node_id)}, last heard {node.heard_at}")
            # Only if the node is still sending other things. Otherwise it is
            # silent, which has been or soon will be reported.
            sending = not node.quiet and now - node.heard < QUIET_RADIO
            if node.warm is not None and not node.cold and sending and now - node.warm >= NO_TEMPERATURE:
                node.cold = True
                alerts.append(f"NO TEMPERATURE {self.label(node_id)}, last reading {node.warm_at}")
        return alerts


class Logs:
    """Reads new lines from the newest daily log, moving on at midnight."""

    def __init__(self, directory):
        self.directory = Path(directory)
        # Yesterday's log is included so that a restart just after midnight
        # still knows the nodes.
        self.waiting = self.files()[-2:]
        self.path, self.position, self.rest = None, 0, b""

    def files(self):
        return sorted(self.directory.glob("meshtastic-????-??-??.log"))

    def read(self):
        if self.path:
            self.waiting = [f for f in self.files() if f > self.path]
        elif not self.waiting:
            self.waiting = self.files()
        # Looking for newer files first means the last lines of the old one
        # are already there when it is read.
        lines = self.tail() if self.path else []
        for path in self.waiting:
            self.path, self.position, self.rest = path, 0, b""
            lines += self.tail()
        return lines

    def tail(self):
        try:
            with open(self.path, "rb") as file:
                file.seek(self.position)
                data = self.rest + file.read()
                self.position = file.tell()
        except FileNotFoundError:
            return []
        *lines, self.rest = data.split(b"\n")
        return [line.decode("utf-8", "replace") for line in lines]


def notify(url, message):
    request = urllib.request.Request(url, message.encode(), {"Title": "Meshtastic node"})
    urllib.request.urlopen(request, timeout=10).close()


def main():
    directory = Path(sys.argv[1])
    url = os.environ.get("NTFY_URL", "")
    logs, watcher, unsent = Logs(directory), Watcher(), []
    for line in logs.read():  # what is already there only sets the baseline
        watcher.line(line, time.monotonic())
    print(f"Watching {directory}: {len(watcher.nodes)} node(s) known", flush=True)
    while True:
        time.sleep(POLL)
        now = time.monotonic()
        alerts = [a for line in logs.read() for a in watcher.line(line, now)] + watcher.check(now)
        for alert in alerts:
            print(alert, flush=True)
            with open(directory / "alerts.log", "a", encoding="utf-8") as file:
                file.write(f"{datetime.now():%Y-%m-%d %H:%M:%S} {alert}\n")
        if url:
            # Alerts often coincide with lost internet, so keep them to retry.
            unsent = (unsent + alerts)[-50:]
            try:
                while unsent:
                    notify(url, unsent[0])
                    unsent.pop(0)
            except (OSError, ValueError) as error:
                print(f"Could not send notification, will retry: {error}", flush=True)


if __name__ == "__main__":
    main()
