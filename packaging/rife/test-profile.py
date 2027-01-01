#!/usr/bin/env python3
"""Test reports on CPU by default; --check-cache probes a diagnostic helper."""
import argparse
import json
import os
import runpy
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from uuid import UUID

from profile_rife import Measurement, read_jobs, summarize


def record(**fields):
    return {"profile": 1, "warmup": False, "native": False, "cache_hit": False,
            "upload_bytes": 10, "download_bytes": 8, "total_us": 25,
            "submit_wait_us": 12, "gpu_us": None, **fields}


def line(row):
    return b"furami_rife_profile " + json.dumps(row).encode() + b"\n"


class ReportTest(unittest.TestCase):
    def test_nearest_rank_on_measured_jobs_only(self):
        log = b"driver noise \xff\n" + line(record(warmup=True, total_us=5000))
        for i in range(20, 0, -1):
            log += line(record(total_us=i, cache_hit=i != 20, upload_bytes=i,
                               convert_us=i / 2 if i <= 3 else None))
        result = summarize(log, 1, 20)
        self.assertEqual(result["cache_hits"], 19)
        self.assertEqual(result["logical_bytes"], {"upload": 210, "download": 160})
        self.assertEqual(result["reconstruction"], "classic")
        timings = result["timings"]
        self.assertEqual(timings["total_us"], {"count": 20, "p50": 10, "p95": 19, "p99": 20})
        self.assertEqual(timings["convert_us"], {"count": 3, "p50": 1, "p95": 1.5, "p99": 1.5})
        self.assertEqual(timings["submit_wait_us"]["p50"], 12)
        self.assertEqual(timings["gpu_us"], {"count": 0, "p50": None, "p95": None, "p99": None})

    def test_gpu_availability_is_reported_per_job_without_counting_warmup(self):
        log = (line(record(warmup=True, gpu_status="unsupported")) +
               line(record(gpu_status="ok", gpu_us=8.5)) +
               line(record(gpu_status="unsupported")) * 2)
        result = summarize(log, 1, 3)
        self.assertEqual(result["gpu_status"], {"ok": 1, "unsupported": 2})
        self.assertEqual(result["timings"]["gpu_us"]["count"], 1)
        self.assertEqual(result["timings"]["gpu_us"]["p50"], 8.5)
        for status in ("ok", "", False):
            with self.subTest(status=status), self.assertRaises(ValueError):
                summarize(line(record(gpu_status=status)), 1, 1)

    def test_gpu_status_matches_total_and_every_gpu_stage(self):
        for status, total, stage in (("unsupported", 888, None), ("unsupported", None, 2),
                                     ("ok", 4, None), ("ok", None, 2)):
            row = record(gpu_status=status, gpu_us=total, gpu_prepare_us=stage)
            with self.subTest(row=row), self.assertRaises(ValueError):
                summarize(line(row), 1, 1)
        legacy = summarize(line(record(gpu_us=4, gpu_prepare_us=None)), 1, 1)
        self.assertEqual(legacy["timings"]["gpu_us"]["p50"], 4)
        self.assertEqual(legacy["gpu_status"], {"unreported": 1})

    def test_finish_drains_without_eof_but_still_requires_all_jobs(self):
        for samples in (1, 2):
            reader, writer = socket.socketpair()
            with self.subTest(samples=samples), reader, writer, writer.dup():
                measurement = Measurement(reader, writer, (1280, 720), samples)
                writer.sendall(line(record(total_us=17)))
                if samples == 1:
                    result = measurement.finish(1)
                    self.assertEqual(result["timings"]["total_us"]["p50"], 17)
                else:
                    with self.assertRaisesRegex(ValueError, "expected 2 job diagnostics, got 1"):
                        measurement.finish(1)

    def test_effective_reconstruction_without_warmup_record(self):
        for profile, native, expected in ((2, False, "classic"), (3, True, "native"),
                                           (4, False, "fallback")):
            result = summarize(line(record(profile=profile, native=native)), profile, 1)
            self.assertEqual(result["reconstruction"], expected)
            self.assertEqual(result["timings"]["total_us"]["p99"], 25)

    def test_preparation_diagnostics_are_independent_of_reconstruction(self):
        for gpu in (False, True):
            sample = record(profile=3, native=True, gpu_preparation=gpu)
            result = summarize(line(sample), 3, 1)
            self.assertEqual(result["preparation"], "gpu" if gpu else "cpu")
            self.assertEqual(result["reconstruction"], "native")
        for bad in (record(gpu_preparation=True), record(gpu_preparation=0)):
            with self.assertRaises(ValueError):
                summarize(line(bad), 1, 1)

    def test_missing_extra_or_corrupt_diagnostics_fail_closed(self):
        good = line(record())
        for data in (b"", b"driver noise\n", good * 2, line(record(warmup=True)),
                     good + b"furami_rife_profile {", line([]), line(record(profile=2)),
                     line(record(profile=True)), line(record(warmup=0)), line(record(cache_hit=1)),
                     line(record(upload_bytes=-1)), line(record(download_bytes=1.5)),
                     line(record(total_us=None)), line(record(submit_wait_us=-1)),
                     line(record(gpu_us=float("nan"))), line(record(native=True)),
                     line(record(other_us=True))):
            with self.subTest(data=data), self.assertRaises(ValueError):
                summarize(data, 1, 1)
        for key in ("profile", "cache_hit", "upload_bytes", "download_bytes",
                    "total_us", "submit_wait_us", "gpu_us", "other_us"):
            missing = record(other_us=10)
            del missing[key]
            with self.subTest(key=key), self.assertRaises(ValueError):
                summarize(line(record(other_us=10)) + line(missing), 1, 2)


# An executable, not a mock of check(): exercise HELLO, memfds, each shared
# slot, the sequence numbers, stderr backpressure and the real exit status.
FAKE_HELPER = r"""
import json, mmap, os, socket, struct, time
mode = os.environ["TEST_MODE"]
assert os.environ["FURAMI_RIFE_PROFILE"] == "1"
assert os.pread(5, 5, 0) == b"param" and os.pread(6, 5, 0) == b"model"
sock = socket.socket(fileno=3)
packet = struct.Struct("<16I")
hello = packet.unpack(sock.recv(64))
magic, kind, width, height, fmt, multiplier = hello[:6]
assert (kind, width, height, multiplier) == (1, 1280, 720, 2)
assert fmt == (1 if mode == "420" else 2)
profile = hello[14]
frames = mmap.mmap(4, 0)
slot = width * height * (3 if fmt == 1 else 4) // 2
assert len(frames) == slot * 3

def reply(kind, seq=0):
    frames[2 * slot] = 0
    sock.sendall(packet.pack(magic, kind, seq, *([0] * 13)))

def emit(seq):
    row = dict(profile=profile, warmup=seq == 0, native=profile == 3,
               upload_bytes=10, download_bytes=8, cache_hit=seq > 1,
               total_us=seq + 1, submit_wait_us=1, gpu_us=None)
    if mode != "silent":
        os.write(2, b"furami_rife_profile " + json.dumps(row).encode() + b"\n")

if mode == "ok":
    os.write(2, b"x" * 512000 + b"\n")
    emit(0)
reply(2)
previous = None
seq = 0
while message := sock.recv(64):
    seq += 1
    assert packet.unpack(message)[1:4] == (3, seq, 0)
    left, right = frames[:slot], frames[slot:2*slot]
    assert left != right and (previous is None or left == previous)
    previous = right
    emit(seq)
    reply(5 if mode == "error" else 4, seq)
assert seq == 3
if mode == "hang":
    time.sleep(20)
if mode == "ok":
    os.write(2, b"x" * 512000 + b"\n")
raise SystemExit(4 if mode == "exit" else 0)
"""


class HarnessTest(unittest.TestCase):
    def test_motion_distinguishes_cold_repeat_from_expected_cache_hit(self):
        warmup = runpy.run_path(str(Path(__file__).with_name("test-warmup.py")))
        tile = warmup["MOTION_TILE"]
        uv = bytes([128]) * 64
        a, b = tile + uv, tile[-9:] + tile[:-9] + uv
        motion = tile[-4:] + tile[:-4] + uv

        def check_fault(fault, message):
            visits = []
            previous = None

            def job(left, right):
                nonlocal previous
                hit = previous == left
                previous = right
                if (left, right) != (a, b):
                    return left
                visits.append(hit)
                return motion[:-1] + b"\x81" if visits == fault else motion

            with self.assertRaisesRegex(RuntimeError, message):
                warmup["cache_sequence"](job, len(tile), len(uv) // 2, 2)

        check_fault([False, False], "cold motion outputs differ")
        check_fault([False, False, True], "motion differs on expected cache hit")

    def invoke(self, mode, samples=3):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            helper = directory / "helper"
            helper.write_text(f"#!{sys.executable} -B\n" + FAKE_HELPER)
            helper.chmod(0o700)
            (directory / "flownet.param").write_bytes(b"param")
            (directory / "flownet.bin").write_bytes(b"model")
            return subprocess.run(
                [sys.executable, "-B", Path(__file__).with_name("test-warmup.py"),
                 helper, directory, "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee", "--profile",
                 "--samples", str(samples), "--size", "1280x720",
                 "--yuv420" if mode == "420" else "--yuv422"],
                env={**os.environ, "TEST_MODE": mode}, capture_output=True, timeout=10,
                check=False,
            )

    def test_real_transport_and_unpaced_report(self):
        result = self.invoke("ok")
        self.assertEqual(result.returncode, 0, result.stderr)
        try:
            report = json.loads(result.stdout)
        except ValueError as error:
            self.fail(str(error))
        self.assertEqual(report["input_size"], "1280x720")
        self.assertEqual(report["pixel_format"], "yuv422p")
        self.assertEqual(report["workload"], "synthetic_unpaced")
        self.assertEqual(report["multiplier"], 2)
        self.assertEqual([p["profile"] for p in report["profiles"]], [1, 2, 3, 4])
        self.assertEqual([p["reconstruction"] for p in report["profiles"]],
                         ["classic", "classic", "native", "fallback"])
        for profile in report["profiles"]:
            self.assertEqual(profile["samples"], 3)
            self.assertEqual(profile["cache_hits"], 2)
            self.assertEqual(profile["timings"]["total_us"]["p50"], 3)

    def test_420_with_no_warmup_diagnostic(self):
        result = self.invoke("420")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(b'"pixel_format": "yuv420p"', result.stdout)

    def test_no_partial_report_even_if_all_samples_arrived(self):
        for mode, message in (("silent", b"diagnostics"), ("exit", b"shut down"),
                              ("error", b"missing result"), ("hang", b"timeout")):
            with self.subTest(mode=mode):
                result = self.invoke(mode)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(message, result.stderr)
                self.assertEqual(result.stdout, b"")

    def test_sample_count_is_bounded(self):
        for samples in (0, -1, 1000000000):
            with self.subTest(samples=samples):
                result = self.invoke("ok", samples)
                self.assertEqual(result.returncode, 2)
                self.assertIn(b"--samples", result.stderr)


def cache_probe(job, pixels, chroma, _samples):
    # First A is identical to the helper's limited-range warm-up slot.
    uv = bytes([128]) * (2 * chroma)
    b = bytes([96]) * pixels + uv
    job(bytes([16]) * pixels + uv, b)
    job(b, b)
    for end in (pixels, pixels + chroma, pixels + 2 * chroma):
        changed = bytearray(b)
        changed[end - 1] ^= 1
        job(changed, b)


def check_transfers(row, label, size, multiplier, yuv422, gpu_preparation):
    profile = row["profile"]
    if row["native"] != (profile >= 3) or row["gpu_preparation"] != gpu_preparation:
        raise RuntimeError(f"{label}: unexpected reconstruction or preparation path")
    if gpu_preparation != (row["input_conversion_us"] == 0):
        raise RuntimeError(f"{label}: inconsistent CPU conversion time")
    if profile >= 3:
        wire = size[0] * size[1] * (4 if yuv422 else 3) // 2
        if row["download_bytes"] != wire:
            raise RuntimeError(f"{label}: inconsistent native download count")
        # These fixtures all exceed the inference cap. Match even rounding
        # before testing the height limit (854x480 fits a 16:9 input).
        cap = (1152, 648) if profile == 3 else (854, 480)
        width, height = cap[0], size[1] * cap[0] // size[0] & ~1
        if height > cap[1]:
            width, height = size[0] * cap[1] // size[1] & ~1, cap[1]
        upload = wire + (0 if gpu_preparation else width * height * 3)
    else:
        # Classic uploads and downloads use the same RGB representation.
        upload, remainder = divmod(row["download_bytes"], multiplier - 1)
        if remainder or not upload:
            raise RuntimeError(f"{label}: inconsistent classic download count")
    if row["upload_bytes"] != (1 if row["cache_hit"] else 2) * upload:
        raise RuntimeError(f"{label}: inconsistent upload count")


def check_cache(helper, model, uuid, profile, gpu_preparation):
    check = runpy.run_path(str(Path(__file__).with_name("test-warmup.py")))["check"]
    cases = (
        ((2560, 1440), 2, True),
        ((2688, 1280), 2, True),  # A pixel budget, not a width limit.
        ((2560, 1442), 2, False),
        ((1280, 720), 4, False),
    )
    for size, multiplier, eligible in cases:
        if profile >= 3 and multiplier != 2:
            continue
        for yuv422 in (False, True):
            expected = [False, eligible, False, False, False]
            reader, writer = socket.socketpair()
            with reader, writer:
                measurement = Measurement(reader, writer, size, len(expected))
                check(str(helper.resolve()), model, uuid, multiplier, profile=profile, yuv422=yuv422,
                      measurement=measurement, workload=cache_probe)
                measurement.finish(profile)
                rows = read_jobs(measurement.log, profile, len(expected))
            label = f"profile={profile} {size} ×{multiplier} yuv422={yuv422}"
            hits = [row["cache_hit"] for row in rows]
            if hits != expected:
                raise RuntimeError(f"{label}: expected cache hits {expected}, got {hits}")
            for row in rows:
                check_transfers(row, label, size, multiplier, yuv422, gpu_preparation)
            print(f"{label}: cache and upload counts passed")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--check-cache"]:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--check-cache", action="store_true")
        parser.add_argument("helper", type=Path)
        parser.add_argument("model", type=Path)
        parser.add_argument("uuid", type=UUID)
        parser.add_argument("--cpu-preparation", action="store_true",
                            help="expect the native reconstruction + CPU preparation test helper")
        args = parser.parse_args()
        for profile in (2, 3, 4):
            check_cache(args.helper, args.model, args.uuid, profile, profile >= 3 and not args.cpu_preparation)
    else:
        unittest.main()
