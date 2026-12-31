"""Run with: python3 pi/test_web.py"""
import base64
import gzip
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from pathlib import Path

import web

SALT = b"0" * 16
AUTH = f"viewer:{SALT.hex()}:{web.hash_password('correct horse', SALT).hex()}\n"
DAY = "2026-12-31"
LOG = f"""\
{DAY} 15:00:00 Connected. Reading a/#
{DAY} 15:00:01 RAW          [a/diagnostics] {{"diag":"X","node":"!00000001","boot_id":"a","uptime":7200}}
{DAY} 15:00:02 RAW          [a/json] {{"latitude_i":123456700}}
{DAY} 15:00:03 POSITION     [LongFast] Shed (!00000001) -> all: 12.34567, 7.65432 | alt 99m
{DAY} 15:00:04 MAPREPORT    [LongFast] Shed (!00000001) -> all: 12.34567, 7.65432
{DAY} 15:00:05 TEXT         [LongFast] Shed (!00000001) -> all: "secret"
{DAY} 15:00:06 TELEMETRY    [LongFast] <b>Shed</b> (!00000001) -> all: -2.5°C | 60% RH
{DAY} 15:00:07 TELEMETRY    [LongFast] !00000002 -> all: powered | up 27h
"""


def header(user, password):
    return "Basic " + base64.b64encode(f"{user}:{password}".encode()).decode()


class WebTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)
        (self.dir / f"meshtastic-{DAY}.log").write_text(LOG, "utf-8")
        with gzip.open(self.dir / "meshtastic-2026-12-20.log.gz", "wt", encoding="utf-8") as file:
            file.write(LOG)
        (self.dir / "alerts.log").write_text("NEW NODE <script>\n")
        self.server = web.make_server(self.dir, web.Login(AUTH), 0)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def get(self, path, login=header("viewer", "correct horse")):
        request = urllib.request.Request(f"http://127.0.0.1:{self.server.server_port}{path}")
        if login:
            request.add_header("Authorization", login)
        try:
            with urllib.request.urlopen(request, timeout=10) as reply:
                return reply.status, reply.read().decode()
        except urllib.error.HTTPError as error:
            with error:
                return error.code, error.read().decode()

    def test_everything_needs_the_login(self):
        for path in ("/", f"/logs/{DAY}", "/nothing"):
            for login in (None, "Basic ???", "Bearer x", header("viewer", "wrong"), header("other", "correct horse")):
                self.assertEqual(self.get(path, login)[0], 401)
        self.assertEqual(self.get("/")[0], 200)

    def test_many_failures_pause_guessing_but_not_known_logins(self):
        login = web.Login(AUTH)
        good, bad = header("viewer", "correct horse"), header("viewer", "wrong")
        self.assertEqual(login.check(good, 0), 200)
        for _ in range(web.MAX_FAILURES):
            self.assertEqual(login.check(bad, 1), 401)
        self.assertEqual(login.check(bad, 2), 429)
        self.assertEqual(login.check(good, 2), 200)
        self.assertEqual(login.check(bad, 62), 401)

    def test_downloads_leave_out_positions_and_texts(self):
        for day in (DAY, "2026-12-20"):  # plain and compressed
            status, text = self.get(f"/logs/{day}")
            self.assertEqual(status, 200)
            self.assertEqual(len(text.splitlines()), 3)
            for private in ("12.34", "1234567", "secret", "7.65"):
                self.assertNotIn(private, text)

    def test_only_logs_can_be_opened(self):
        for path in ("/alerts.log", "/logs/2026-01-01", "/logs/../alerts.log", "/logs/%2e%2e/alerts.log", "//etc/passwd"):
            self.assertEqual(self.get(path)[0], 404, path)

    def test_page(self):
        now = web.seconds(f"{DAY} 15:10:06")
        html = web.page(self.dir, now).decode()
        self.assertIn("-2.5°C · 60% RH", html)
        self.assertIn("&lt;b&gt;Shed&lt;/b&gt;", html)  # names come from strangers
        self.assertNotIn("<script>", html)
        self.assertNotIn("12.34", html)
        self.assertEqual((html.count(">Running<"), html.count(">Quiet<")), (2, 0))
        self.assertIn("<td>2 h<", html)
        self.assertIn("<td>27 h<", html)
        self.assertEqual(web.page(self.dir, now + 7200).decode().count(">Quiet<"), 2)

    def test_empty_folder(self):
        for file in self.dir.iterdir():
            file.unlink()
        self.assertIn("No node", web.page(self.dir, 0).decode())


if __name__ == "__main__":
    unittest.main()
