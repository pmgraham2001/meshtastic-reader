"""Run with: python3 pi/test_watch_log.py"""
import tempfile
import unittest
from pathlib import Path

from watch_log import Logs, Watcher

WIFI, RADIO = "!00000001", "!00000002"


def diag(node, boot, transport="mqtt"):
    return (
        "2026-12-27 15:00:00 RAW          [a/diagnostics] "
        f'{{"diag":"X","node":"{node}","boot_id":"{boot}","uptime":9,"reset_reason":1,"transport":"{transport}"}}'
    )


def packet(node, text, kind="TELEMETRY"):
    return f"2026-12-27 15:00:00 {kind:<12} [LongFast] Shed (east) ({node}) -> all: {text}"


def kinds(alerts):
    return [alert.split(" !")[0].split(" Shed")[0] for alert in alerts]


class WatcherTest(unittest.TestCase):
    def setUp(self):
        self.w = Watcher()
        self.w.line(diag(WIFI, "a"), 0)
        self.w.line(diag(RADIO, "a", "lora"), 0)

    def test_new_and_restarted(self):
        self.assertEqual(kinds(self.w.line(diag("!00000003", "a"), 1)), ["NEW NODE"])
        self.assertEqual(self.w.line(diag(WIFI, "a"), 1), [])
        self.assertEqual(kinds(self.w.line(diag(WIFI, "b"), 2)), ["RESTARTED"])
        self.assertEqual(self.w.line(diag(WIFI, "b"), 3), [])

    def test_silence_is_reported_once_then_back(self):
        self.assertEqual(self.w.check(299), [])
        self.assertEqual(kinds(self.w.check(300)), ["SILENT"])
        self.assertEqual(self.w.check(600), [])
        self.assertEqual(kinds(self.w.line(diag(WIFI, "a"), 700)), ["BACK"])

    def test_any_packet_counts_for_radio_nodes_only(self):
        self.w.line(packet(WIFI, "x"), 200)
        self.w.line(packet(RADIO, "x", "POSITION"), 200)
        self.assertEqual(kinds(self.w.check(2200)), ["SILENT"])
        self.assertTrue(self.w.nodes[WIFI].quiet)
        self.assertIn("Shed (east) (!00000002)", self.w.check(2300)[0])

    def test_temperature(self):
        self.w.line(packet(RADIO, "-2.5°C | 60% RH"), 0)
        for now in range(0, 3900, 200):
            self.w.line(diag(WIFI, "a"), now)
            self.w.line(diag(RADIO, "a", "lora"), now)
            self.assertEqual(self.w.check(now), [])
        self.assertEqual(kinds(self.w.check(3900)), ["NO TEMPERATURE"])
        self.assertEqual(self.w.check(3901), [])
        self.assertEqual(kinds(self.w.line(packet(RADIO, "20.0°C"), 3910)), ["TEMPERATURE BACK"])

    def test_bad_lines_are_ignored(self):
        for line in ("", "x", 'x] {"diag"', 'x] {"diag":1}', "2026-12-27 15:00:00 Connected. Reading a"):
            self.assertEqual(self.w.line(line, 1), [])


class LogsTest(unittest.TestCase):
    def test_partial_lines_and_midnight(self):
        with tempfile.TemporaryDirectory() as directory:
            day = [Path(directory, f"meshtastic-2026-12-{d}.log") for d in (26, 27, 28, 29)]
            empty = Logs(directory)
            self.assertEqual(empty.read(), [])
            day[0].write_text("old\n")
            day[1].write_text("a\nb")
            day[2].write_text("c\n")
            logs = Logs(directory)
            self.assertEqual(logs.read(), ["a", "c"])
            with open(day[2], "a") as file:
                file.write("d")
            self.assertEqual(logs.read(), [])
            with open(day[2], "a") as file:
                file.write("e\n")
            day[3].write_text("f\n")
            Path(directory, "alerts.log").write_text("no\n")
            self.assertEqual(logs.read(), ["de", "f"])
            day[2].unlink()  # compressed later
            self.assertEqual(logs.read(), [])
            self.assertEqual(empty.read()[0], "old")


if __name__ == "__main__":
    unittest.main()
