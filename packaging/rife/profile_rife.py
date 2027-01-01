"""Synthetic, unpaced diagnostics for the ×2 RIFE helper (not capture or display FPS)."""
import io
import json
import math
import os
import select
import socket
import time
from collections import Counter

PREFIX = b"furami_rife_profile "
PROFILES = {1: "Normal", 2: "Performance", 3: "NormalUpscaled", 4: "PerformanceUpscaled"}


def percentiles(values):
    ordered = sorted(value for value in values if value is not None)
    count = len(ordered)
    # Nearest rank: ceil(p * count / 100) - 1, without rounding floats.
    result: dict[str, int | float | None] = {"count": count}
    for p in (50, 95, 99):
        result[f"p{p}"] = ordered[(p * count - 1) // 100] if count else None
    return result


def read_jobs(log, profile, samples):
    rows = []
    warmed = False
    for line in io.BytesIO(log):
        if not line.startswith(PREFIX):
            continue
        try:
            row = json.loads(line[len(PREFIX):])
        except (ValueError, RecursionError) as error:
            raise ValueError(f"malformed diagnostic for profile {profile}") from error
        if (not isinstance(row, dict) or type(row.get("profile")) is not int
                or row["profile"] != profile or type(row.get("warmup", False)) is not bool):
            raise ValueError(f"invalid diagnostic for profile {profile}")
        if row.get("warmup"):
            if warmed or rows:
                raise ValueError("unexpected warm-up diagnostic")
            warmed = True
            continue
        if len(rows) == samples:
            raise ValueError("extra job diagnostic")
        rows.append(row)
    if len(rows) != samples:
        raise ValueError(f"expected {samples} job diagnostics, got {len(rows)}; "
                         "use a profiling build of the helper")

    return rows


def summarize(log, profile, samples):
    rows = read_jobs(log, profile, samples)
    native = rows[0].get("native", False if profile <= 2 else None)
    if type(native) is not bool or (native and profile <= 2):
        raise ValueError("missing or inconsistent reconstruction path")
    gpu_preparation = rows[0].get("gpu_preparation", False)  # Older helpers always convert on CPU.
    if type(gpu_preparation) is not bool or (gpu_preparation and not native):
        raise ValueError("invalid preparation path")
    durations = {key for key in rows[0] if key.endswith("_us")}
    if not {"total_us", "submit_wait_us", "gpu_us"} <= durations:
        raise ValueError("missing required job timing")
    statuses = Counter()
    for row in rows:
        status = row.get("gpu_status", "unreported")
        if not isinstance(status, str) or not status:
            raise ValueError("invalid gpu_status")
        statuses[status] += 1
        if row.get("native") is not rows[0].get("native") or type(row.get("cache_hit")) is not bool:
            raise ValueError("invalid native or cache_hit diagnostic")
        if row.get("gpu_preparation") is not rows[0].get("gpu_preparation"):
            raise ValueError("inconsistent preparation path")
        for key in ("upload_bytes", "download_bytes"):
            if type(row.get(key)) is not int or row[key] < 0:
                raise ValueError(f"invalid {key}")
        if {key for key in row if key.endswith("_us")} != durations:
            raise ValueError("inconsistent timing fields")
        for key in durations:
            value = row[key]
            if ("gpu_status" in row and key.startswith("gpu_")
                    and (value is not None) != (status == "ok")):
                raise ValueError(f"{key} inconsistent with gpu_status={status}")
            if value is None and key not in ("total_us", "submit_wait_us"):
                continue
            if not ((type(value) is int and value >= 0) or
                    (type(value) is float and math.isfinite(value) and value >= 0)):
                raise ValueError(f"invalid {key}")

    return {
        "profile": profile, "name": PROFILES[profile],
        "reconstruction": "classic" if profile <= 2 else "native" if native else "fallback",
        "preparation": "gpu" if gpu_preparation else "cpu",
        "samples": samples,
        "gpu_status": statuses,
        "cache_hits": sum(row["cache_hit"] for row in rows),
        "logical_bytes": {key: sum(row[f"{key}_bytes"] for row in rows)
                          for key in ("upload", "download")},
        "timings": {key: percentiles(row[key] for row in rows) for key in sorted(durations)},
    }


class Measurement:
    """Drain stderr while waiting for either a control reply or helper shutdown."""

    def __init__(self, reader, writer, size, samples):
        self.reader = reader
        self.stderr = writer
        self.size = size
        self.samples = samples
        self.log = bytearray()
        self.deadline = time.monotonic() + 120

    def drain_chunk(self):
        chunk = self.reader.recv(65536)
        if len(self.log) + len(chunk) > 4 * 1024 * 1024:
            raise ValueError("helper stderr exceeds 4 MiB")
        self.log.extend(chunk)
        return bool(chunk)

    def wait(self, fd):
        deadline = min(self.deadline, time.monotonic() + 5)
        while (remaining := deadline - time.monotonic()) > 0:
            ready, _, _ = select.select([fd, self.reader], [], [], remaining)
            if self.reader in ready:
                self.drain_chunk()
            if fd in ready:
                return
        raise TimeoutError("helper timeout during profiling")

    def wait_for_exit(self, pid):
        # Wait for the process itself, not stderr EOF: a driver can close or
        # inherit stderr. The harness still owns kill/reap and status checks.
        fd = os.pidfd_open(pid)
        try:
            self.wait(fd)
        finally:
            os.close(fd)

    def finish(self, profile):
        # The helper has exited. No more bytes can arrive from it.
        self.stderr.close()
        self.reader.setblocking(False)
        try:
            while self.drain_chunk():
                pass
        except BlockingIOError:
            # A descendant may still hold stderr open after the helper exited.
            pass
        return summarize(self.log, profile, self.samples)


def report(check, target, size, samples, yuv422):
    width, height = map(int, size.split("x"))
    profiles = []
    for profile in PROFILES:
        reader, writer = socket.socketpair()
        with reader, writer:
            measurement = Measurement(reader, writer, (width, height), samples)
            try:
                check(*target, 2, profile=profile, yuv422=yuv422, measurement=measurement)
                profiles.append(measurement.finish(profile))
            except (OSError, RuntimeError, ValueError) as error:
                raise RuntimeError(f"profile {profile}: {error}") from error

    helper, model, uuid = target
    return json.dumps({
        "workload": "synthetic_unpaced", "multiplier": 2,
        "input_size": size, "pixel_format": "yuv422p" if yuv422 else "yuv420p",
        "helper": helper, "model": str(model), "gpu_uuid": str(uuid),
        "profiles": profiles,
    }, indent=2)
