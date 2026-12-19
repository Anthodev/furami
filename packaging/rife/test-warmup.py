#!/usr/bin/env python3
"""Check GPU warm-up before Ready and Normal 2x frame reuse against legacy inference."""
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


def cache_sequence(job, pixels):
    def frame(y, u=128, v=128):
        return bytes([y]) * pixels + bytes([u]) * (pixels // 4) + bytes([v]) * (pixels // 4)

    a, b, c, d = (frame(y) for y in (64, 112, 128, 160))
    cu, dv = frame(128, u=176), frame(160, v=80)
    # Both slots change on a jump. Comparing against the live second slot
    # instead of a private snapshot would falsely reuse C or D.
    pairs = ((a, b), (b, c), (cu, cu), (cu, d), (dv, dv), (dv, a))
    controls = ((c, cu), (d, dv))  # Outputs if the old first input were reused.
    results = [job(seq, left, right) for seq, (left, right) in enumerate(pairs + controls, 2)]
    if results[2] == results[-2] or results[4] == results[-1]:
        raise RuntimeError("2x: stale input indistinguishable after a chroma-only jump")
    return results


def check(helper, model, uuid, multiplier, *, profile=0, reserved=0, expect_bad_request=False):
    width, height = 2560, 1440
    pixels = width * height
    slot = pixels * 3 // 2  # planar 4:2:0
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
        pid = os.posix_spawn(helper, [helper], env, file_actions=actions)
        child.close()
        try:
            parent.sendall(packet(1, width, height, 1, multiplier,
                                  *struct.unpack("<4I", uuid.bytes), 2, 1, 0, 0, profile, reserved))
            reply = parent.recv(PACKET.size)
            if expect_bad_request:
                if reply != packet(5, 1):
                    raise RuntimeError(f"expected BadRequest for HELLO words 14/15: {profile}/{reserved}")
                return []
            if reply != packet(2):
                raise RuntimeError("helper did not send Ready")

            def check_outputs(stage):
                for offset in range(2 * slot, extent, slot):
                    if mapping[offset:offset + slot] == untouched:
                        raise RuntimeError(f"{multiplier}x: output slot untouched at {stage}")

            def job(seq, left, right):
                mapping[:slot] = left
                mapping[slot:2 * slot] = right
                mapping[outputs] = untouched * (multiplier - 1)
                parent.sendall(packet(3, seq, 0))
                if parent.recv(PACKET.size) != packet(4, seq, 0):
                    raise RuntimeError(f"{multiplier}x: missing result for job {seq}")
                check_outputs("Result")
                return mapping[outputs]

            check_outputs("Ready")
            gray = bytes([96]) * pixels + bytes([128]) * (slot - pixels)
            job(1, gray, gray)
            results = cache_sequence(job, pixels) if multiplier == 2 else []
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
    args = parser.parse_args()
    helper = str(args.helper.resolve())
    check(helper, args.model, args.uuid, 2, profile=3, expect_bad_request=True)
    check(helper, args.model, args.uuid, 2, reserved=1, expect_bad_request=True)
    legacy = check(helper, args.model, args.uuid, 2, profile=0)
    normal = check(helper, args.model, args.uuid, 2, profile=1)
    for seq, (expected, actual) in enumerate(zip(legacy, normal, strict=True), 2):
        if actual != expected:
            raise RuntimeError(f"2x: Normal differs from legacy at job {seq}")
    print("2x: GPU warm-up complete at Ready, first Job processed, Normal matches legacy")
    check(helper, args.model, args.uuid, 4)
    print("4x: GPU warm-up complete at Ready, first Job processed")
