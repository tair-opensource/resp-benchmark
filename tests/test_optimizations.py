"""Tests for fixes #1-#6: non-TTY/JSON/quiet/timestamps/interval, taskset CPU affinity,
final short-run QPS, extended histogram/Result stats, pipelined rate limiting, and disable-client-setinfo."""
import json
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest

import redis

from resp_benchmark import Benchmark
from resp_benchmark.cores import default_cores, parse_cores_string


ANSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
UTC_TS_RE = re.compile(r"^\[\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z\] ")


class CoresValidationTests(unittest.TestCase):
    def test_parse_cores_handles_empty_ranges_and_errors(self):
        self.assertEqual(parse_cores_string("0,2-3"), [0, 2, 3])
        self.assertEqual(parse_cores_string(""), default_cores())
        for bad in ["3-1", "-1", "abc", ","]:
            with self.subTest(bad=bad):
                with self.assertRaises(ValueError):
                    parse_cores_string(bad)


@unittest.skipUnless(shutil.which("redis-server"), "redis-server is required")
class OptimizationIntegrationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix="resp-benchmark-opt-")
        cls.addClassCleanup(cls.temp.cleanup)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            cls.port = sock.getsockname()[1]
        log = Path(cls.temp.name) / "redis.log"
        cls.server = subprocess.Popen(
            [
                shutil.which("redis-server"),
                "--bind", "127.0.0.1",
                "--port", str(cls.port),
                "--save", "",
                "--appendonly", "no",
                "--dir", cls.temp.name,
                "--logfile", str(log),
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.STDOUT,
        )
        cls.addClassCleanup(cls.stop_server)
        cls.admin = redis.Redis(host="127.0.0.1", port=cls.port)
        cls.addClassCleanup(cls.admin.close)
        for _ in range(100):
            try:
                if cls.admin.ping():
                    break
            except redis.ConnectionError:
                pass
            if cls.server.poll() is not None:
                raise RuntimeError(log.read_text())
            time.sleep(0.05)
        else:
            raise RuntimeError("Temporary Redis server did not become ready")

    @classmethod
    def stop_server(cls):
        cls.server.terminate()
        try:
            cls.server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            cls.server.kill()
            cls.server.wait(timeout=5)

    def test_non_tty_output_has_no_ansi_and_accurate_short_run_qps(self):
        res = subprocess.run(
            [
                sys.executable, "-m", "resp_benchmark.cli",
                "-p", str(self.port), "--cores", str(default_cores()[0]),
                "-c", "1", "-P", "1", "-n", "50", "PING",
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIsNone(ANSI_RE.search(res.stdout), f"Unexpected ANSI codes in piped stdout: {res.stdout!r}")
        self.assertIn("cnt: 50", res.stdout)
        self.assertIn("max:", res.stdout)
        m = re.search(r"qps:\s*([0-9.]+),\s*conn:\s*1,\s*cnt:\s*50", res.stdout)
        self.assertIsNotNone(m, res.stdout)
        self.assertGreater(float(m.group(1)), 0.0)

    def test_json_and_quiet_cli_modes(self):
        res = subprocess.run(
            [
                sys.executable, "-m", "resp_benchmark.cli",
                "-p", str(self.port), "--cores", str(default_cores()[0]),
                "-c", "2", "-P", "1", "-n", "100", "--json", "PING",
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        data = json.loads(res.stdout)
        self.assertEqual(data["count"], 100)
        self.assertEqual(data["connections"], 2)
        self.assertGreater(data["qps"], 0.0)
        self.assertGreater(data["elapsed_seconds"], 0.0)
        for key in ("avg_latency_ms", "p50_latency_ms", "p95_latency_ms", "p99_latency_ms", "p999_latency_ms", "max_latency_ms", "throttled"):
            self.assertIn(key, data)
        self.assertGreaterEqual(data["max_latency_ms"], data["p99_latency_ms"])

        qres = subprocess.run(
            [
                sys.executable, "-m", "resp_benchmark.cli",
                "-p", str(self.port), "--cores", str(default_cores()[0]),
                "-c", "1", "-n", "20", "-q", "PING",
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(qres.returncode, 0, qres.stderr)
        self.assertEqual(qres.stdout, "")

    def test_timestamps_and_interval_output(self):
        res = subprocess.run(
            [
                sys.executable, "-m", "resp_benchmark.cli",
                "-p", str(self.port), "--cores", str(default_cores()[0]),
                "-c", "1", "-s", "1", "--timestamps", "--interval", "0.2", "PING",
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIsNone(ANSI_RE.search(res.stdout))
        ts_lines = [ln for ln in res.stdout.splitlines() if UTC_TS_RE.match(ln)]
        self.assertGreaterEqual(len(ts_lines), 2, res.stdout)

    def test_rate_limit_accounts_for_pipeline_depth(self):
        bm = Benchmark(port=self.port, cores=str(default_cores()[0]))
        t0 = time.monotonic()
        res = bm.bench(command="PING", connections=2, pipeline=10, target=400, count=400, quiet=True)
        elapsed = time.monotonic() - t0
        self.assertEqual(res.count, 400)
        self.assertGreater(elapsed, 0.65, f"Rate limiter overshot with pipeline=10: elapsed={elapsed:.3f}s, qps={res.qps:.1f}")
        self.assertLess(res.qps, 650.0)

    def test_disable_client_setinfo_avoids_handshake_errors(self):
        self.admin.execute_command("CONFIG", "RESETSTAT")
        bm = Benchmark(port=self.port, cores=str(default_cores()[0]))
        bm.bench(command="PING", connections=4, count=20, quiet=True)
        cmdstats = self.admin.info("commandstats")
        self.assertNotIn("cmdstat_client", cmdstats, f"Unexpected CLIENT handshake commands: {cmdstats}")

    @unittest.skipUnless(shutil.which("taskset") and len(default_cores()) >= 2, "taskset with >=2 cores required")
    def test_taskset_physical_cores_and_default_cores_do_not_panic(self):
        avail = default_cores()
        target_core = avail[-1]
        other_core = avail[0]
        res1 = subprocess.run(
            [
                "taskset", "-c", str(target_core),
                sys.executable, "-m", "resp_benchmark.cli",
                "-p", str(self.port), "--cores", str(target_core),
                "-c", "1", "-n", "10", "--json", "PING",
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(res1.returncode, 0, res1.stderr)
        self.assertEqual(json.loads(res1.stdout)["count"], 10)

        res2 = subprocess.run(
            [
                "taskset", "-c", str(target_core),
                sys.executable, "-m", "resp_benchmark.cli",
                "-p", str(self.port),
                "-c", "1", "-n", "10", "--json", "PING",
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(res2.returncode, 0, res2.stderr)
        self.assertEqual(json.loads(res2.stdout)["count"], 10)

        res3 = subprocess.run(
            [
                "taskset", "-c", str(target_core),
                sys.executable, "-m", "resp_benchmark.cli",
                "-p", str(self.port), "--cores", str(other_core),
                "-c", "1", "-n", "10", "PING",
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertNotEqual(res3.returncode, 0)
        self.assertIn("affinity mask", res3.stderr)
        self.assertNotIn("index out of bounds", res3.stderr)


if __name__ == "__main__":
    unittest.main()
