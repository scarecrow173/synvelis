"""Independent byte and Linux allocation oracle for the opt-in #1037 tests."""
import errno
import hashlib
import json
import os
from pathlib import Path
import resource
import stat
import struct
import sys
import tempfile


MIB = 1 << 20
GIB = 1 << 30
CLIP_FRAMES = 128
FRAME_BYTES = 8
HEADER_BYTES = 690
TIME_REFERENCE = (1 << 32) + 17
CHUNK_BYTES = MIB
WITNESS_WIDTH = 4096
WITNESS_NEXT = 2 * MIB
HIDDEN_CGROUP_DRY_ENV = "SYNVELIS_RF64_DRY_ALLOW_HIDDEN_CGROUP"
HIDDEN_CGROUP_DRY_VALUE = "guarded-120s"
HIDDEN_CGROUP_DRY_FILE_BYTES = 64 * MIB + 8 * FRAME_BYTES + HEADER_BYTES


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def not_run(reason):
    print("NotRun: " + reason, file=sys.stderr)
    raise SystemExit(75)


def hidden_cgroup_dry_budget(host, cgroup_path, size, large, file_limits):
    """Narrow admission exception; never evidence about an unseen quota."""
    if (
        large or size != HIDDEN_CGROUP_DRY_FILE_BYTES or cgroup_path != "/"
        or os.environ.get(HIDDEN_CGROUP_DRY_ENV) != HIDDEN_CGROUP_DRY_VALUE
        or file_limits != (size, size)
    ):
        not_run("Linux cgroup v2 accounting not visible; guarded 64 MiB dry exception not enabled")
    rows = Path("/proc/self/mountinfo").read_text(encoding="utf-8").splitlines()
    mounts = [row.partition(" - ")[2].split() for row in rows]
    if not mounts or any(len(fields) < 3 for fields in mounts):
        not_run("cannot establish that cgroup mounts are hidden")
    if any(fields[0] in ("cgroup", "cgroup2") for fields in mounts):
        not_run("cgroup mount visible but accounting incomplete; no host-only dry exception")
    # Admission is based on host availability only. A hidden quota remains
    # unknown; the caller must use the guarded launch in the run recipe.
    return (host, None, "host-only-hidden-cgroup-dry")


def available_memory(size, large, file_limits):
    """Prefer a visible cgroup bound; constrain the one dry-run exception."""
    meminfo = Path("/proc/meminfo").read_text(encoding="ascii").splitlines()
    host = next(
        (1024 * int(line.split()[1]) for line in meminfo if line.startswith("MemAvailable:")),
        None,
    )
    if host is None:
        not_run("Linux MemAvailable not reported")
    groups = Path("/proc/self/cgroup").read_text(encoding="utf-8").splitlines()
    v2 = [line.split(":", 2)[2] for line in groups if line.startswith("0::")]
    if any("memory" in line.split(":", 2)[1].split(",") for line in groups if ":" in line):
        not_run("cgroup v1 memory accounting is outside this runner")
    if not v2:
        not_run("visible cgroup v2 accounting is required; host MemAvailable alone is insufficient")
    mount = Path("/sys/fs/cgroup")
    if len(v2) != 1:
        not_run("Linux cgroup v2 path is ambiguous")
    try:
        controllers = (mount / "cgroup.controllers").stat()
    except FileNotFoundError:
        if any((mount / name).exists() for name in ("memory.max", "memory.current")):
            not_run("partially visible cgroup accounting; no host-only dry exception")
        return hidden_cgroup_dry_budget(host, v2[0], size, large, file_limits)
    if not stat.S_ISREG(controllers.st_mode):
        not_run("cgroup controllers are not readable as a regular Linux pseudo-file")
    relative = Path(v2[0].lstrip("/"))
    if ".." in relative.parts:
        not_run("unsupported cgroup namespace path")
    selected = mount / relative
    if not selected.is_dir():
        not_run("current cgroup not visible in its mount")
    known = host
    saw_memory_accounting = False
    for directory in (selected, *selected.parents):
        if directory != mount and mount not in directory.parents:
            break
        limit, current = directory / "memory.max", directory / "memory.current"
        if limit.is_file() and current.is_file():
            saw_memory_accounting = True
            cap = limit.read_text(encoding="ascii").strip()
            if cap != "max":
                usage = int(current.read_text(encoding="ascii").strip())
                known = min(known, max(0, int(cap) - usage))
        elif limit.exists() or current.exists():
            not_run("incomplete visible cgroup memory accounting")
    if not saw_memory_accounting:
        not_run("cgroup v2 limits/usage cannot be verified")
    return (host, known, "visible-cgroup-v2")


def sparse_mount_witness(path):
    """Reject mounts that return Linux's permitted all-data SEEK fallback."""
    marker = b"\xa5" * WITNESS_WIDTH
    try:
        # Standard-library TemporaryFile owns only this private leaf. Closing
        # it drops the witness even on NotRun; it is never the product file.
        with tempfile.TemporaryFile(mode="w+b", dir=path) as witness:
            fd = witness.fileno()
            for offset in (0, WITNESS_NEXT):
                if os.pwrite(fd, marker, offset) != WITNESS_WIDTH:
                    not_run("short write preparing the sparse mount witness")
            os.fsync(fd)
            info = os.fstat(fd)
            if info.st_dev != path.stat().st_dev or not stat.S_ISREG(info.st_mode):
                not_run("witness is not a regular file on the owned output mount")
            start = os.lseek(fd, 0, os.SEEK_DATA)
            hole = os.lseek(fd, 0, os.SEEK_HOLE)
            later = os.lseek(fd, MIB, os.SEEK_DATA)
            if not (
                info.st_size == WITNESS_NEXT + WITNESS_WIDTH
                and 2 * WITNESS_WIDTH <= info.st_blocks * 512 < info.st_size
                and start == 0
                and WITNESS_WIDTH <= hole < MIB
                and WITNESS_NEXT <= later < WITNESS_NEXT + WITNESS_WIDTH
            ):
                not_run("output mount did not report the known sparse witness gap")
    except (AttributeError, OSError) as error:
        not_run("cannot validate sparse seek behavior on the output mount: " + str(error))
    return {"known_sparse_gap_verified": True, "known_witness_hole": hole,
            "known_witness_next_data": later}


def preflight(path, size, large):
    try:
        vfs = os.statvfs(path)
        available_bytes = vfs.f_bavail * vfs.f_frsize
        file_limits = resource.getrlimit(resource.RLIMIT_FSIZE)
        file_limit, hard_file_limit = file_limits
        host_mem, effective_mem, accounting = available_memory(size, large, file_limits)
    except (OSError, ValueError) as error:
        not_run("cannot establish Linux free-space or memory budget: " + str(error))
    margin = (512 if large else 64) * MIB
    if available_bytes < size + margin:
        not_run(f"need {size + margin} available output bytes; got {available_bytes}")
    if file_limit != resource.RLIM_INFINITY and file_limit < size:
        not_run(f"process file limit {file_limit} is below {size}")
    if vfs.f_files and vfs.f_favail < 16:
        not_run("fewer than 16 available inodes")
    minimum_mem = (13 * GIB // 2) if large else (3 * GIB // 2)
    admitted_mem = host_mem if effective_mem is None else effective_mem
    if admitted_mem < minimum_mem:
        not_run(f"need {minimum_mem} admission memory bytes; got {admitted_mem} ({accounting})")
    witness = sparse_mount_witness(path)
    print(json.dumps({"available_output_bytes": available_bytes,
                      "available_output_inodes": vfs.f_favail,
                      "effective_available_memory_bytes": effective_mem,
                      "host_available_memory_bytes": host_mem,
                      "memory_accounting": accounting,
                      "maximum_file_bytes": file_limit,
                      "hard_maximum_file_bytes": hard_file_limit,
                      "planned_file_bytes": size,
                      **witness}, sort_keys=True))


def exact(src, n):
    chunk = src.read(n)
    require(len(chunk) == n, "unexpected EOF")
    return chunk


def marker(j):
    return struct.pack("<ff", (j + 1) / 256, -(j + 1) / 512)


def verify_header(header, size, payload, frames):
    require(header[:12] == b"RF64\xff\xff\xff\xffWAVE", "wrong RF64 sentinel")
    require(header[12:16] == b"ds64", "missing first ds64")
    require(struct.unpack_from("<IQQQI", header, 16)
            == (28, size - 8, payload, frames, 0), "wrong ds64")
    require(header[48:52] == b"fmt " and
            struct.unpack_from("<IHHIIHH", header, 52)
            == (16, 3, 2, 96000, 768000, FRAME_BYTES, 32), "wrong fmt")
    require(header[72:76] == b"bext" and struct.unpack_from("<I", header, 76)[0] == 602,
            "wrong bext chunk")
    bext = header[80:682]
    require(struct.unpack_from("<IIH", bext, 338) == (17, 1, 0), "wrong BWF time/version")
    require(bext == b"\0" * 338 + struct.pack("<Q", TIME_REFERENCE) + b"\0" * (602 - 346),
            "unexpected unapproved metadata")
    require(header[682:690] == b"data\xff\xff\xff\xff", "wrong data sentinel")


def verify_allocation(src, size):
    actual = os.fstat(src.fileno())
    require(stat.S_ISREG(actual.st_mode) and actual.st_size == size, "wrong finalized file length/type")
    allocated = actual.st_blocks * 512
    require(allocated >= size, "st_blocks smaller than finalized file length")
    try:
        data = os.lseek(src.fileno(), 0, os.SEEK_DATA)
        first_hole = os.lseek(src.fileno(), 0, os.SEEK_HOLE)
    except AttributeError as error:
        not_run("Linux allocation requires SEEK_DATA/SEEK_HOLE: " + str(error))
    except OSError as error:
        if error.errno in (errno.EINVAL, errno.ENOTSUP, errno.ENOSYS):
            not_run("filesystem does not attest SEEK_DATA/SEEK_HOLE: " + str(error))
        raise SystemExit("unexpected allocation seek failure: " + str(error)) from error
    require(data == 0 and first_hole == size, "file contains an allocated-range hole")
    return allocated


def expected_sha(late):
    clip = b"".join(marker(i) for i in range(CLIP_FRAMES))
    hash_ = hashlib.sha256(clip)
    zeros = b"\0" * CHUNK_BYTES
    full, remaining = divmod((late - CLIP_FRAMES) * FRAME_BYTES, CHUNK_BYTES)
    for _ in range(full):
        hash_.update(zeros)
    hash_.update(zeros[:remaining])
    hash_.update(clip)
    return hash_.hexdigest()


def verify(path, boundary, size, payload, frames, product_sha):
    cross = (boundary - HEADER_BYTES) // FRAME_BYTES
    pcm_cross = boundary // FRAME_BYTES
    late = frames - CLIP_FRAMES
    probes = [0, CLIP_FRAMES - 1, CLIP_FRAMES, late - 1, late,
              cross - 1, cross, cross + 1, pcm_cross - 1, pcm_cross,
              pcm_cross + 1, frames - 1]
    with open(path, "rb") as src:
        allocated = verify_allocation(src, size)
        src.seek(0)
        verify_header(exact(src, HEADER_BYTES), size, payload, frames)
        for i in probes:
            src.seek(HEADER_BYTES + FRAME_BYTES * i)
            expected = (marker(i) if i < CLIP_FRAMES
                        else marker(i - late) if i >= late
                        else b"\0" * FRAME_BYTES)
            require(exact(src, FRAME_BYTES) == expected, f"PCM mismatch at frame {i}")
        actual = hashlib.sha256()
        src.seek(HEADER_BYTES)
        remaining = payload
        while remaining:
            count = min(remaining, CHUNK_BYTES)
            actual.update(exact(src, count))
            remaining -= count
        require(src.read(1) == b"", "unexpected bytes after exact PCM EOF")
    digest = actual.hexdigest()
    require(digest == expected_sha(late) == product_sha.lower(),
            "independent expected / actual file / product receipt PCM mismatch")
    print(json.dumps({"allocated_bytes": allocated, "byte_length": size,
                      "ds64_frames": frames, "ds64_data_bytes": payload,
                      "ds64_riff_size": size - 8, "bext_reference": TIME_REFERENCE,
                      "first_hole": size, "seek_data": 0, "probed_frames": probes,
                      "pcm_sha256": digest}, sort_keys=True))


def main():
    mode, path_arg, boundary_arg, product_sha = sys.argv[1:]
    boundary = int(boundary_arg)
    require(boundary in (64 * MIB, 4 * GIB), "unexpected test boundary")
    frames = boundary // FRAME_BYTES + 8
    payload = frames * FRAME_BYTES
    size = HEADER_BYTES + payload
    path = Path(path_arg)
    require(path.is_absolute(), "use a path under the owned absolute test directory")
    if mode == "preflight":
        preflight(path, size, boundary == 4 * GIB)
    elif mode == "verify":
        require(len(product_sha) == 64, "missing product receipt PCM SHA")
        verify(path, boundary, size, payload, frames, product_sha)
    else:
        raise SystemExit("unknown oracle mode")


if __name__ == "__main__":
    main()
