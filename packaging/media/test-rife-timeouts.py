#!/usr/bin/env python3
"""CPU-only furami_framegen x2 integration test. Set LD_LIBRARY_PATH for --ffmpeg."""
import argparse
import errno
import fcntl
import mmap
import os
import re
import select
import socket
import struct
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path
from uuid import UUID

DEVICE = UUID("00112233-4455-6677-8899-aabbccddeeff")
WIDTH, HEIGHT = 64, 36
Y = WIDTH * HEIGHT
SLOT = Y * 3 // 2
# Leave time for three 250 ms backoffs at 1.5x read rate and a settled tail.
COUNT, MISS = 72, 16  # 30 Hz pictures, not transport frames
CASES = ("control", "isolated", "spaced", "burst", "overload", "failed", "stalled", "bad-sequence")
SEALS = fcntl.F_SEAL_SHRINK | fcntl.F_SEAL_GROW | fcntl.F_SEAL_SEAL


def original(i, duplicate=False):
    # One histogram bin avoids hard cuts. Give the repeated luma a distinct
    # chroma tag so cloning the first picture cannot pass as a native fallback.
    return (bytes([80 + i % 16]) * Y + bytes([64 + i]) * (Y // 4)
            + bytes([128 + duplicate]) * (Y // 4))


def midpoint(i):
    return bytes([160 + i]) * SLOT


def packet(kind, *fields):
    return struct.pack("<16I", 0x31465246, kind, *fields, *([0] * (14 - len(fields))))


def require(ok, message):
    if not ok:
        raise AssertionError(message)


def wait_for_fallback(control, pts):
    # Wait for the duplicate at 60 Hz or B at 30 Hz. A may already be out
    # before the job starts; only these later outputs prove the slot closed.
    deadline = time.monotonic() + 2
    while not re.search(rf"\bpts:\s*{pts}\s", Path("status").read_text()):
        require(time.monotonic() < deadline, f"no native progress to pts={pts}")
        if select.select([control], [], [], .001)[0]:
            require(not control.recv(1, socket.MSG_PEEK), "overlapping Job")
            return False
    return True


def helper(case, rate, profile, log):
    with socket.socket(fileno=3) as control, mmap.mmap(4, 3 * SLOT) as pixels:
        hello = packet(1, WIDTH, HEIGHT, 1, 2, *struct.unpack("<4I", DEVICE.bytes),
                       2, 2, 128, 128, profile, 0)
        require(control.type == socket.SOCK_SEQPACKET and control.recv(65) == hello, "invalid Hello")
        require(pixels.size() == 3 * SLOT, "wrong shared memory size")
        for fd in (4, 5, 6, 7):
            seals = SEALS if fd == 4 else SEALS | fcntl.F_SEAL_WRITE
            require(fcntl.fcntl(fd, fcntl.F_GET_SEALS) & seals == seals, f"unsealed fd {fd}")
        pixels[2 * SLOT:] = bytes(SLOT)
        control.sendall(packet(2))
        seq = delayed_jobs = 0
        while job := control.recv(65):
            seq += 1
            require(job == packet(3, seq, 0), "invalid Job")
            i = pixels[Y] - 64
            pair = original(i) + original(i + 1)
            require(pixels[:2 * SLOT] == pair, f"bad inputs at pair {i}")
            print(i, file=log, flush=True)
            if case == "failed" and i == MISS:
                return  # clean socket EOF with a job outstanding
            if case == "stalled" and i == MISS:
                require(not control.recv(65), "overlapping Job on stalled helper")
                return
            delayed = ((case in ("isolated", "bad-sequence") and i == MISS)
                       or (case == "burst" and i >= MISS and delayed_jobs < 4)
                       or (case == "overload" and i >= MISS)
                       or (case == "spaced" and i in (MISS, MISS + 7, MISS + 14)))
            if delayed:
                delayed_jobs += 1
                if not wait_for_fallback(control, i * 2000 + (1000 if rate == 60 else 2000)):
                    return
                require(pixels[:2 * SLOT] == pair, "in-flight inputs overwritten")
            pixels[2 * SLOT:] = midpoint(i)
            control.sendall(packet(4, seq + int(delayed and case == "bad-sequence"), 0))
            if delayed:
                print(f"returned={i}", file=log, flush=True)


def asset(stack, name, data, executable=False):
    flags = os.MFD_CLOEXEC | os.MFD_ALLOW_SEALING
    try:
        fd = os.memfd_create(name, flags | (0x10 if executable else 0x08))
    except OSError as exc:  # pre-6.3 Linux lacks MFD_EXEC/MFD_NOEXEC_SEAL
        if exc.errno != errno.EINVAL:
            raise
        fd = os.memfd_create(name, flags)
    with os.fdopen(fd, "wb") as file:
        file.write(data)
        file.flush()
        os.fchmod(fd, 0o500 if executable else 0o400)
        fcntl.fcntl(fd, fcntl.F_ADD_SEALS, SEALS | fcntl.F_SEAL_WRITE)
        ro = os.open(f"/proc/self/fd/{fd}", os.O_RDONLY | os.O_CLOEXEC)
        stack.callback(os.close, ro)
        return ro


def verify(root, case, rate, profile, native, log):
    require("config in time_base: 1/60000," in log, "wrong or missing filter clock")
    # Every distinct original must leave before the next input reaches
    # the filter. Output PTS use 1/60000 s; input ticks use 1/rate.
    incoming, lag = -1, []
    for side, pts in re.findall(r"\[showinfo@(sent|out) [^\n]*?\bn:\s*\d+ pts:\s*(\d+)", log):
        if side == "sent":
            incoming = int(pts)
        elif int(pts) % 2000 == 0:
            lag.append(incoming - int(pts) // (60000 // rate))
    require(lag == [0] * COUNT, f"original lag: {lag}")
    rows = (root / "jobs").read_text().splitlines()
    jobs = [int(row) for row in rows if row.isdecimal()]
    returned = [int(row[9:]) for row in rows if row.startswith("returned=")]
    require(len(jobs) + len(returned) == len(rows), f"helper: {rows}")
    require(jobs == sorted(set(jobs)) and MISS in jobs and jobs[-1] < COUNT - 1,
            f"unexpected jobs {jobs}")
    trace, = [dict(re.findall(r"(\w+)=(\S+)", line)) for line in log.splitlines()
              if "furami_rife_live_trace " in line and "event=final" in line and "ready=1" in line]
    require(trace.get("inference_profile") == str(profile), trace)
    late = int(trace["late"])
    samples = re.findall(r"\bpts:\s*(-?\d+)[^\n]*\nfurami\.framegen=v1:(\w+):(\d+):(\d+)",
                         (root / "status").read_text())
    generated, originals, terminal, previous = [], 0, None, -1
    with (root / "out.y4m").open("rb") as stream:
        require(stream.readline().startswith(b"YUV4MPEG2 "), "not a Y4M stream")
        for timestamp, state, n, g in samples:
            pts = int(timestamp)
            require(pts > previous and pts % 1000 == 0, f"bad PTS {previous} -> {pts}")
            previous = pts
            require(stream.readline().startswith(b"FRAME"), f"missing frame at {pts}")
            frame = stream.read(SLOT)
            if state in ("overload", "failed", "unsupported") and not terminal:
                terminal = (state, pts)
            if terminal:
                require(state == terminal[0], f"terminal status cleared at {pts}")
            source = native.pop(pts, None)
            if frame == source:
                originals += 1
            else:
                i = pts // 2000
                require(not terminal and state == "generating" and pts % 2000 == 1000
                        and i in jobs and frame == midpoint(i), f"stale or invalid slot at {pts}")
                generated.append(i)
            require((int(n), int(g)) == (originals, len(generated)), f"bad counters at {pts}")
        require(not stream.read(1) and not native, f"output mismatch; missing PTS: {list(native)}")
    detail = f"late={late} returned={returned} terminal={terminal} jobs={jobs} generated={generated}"
    require(trace.get("input") == f"{WIDTH}x{HEIGHT}" and trace.get("rate") == f"{rate}/1"
            and trace.get("format") == "yuv420p", trace)
    require(trace.get("overload") == ("1" if case in ("overload", "stalled") else "0"), trace)
    require(int(trace["generated"]) == len(generated), detail)
    require(trace.get("hold_count") == str(originals), trace)
    require(0 <= int(trace["hold_mean_us"]) <= int(trace["hold_max_us"]), trace)
    # A fixture has media PTS, never a kernel capture timestamp.
    require(trace.get("capture_count") == "0" and trace.get("capture_p95_ms") == "-1", trace)
    required = set(range(MISS - 3, MISS))
    # EOF can cancel the last outstanding job. Check the whole settled tail,
    # allowing at most two native-only pairs while draining a stale Result.
    if case == "control":
        require(not terminal and not late, detail)
        required.update(range(MISS, COUNT - 2))
    elif case == "burst":
        require(not terminal and late == 4 and len(returned) == 4, detail)
        require(int(trace.get("backoff_skips", 0)) > 0 and int(trace["recovered"]) == 1, detail)
        require(not set(returned).intersection(generated) and max(generated) > returned[-1], detail)
        required.add(COUNT - 3)
    elif case in ("isolated", "spaced"):
        misses = [MISS] if case == "isolated" else [MISS, MISS + 7, MISS + 14]
        require(not terminal and late == len(misses) and returned == misses, detail)
        require(int(trace["recovered"]) == len(misses), detail)
        for i, stop in zip(misses, misses[1:] + [COUNT - 2], strict=True):
            require(i not in generated and any(i < j < stop for j in generated), detail)
            required.update(range(i + 3, stop))
    else:
        status = "failed" if case in ("failed", "bad-sequence") else "overload"
        require(terminal and terminal[0] == status and terminal[1] < (COUNT - 3) * 2000
                and max(generated) < MISS, detail)
        if case == "overload":
            require(late == 5 and MISS in returned and max(jobs) > MISS, detail)
        else:
            require(max(jobs) == MISS, detail)
    # An intentional pace skip may leave just the original inputs.
    # It never excuses a missing submitted output.
    skipped = required.difference(generated)
    pacing = int(trace["pace_skips"])
    require(len(skipped) <= pacing and skipped.isdisjoint(jobs), detail)
    return f"{originals} native, {len(generated)} generated, late={late}, terminal={terminal}"


def wait_for_original(root, proc, index, pixels):
    deadline = time.monotonic() + 2
    out = root / "out.y4m"
    while not (out.exists() and out.read_bytes().endswith(pixels)):
        if proc.poll() is not None or time.monotonic() >= deadline:
            log = (root / "ffmpeg.log").read_text()
            require(re.search(rf"\[showinfo@sent [^\n]*?\bn:\s*{index} pts:", log),
                    f"input {index} did not reach filter: {log[-750:]}")
            raise AssertionError(f"input {index} held until a subsequent frame or EOF")
        time.sleep(.001)


def run(ffmpeg, case, rate, profile):
    stride = rate // 30
    native = {i * (60000 // rate): original(i // stride, i % stride) for i in range(COUNT * stride)}
    with tempfile.TemporaryDirectory(prefix="rife-test-") as tmp, ExitStack() as stack:
        root = Path(tmp)
        header = f"YUV4MPEG2 W{WIDTH} H{HEIGHT} F{rate}:1 Ip A1:1 C420jpeg\n".encode()
        frames = [b"FRAME\n" + f for f in native.values()]
        script = f"#!{sys.executable} -S\n".encode() + Path(__file__).read_bytes()
        fds = (asset(stack, "helper", script, True), asset(stack, "param", b"p"),
               asset(stack, "model", b"m"))
        option = f"inference_profile={profile}:" if profile else ""
        graph = (f"showinfo@sent=checksum=0,setparams=range=full:colorspace=bt709,furami_framegen=multiplier=2:{option}"
                 f"device={DEVICE}:rate_num={rate}:rate_den=1:helper_fd={fds[0]}:"
                 f"param_fd={fds[1]}:model_fd={fds[2]},showinfo@out=checksum=0,"
                 "metadata=mode=print:key=furami.framegen:file=status:direct=1")
        # Reach the ingress cap inside the deadline without queuing three or
        # more pairs during a single missed job. Zero burst means the default.
        cmd = [ffmpeg, "-hide_banner", "-nostdin", "-nostats", "-readrate", "1.5",
               "-readrate_initial_burst", "0.001", "-readrate_catchup", "1.5",
               "-probesize", "32", "-threads", "1", "-f", "yuv4mpegpipe", "-i", "pipe:0",
               "-vf", graph, "-fps_mode", "passthrough", "-flush_packets", "1",
               "-enc_time_base", "filter", "-f", "yuv4mpegpipe", "out.y4m"]
        env = dict(os.environ, FURAMI_RIFE_LIVE_TRACE="1",
                   FURAMI_RIFE_TEST=f"{case}:{rate}:{profile}", AV_LOG_FORCE_NOCOLOR="1")
        # Use a regular file: showinfo can fill a pipe while the driver waits
        # for evidence of output with the next input and EOF withheld.
        with (root / "ffmpeg.log").open("w+b") as diagnostic, subprocess.Popen(
            cmd, pass_fds=fds, cwd=root, env=env, stdin=subprocess.PIPE, stderr=diagnostic
        ) as proc:
            try:
                sent = 0
                if case in ("control", "isolated"):
                    if proc.stdin is None:
                        raise AssertionError("FFmpeg input pipe unavailable")
                    proc.stdin.write(header)
                    # Withhold the next frame and EOF at startup and after
                    # the test pair. In "isolated" the helper also withholds
                    # its result: the deadline alone must release B.
                    for index in (0, (MISS + 1) * stride):
                        proc.stdin.write(b"".join(frames[sent:index + 1]))
                        proc.stdin.flush()
                        sent = index + 1
                        wait_for_original(root, proc, index, native[index * (60000 // rate)])
                proc.communicate((header if not sent else b"") + b"".join(frames[sent:]), timeout=8)
            finally:
                if proc.poll() is None:
                    proc.kill()
            diagnostic.seek(0)
            log = diagnostic.read().decode()
        require(not proc.returncode, log[-1500:])
        return verify(root, case, rate, profile, native, log)


def check_profile_options(ffmpeg):
    # No assets: accepted options must still let the native frame through.
    frame = b"FRAME\n" + original(0)
    source = f"YUV4MPEG2 W{WIDTH} H{HEIGHT} F30:1 Ip A1:1 C420jpeg\n".encode() + frame
    for multiplier in (2, 4):
        for profile in range(-1, 6):
            graph = (f"furami_framegen=multiplier={multiplier}:rate_num=30:rate_den=1:"
                     f"inference_profile={profile}")
            proc = subprocess.run(
                [ffmpeg, "-loglevel", "error", "-f", "yuv4mpegpipe", "-i", "pipe:0",
                 "-vf", graph, "-fps_mode", "passthrough", "-f", "yuv4mpegpipe", "pipe:1"],
                input=source, capture_output=True, timeout=5,
                env=dict(os.environ, FURAMI_RIFE_LIVE_TRACE="1", AV_LOG_FORCE_NOCOLOR="1"))
            log = proc.stderr.decode()
            if profile in ((0, 1, 2, 3, 4) if multiplier == 2 else (0, 1, 2)):
                require(not proc.returncode and proc.stdout.partition(b"\n")[2] == frame
                        and f" inference_profile={profile} " in log, f"{graph}: {log}")
            else:
                require(proc.returncode and not proc.stdout and "inference_profile" in log,
                        f"expected rejection of {graph}: {log}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ffmpeg", type=Path, required=True)
    parser.add_argument("--case", choices=CASES, action="append")
    args = parser.parse_args()
    failed = False
    if not args.case or "control" in args.case:
        try:
            check_profile_options(args.ffmpeg.resolve())
            print("PASS inference_profile option matrix")
        except (AssertionError, OSError, subprocess.TimeoutExpired) as exc:
            print(f"FAIL inference_profile option matrix: {exc}", file=sys.stderr)
            failed = True
    for case in args.case or CASES:
        for rate in (30, 60):
            # The helper checks the entire HELLO, including omitted (legacy) and reserved words.
            for profile in range(5) if case == "control" else (0,):
                label = f"{case} {rate} Hz profile={profile}"
                try:
                    print(f"PASS {label}: {run(args.ffmpeg.resolve(), case, rate, profile)}")
                except (AssertionError, OSError, ValueError, subprocess.TimeoutExpired) as exc:
                    print(f"FAIL {label}: {exc}", file=sys.stderr)
                    failed = True
    return failed


if __name__ == "__main__":
    if "FURAMI_RIFE_TEST" not in os.environ or sys.argv[0] != "/proc/self/fd/7":
        sys.exit(main())

    try:
        mode, hz, profile = os.environ["FURAMI_RIFE_TEST"].split(":")
        with open("jobs", "x") as events:
            try:
                helper(mode, int(hz), int(profile), events)
            except (BrokenPipeError, ConnectionResetError):
                # The filter can close the channel on EOF or terminal fault.
                sys.exit(0)
            except Exception as error:
                print(repr(error), file=events)
                raise
    except (OSError, ValueError) as error:
        sys.exit(f"fake helper: {error}")
