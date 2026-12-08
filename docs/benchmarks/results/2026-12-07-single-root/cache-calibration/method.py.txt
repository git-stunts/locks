"""Verify cache treatments on actual loose objects before timing Bash checks."""
import ctypes
import importlib.util
import json
import mmap
import os
from pathlib import Path
import random
import shutil
import tempfile

SPEC = importlib.util.spec_from_file_location("bulk", Path(__file__).with_name("bulk-calibration.py"))
BULK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BULK)
PILOT = BULK.PILOT
LIBC = ctypes.CDLL(None, use_errno=True)
MINCORE = LIBC.mincore
MINCORE.argtypes = (ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_ubyte))
MINCORE.restype = ctypes.c_int
SEED = 91024
SIZE = 1024


def resident(path, action=None):
    with path.open("rb") as stream:
        if action == "warm":
            stream.read()
        elif action == "cold":
            os.fsync(stream.fileno())
            os.posix_fadvise(stream.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)
        length = path.stat().st_size
        pages = (length + mmap.PAGESIZE - 1) // mmap.PAGESIZE
        with mmap.mmap(stream.fileno(), length, access=mmap.ACCESS_COPY) as mapping:
            view = ctypes.c_char.from_buffer(mapping)
            counts = (ctypes.c_ubyte * pages)()
            error = MINCORE(ctypes.addressof(view), length, counts)
            del view
            if error:
                raise OSError(ctypes.get_errno(), "mincore failed")
            return sum(bool(value & 1) for value in counts), pages


def trial(template, target, cache):
    shutil.copytree(template, target)
    leaves = sorted(path for path in (target / "objects").glob("*/*") if path.is_file())
    for path in leaves:
        resident(path, cache)
    before = list(map(resident, leaves))
    pages = sum(total for _, total in before)
    cached_before = sum(count for count, _ in before)
    accepted = cached_before == (pages if cache == "warm" else 0)
    result = PILOT.run(BULK.environment(target), ("check", BULK.plain_path(0)))
    cached_after = sum(resident(path)[0] for path in leaves)
    return {"cache": cache, "files": len(leaves), "pages": pages, "cached_before": cached_before,
            "cached_after": cached_after, "result": result, "accepted_cache": accepted}


def main():
    output = Path("/scratch/out/real-store-cache.json")
    limits = {name: Path(f"/sys/fs/cgroup/{name}").read_text().strip()
              for name in ("memory.max", "memory.swap.max", "pids.max", "cpu.max")}
    with tempfile.TemporaryDirectory(prefix="benchmark-cache-", dir="/work") as work:
        base = Path(work)
        stat = shutil.disk_usage(base)
        assert stat.free >= 50 * 1024**3, stat
        template = base / "template.git"
        BULK.git(template, "init", "--quiet", "--bare")
        BULK.bulk_root(template, base / "inputs", SIZE, 0)
        PILOT.must(BULK.environment(template), "doctor")
        conditions = ["cold", "warm"] * 2
        random.Random(SEED).shuffle(conditions)
        results = [trial(template, base / f"case-{i}.git", condition) for i, condition in enumerate(conditions)]
    output.write_text(json.dumps({"source": PILOT.REVISION, "size": SIZE, "seed": SEED,
                                  "limits": limits, "results": results}, indent=2) + "\n")
    for row in results:
        print(f"{row['cache']}: {row['cached_before']}/{row['pages']} pages before, "
              f"{row['cached_after']} after; check exit {row['result']['exit']}")
    assert all(row["accepted_cache"] and row["result"]["exit"] == 0
               and row["result"]["events"][0]["state"] == "held" for row in results)


if __name__ == "__main__":
    main()
