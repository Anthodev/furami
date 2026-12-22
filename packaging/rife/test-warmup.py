#!/usr/bin/env python3
"""Check GPU warm-up before Ready, 2x frame reuse and Normal parity with legacy."""
import argparse
import fcntl
import mmap
import os
import signal
import socket
import struct
from contextlib import ExitStack, suppress
from pathlib import Path
from uuid import UUID

PACKET = struct.Struct("<16I")
MAGIC = 0x31465246
MOTION_TILE = bytes([64, 88]) * 32 + bytes([160, 184]) * 32


def packet(kind, *fields):
    words = (MAGIC, kind, *fields)
    return PACKET.pack(*words, *(0,) * (16 - len(words)))


def memfd(stack, name, size=0, contents=None):
    fd = os.memfd_create(name, os.MFD_CLOEXEC | os.MFD_ALLOW_SEALING)
    stack.callback(os.close, fd)
    if contents is None:
        os.ftruncate(fd, size)
    else:
        with os.fdopen(os.dup(fd), "wb") as file:
            file.write(contents)
        fcntl.fcntl(fd, fcntl.F_ADD_SEALS,
                    fcntl.F_SEAL_WRITE | fcntl.F_SEAL_GROW |
                    fcntl.F_SEAL_SHRINK | fcntl.F_SEAL_SEAL)
    return fd


def cache_sequence(job, pixels, chroma, profile):
    # Shift textured bands by nine pixels. A tile divides each 2560-pixel row.
    tile = MOTION_TILE
    shifted = tile[-9:] + tile[:-9]

    def frame(pattern, u=128, v=128):
        return (pattern * (pixels // len(pattern)) +
                bytes([u]) * chroma + bytes([v]) * chroma)

    a, b = frame(tile), frame(shifted)
    av, bu = frame(tile, v=96), frame(shifted, u=160)
    label = f"2x profile {profile}"

    # Cold references for this profile: each left frame differs in luma
    # from the previous right frame, so the input cache cannot hit.
    motion = job(a, b)
    if job(a, b) != motion:  # Previous right is B, not A.
        raise RuntimeError(f"{label}: cold motion outputs differ")
    v = job(av, av)
    u = job(bu, bu)
    if job(a, av) == v or job(b, bu) == u:
        raise RuntimeError(f"{label}: stale chroma would be indistinguishable")

    # Check gross contrast inside the bands, not the driver's subpixel prediction.
    y = motion[:pixels]
    blend = bytes((x + z) // 2 for x, z in zip(tile, shifted, strict=True))
    if y in (a[:pixels], b[:pixels], blend * (pixels // len(tile))):
        raise RuntimeError(f"{label}: copied or averaged moving inputs")
    dark, light = y[32::128], y[96::128]
    if sum(light) - sum(dark) < 32 * len(dark):
        raise RuntimeError(f"{label}: lost moving bands")

    job(bu, a)
    if job(a, b) != motion:
        stage = "expected cache hit" if profile else "legacy replay"
        raise RuntimeError(f"{label}: motion differs on {stage}")
    # Overwrite both shared slots: only a private snapshot can detect each jump.
    if job(bu, bu) != u:
        raise RuntimeError(f"{label}: stale input after U-only jump")
    job(bu, a)
    if job(av, av) != v:
        raise RuntimeError(f"{label}: stale input after V-only jump")


def check_native(job, pixels, chroma, profile):
    # The RGB round trip clips this out-of-gamut colour. Warping identical
    # constant YUV planes must preserve every sample.
    saturated = bytes([64]) * pixels + bytes([240]) * chroma + bytes([16]) * chroma
    preserved = job(saturated, saturated) == saturated
    expect_native = profile in (3, 4)
    if preserved != expect_native:
        sampling = "4:2:2" if chroma == pixels // 2 else "4:2:0"
        expected = "native YUV preservation" if expect_native else "classic RGB clipping"
        raise RuntimeError(f"2x profile {profile} {sampling}: expected {expected}")


def measure_motion(job, pixels, chroma, samples):
    # All profiling widths are multiples of the tile. The preceding right
    # frame becomes the next left frame, as on a continuous ×2 stream.
    tile = MOTION_TILE
    uv = bytes([128]) * (2 * chroma)
    left = tile * (pixels // len(tile)) + uv
    for _ in range(samples):
        tile = tile[-9:] + tile[:-9]
        right = tile * (pixels // len(tile)) + uv
        job(left, right)
        left = right


def check(helper, model, uuid, multiplier, *, profile=0, reserved=0, expect_bad_request=False,
          yuv422=False, require_native=False, measurement=None, workload=measure_motion):
    width, height = measurement.size if measurement else (2560, 1440)
    pixels = width * height
    pixel_format, chroma = (2, pixels // 2) if yuv422 else (1, pixels // 4)
    slot = pixels + 2 * chroma
    extent = (1 + multiplier) * slot
    with ExitStack() as stack:
        parent, child = socket.socketpair(type=socket.SOCK_SEQPACKET)
        stack.enter_context(parent)
        stack.enter_context(child)
        parent.settimeout(1.5)
        frames = memfd(stack, "frames", size=extent)
        mapping = stack.enter_context(mmap.mmap(frames, extent))
        param = memfd(stack, "param", contents=(model / "flownet.param").read_bytes())
        weights = memfd(stack, "model", contents=(model / "flownet.bin").read_bytes())
        outputs = slice(2 * slot, extent)
        untouched = b"\xff" * slot
        mapping[outputs] = untouched * (multiplier - 1)
        actions = []
        for target, fd in enumerate((child.fileno(), frames, param, weights), 3):
            source = fcntl.fcntl(fd, fcntl.F_DUPFD_CLOEXEC, 8)
            stack.callback(os.close, source)
            actions.append((os.POSIX_SPAWN_DUP2, source, target))
        env = os.environ.copy()
        env.pop("FURAMI_RIFE_PERFORMANCE", None)  # Match legacy's inference size to Normal.
        if measurement:
            env["FURAMI_RIFE_PROFILE"] = "1"
            # Capture before DUP2 overwrites any original descriptor in 3..6.
            actions.insert(0, (os.POSIX_SPAWN_DUP2, measurement.stderr.fileno(), 2))

        def receive():
            if measurement:
                measurement.wait(parent)
            return parent.recv(PACKET.size)

        pid = os.posix_spawn(helper, [helper], env, file_actions=actions)
        child.close()
        try:
            parent.sendall(packet(1, width, height, pixel_format, multiplier,
                                  *struct.unpack("<4I", uuid.bytes), 2, 1, 0, 0, profile, reserved))
            reply = receive()
            if expect_bad_request:
                if reply != packet(5, 1):
                    raise RuntimeError(
                        f"{multiplier}x: expected BadRequest for HELLO words 14/15: {profile}/{reserved}"
                    )
                return []
            if reply != packet(2):
                raise RuntimeError(f"{multiplier}x profile {profile}: helper did not send Ready")

            def check_outputs(stage):
                for offset in range(2 * slot, extent, slot):
                    if mapping[offset:offset + slot] == untouched:
                        raise RuntimeError(f"{multiplier}x: output slot untouched at {stage}")

            results = []
            seq = 0

            def job(left, right):
                nonlocal seq
                seq += 1
                mapping[:slot] = left
                mapping[slot:2 * slot] = right
                mapping[outputs] = untouched * (multiplier - 1)
                parent.sendall(packet(3, seq, 0))
                if receive() != packet(4, seq, 0):
                    raise RuntimeError(f"{multiplier}x: missing result for job {seq}")
                check_outputs("Result")
                if not measurement:
                    results.append(mapping[outputs])
                    return results[-1]

            check_outputs("Ready")
            if measurement:
                workload(job, pixels, chroma, measurement.samples)
                parent.close()
                measurement.wait_for_exit(pid)
            else:
                gray = bytes([96]) * pixels + bytes([128]) * (slot - pixels)
                job(gray, gray)
                if multiplier == 2:
                    cache_sequence(job, pixels, chroma, profile)
                if require_native:
                    check_native(job, pixels, chroma, profile)
        except BaseException:
            with suppress(ProcessLookupError):
                os.kill(pid, signal.SIGKILL)
            raise
        finally:
            parent.close()
            _, status = os.waitpid(pid, 0)
        if os.waitstatus_to_exitcode(status) != 0:
            raise RuntimeError("helper failed to shut down cleanly")
        return results


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helper", type=Path)
    parser.add_argument("model", type=Path)
    parser.add_argument("uuid", type=UUID)
    parser.add_argument("--require-native", action="store_true",
                        help="require native YUV reconstruction in both upscaled profiles (4:2:0 and 4:2:2)")
    parser.add_argument("--profile", action="store_true",
                        help="report unpaced synthetic ×2 timings for all four profiles as JSON "
                             "(diagnostic helper, Linux 5.3+)")
    parser.add_argument("--samples", type=int, help="jobs per profile, 1..1000 (default: 100)")
    parser.add_argument("--size", choices=("1280x720", "1920x1080", "2560x1440", "3840x2160"),
                        help="synthetic input size, not inference size (default: 1920x1080)")
    formats = parser.add_mutually_exclusive_group()
    formats.add_argument("--yuv420", action="store_true", help="profile 4:2:0 (default)")
    formats.add_argument("--yuv422", action="store_true", help="profile 4:2:2")
    args = parser.parse_args()
    target = str(args.helper.resolve()), args.model, args.uuid
    if args.profile:
        from profile_rife import report

        if args.require_native:
            parser.error("--require-native is a warm-up check, not a profiling option")
        if args.samples is not None and not 1 <= args.samples <= 1000:
            parser.error("--samples must be between 1 and 1000")
        try:
            print(report(check, target, args.size or "1920x1080", args.samples or 100, args.yuv422))
        except (OSError, RuntimeError) as error:
            parser.exit(1, f"{error}\n")
        parser.exit()
    if args.samples is not None or args.size or args.yuv420 or args.yuv422:
        parser.error("--samples, --size and YUV selection require --profile")
    check(*target, 2, profile=5, expect_bad_request=True)
    check(*target, 2, reserved=1, expect_bad_request=True)
    for profile in (3, 4):
        check(*target, 4, profile=profile, expect_bad_request=True)
        check(*target, 2, profile=profile, reserved=1, expect_bad_request=True)

    classic = zip(check(*target, 2, profile=0), check(*target, 2, profile=1), strict=True)
    for seq, (expected, actual) in enumerate(classic, 1):
        if actual != expected:
            raise RuntimeError(f"2x: Normal differs from legacy at job {seq}")
    print("2x: GPU warm-up complete at Ready, first Job processed, Normal matches legacy")
    for profile, name in ((2, "Performance"), (3, "NormalUpscaled"), (4, "PerformanceUpscaled")):
        check(*target, 2, profile=profile, require_native=args.require_native)
        if args.require_native:
            check(*target, 2, profile=profile, yuv422=True, require_native=True)
        print(f"2x {name}: GPU warm-up complete at Ready, motion and cache controls passed")
    if args.require_native:
        print("2x: profiles 3 and 4 preserved native YUV in 4:2:0 and 4:2:2; classic control clipped")
    check(*target, 4)
    print("4x: GPU warm-up complete at Ready, first Job processed")
