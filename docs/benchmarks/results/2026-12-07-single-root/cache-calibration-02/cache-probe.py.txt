"""Verify whether file pages in an owned fixture can be evicted on request."""
import ctypes
import json
import mmap
import os
from pathlib import Path
import tempfile

LIBC = ctypes.CDLL(None, use_errno=True)
MINCORE = LIBC.mincore
MINCORE.argtypes = (ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_ubyte))
MINCORE.restype = ctypes.c_int
SIZE = 1024 * 1024
PAGES = SIZE // mmap.PAGESIZE


def measure(stream):
    with mmap.mmap(stream.fileno(), SIZE, access=mmap.ACCESS_COPY) as mapping:
        page = ctypes.c_char.from_buffer(mapping)
        address = ctypes.addressof(page)
        count = (ctypes.c_ubyte * PAGES)()
        result = MINCORE(address, SIZE, count)
        del page
        if result:
            raise OSError(ctypes.get_errno(), "mincore failed")
        return sum(bool(value & 1) for value in count)


def probe(directory):
    with tempfile.TemporaryFile(dir=directory) as stream:
        stream.write(b"x" * SIZE)
        stream.flush()
        os.fsync(stream.fileno())
        before = measure(stream)
        os.posix_fadvise(stream.fileno(), 0, SIZE, os.POSIX_FADV_DONTNEED)
        after = measure(stream)
        stream.seek(0)
        assert stream.read() == b"x" * SIZE
        reread = measure(stream)
    return {"fixture_dir": str(Path(directory)), "bytes": SIZE, "pages": PAGES,
            "before": before, "after_fadvise": after, "after_reread": reread}


print(json.dumps(probe(os.environ["LOCKS_CACHE_PROBE_DIR"])))
