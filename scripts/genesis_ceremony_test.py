"""Tests of scripts/genesis_ceremony.sh's launch-day checks against local fake Esplora servers (no build, no
network beyond 127.0.0.1, a few seconds): a launch time before the run is refused, sources that disagree on the
latest Bitcoin block or cannot be read are refused, and agreeing sources give the headline. Every run here is a
--dry-run, so nothing is built or written even if a check failed to refuse.

Since main's launch (MAIN_GENESIS_PROVISIONAL = false in params.rs) the script refuses every ceremony, a dry run
included, so the launch-day checks cannot be reached: they are skipped, and one test checks the refusal. A tree
that sets the flag true again (a new network) runs them as before.

  python3 -I scripts/genesis_ceremony_test.py
"""
import datetime
import http.server
import os
import pathlib
import subprocess
import threading
import time
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "genesis_ceremony.sh"
PARAMS = ROOT / "crates" / "ltr-consensus" / "src" / "params.rs"
PROVISIONAL = "pub const MAIN_GENESIS_PROVISIONAL: bool = true;" in PARAMS.read_text(encoding="utf-8")
FINAL = "main's genesis is final (MAIN_GENESIS_PROVISIONAL = false): the ceremony refuses to run"

HASH_A = "0" * 19 + "6e166c33d4d3987f405a5d4fc3256a5b8c9d0e1f2a3b4c5d6e7f8"[:45]
HASH_B = "0" * 20 + "9f0e1d2c3b4a59687706f5e4d3c2b1a0918273645546372819a0b"[:44]


class FakeEsplora:
    """An Esplora API on 127.0.0.1 whose tip is `height`, `block_hash`, `timestamp`; counts the requests."""

    def __init__(self, height, block_hash, timestamp):
        self.tip = (height, block_hash, timestamp)
        self.requests = 0
        fake = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                fake.requests += 1
                height, h, ts = fake.tip
                if self.path == "/api/blocks/tip/hash":
                    body = h.encode()
                elif self.path == f"/api/block/{h}":
                    body = (f'{{"id":"{h}","height":{height},"timestamp":{ts},"tx_count":1}}').encode()
                else:
                    self.send_response(404)
                    self.end_headers()
                    return
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *args):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}/api"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()


def ceremony(*args):
    env = dict(os.environ, LTR_CEREMONY_ATTEMPTS="2", LTR_CEREMONY_PAUSE_SECS="0")
    return subprocess.run([str(SCRIPT), "--dry-run", *args], cwd=ROOT, env=env, capture_output=True, text=True,
                          timeout=120)


def sources(*fakes):
    out = []
    for f in fakes:
        out += ["--btc-source", f.url]
    return out


@unittest.skipIf(PROVISIONAL, "main's genesis is provisional: the ceremony can still run")
class AfterTheLaunch(unittest.TestCase):
    def setUp(self):
        now = int(time.time())
        self.a = FakeEsplora(979_892, HASH_A, now - 300)
        self.b = FakeEsplora(979_892, HASH_A, now - 300)
        self.addCleanup(self.a.close)
        self.addCleanup(self.b.close)

    def test_a_second_ceremony_is_refused_before_any_source_is_asked(self):
        for launch in ("now", str(int(time.time()) + 3600)):
            r = ceremony("--launch", launch, *sources(self.a, self.b))
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn("no longer provisional", r.stderr)
            self.assertIn("a new genesis is a new network", r.stderr)
            self.assertNotIn("Headline:", r.stdout)
        self.assertEqual(self.a.requests + self.b.requests, 0)


@unittest.skipUnless(PROVISIONAL, FINAL)
class Ceremony(unittest.TestCase):
    def setUp(self):
        now = int(time.time())
        self.a = FakeEsplora(979_892, HASH_A, now - 300)
        self.b = FakeEsplora(979_892, HASH_A, now - 300)
        self.addCleanup(self.a.close)
        self.addCleanup(self.b.close)

    def test_agreeing_sources_give_the_headline_and_the_time_of_the_run(self):
        before = int(time.time())
        r = ceremony("--launch", "now", *sources(self.a, self.b))
        self.assertEqual(r.returncode, 0, r.stderr)
        date = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d")
        line = next(l for l in r.stdout.splitlines() if l.startswith("Headline: "))
        message = line.removeprefix("Headline: ")
        self.assertTrue(message.startswith(f"Lataris genesis {date}: Bitcoin block 979892 6e166c33d4d3987f"), message)
        self.assertEqual(len(message.encode()), 80)
        self.assertTrue(HASH_A.lstrip("0").startswith(message.rsplit(" ", 1)[1]))
        t = int(next(l for l in r.stdout.splitlines() if l.startswith("Time: ")).split()[1])
        self.assertGreaterEqual(t, before)

    def test_a_launch_time_before_the_run_is_refused_before_any_source_is_asked(self):
        for past in ("2026-01-01T00:00:00Z", str(int(time.time()) - 60)):
            r = ceremony("--launch", past, *sources(self.a, self.b))
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn("is before now", r.stderr)
            self.assertIn("never earlier than the run", r.stderr)
        self.assertEqual(self.a.requests + self.b.requests, 0)

    def test_a_later_launch_time_is_kept(self):
        later = int(time.time()) + 3600
        r = ceremony("--launch", str(later), *sources(self.a, self.b))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"Time:     {later} ", r.stdout)

    def test_sources_that_disagree_are_refused(self):
        self.b.tip = (979_892, HASH_B, self.b.tip[2])
        r = ceremony("--launch", "now", *sources(self.a, self.b))
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("the sources disagree on the latest Bitcoin block", r.stderr)
        self.assertIn(HASH_A, r.stderr)
        self.assertIn(HASH_B, r.stderr)
        self.assertNotIn("Headline:", r.stdout)
        # A different height counts as disagreeing too.
        self.b.tip = (979_893, HASH_B, self.b.tip[2])
        r = ceremony("--launch", "now", *sources(self.a, self.b))
        self.assertEqual(r.returncode, 1)
        self.assertIn("disagree", r.stderr)

    def test_an_unreachable_source_is_refused(self):
        url = self.b.url
        self.b.close()
        r = ceremony("--launch", "now", "--btc-source", self.a.url, "--btc-source", url)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("unreachable", r.stderr)

    def test_a_stale_tip_is_refused(self):
        old = int(time.time()) - 4 * 3600
        self.a.tip = self.b.tip = (979_892, HASH_A, old)
        r = ceremony("--launch", "now", *sources(self.a, self.b))
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("a source is behind", r.stderr)

    def test_one_source_twice_or_plain_http_elsewhere_is_refused(self):
        r = ceremony("--launch", "now", *sources(self.a, self.a))
        self.assertEqual(r.returncode, 1)
        self.assertIn("different servers", r.stderr)
        r = ceremony("--launch", "now", "--btc-source", self.a.url, "--btc-source", "http://example.com/api")
        self.assertEqual(r.returncode, 1)
        self.assertIn("https://", r.stderr)
        r = ceremony("--launch", "now", "--btc-source", self.a.url)
        self.assertEqual(r.returncode, 1)
        self.assertIn("two independent sources", r.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=1)
