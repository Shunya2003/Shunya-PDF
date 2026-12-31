"""Batch API for the Rust executable. Returns a list of page strings per file."""
import os
import struct
import subprocess
from pathlib import Path

def _decode_frames(data, documents):
    pos = 0
    docs = []
    for _ in range(documents):
        if len(data)-pos < 4:
            raise ValueError('truncated document frame')
        count, = struct.unpack_from('<I', data, pos)
        pos += 4
        if count > (len(data)-pos)//8:
            raise ValueError('invalid framed page count')
        pages = []
        for _ in range(count):
            if len(data)-pos < 8:
                raise ValueError('truncated page frame')
            n, = struct.unpack_from('<Q', data, pos)
            pos += 8
            if n > len(data)-pos:
                raise ValueError('truncated page text')
            pages.append(data[pos:pos+n].decode())
            pos += n
        docs.append(pages)
    if pos != len(data):
        raise ValueError('bad response length')
    return docs

def extract(files, mode='text', workers=1, *, executable=None, timeout=None):
    """Extract each file in input order; optional subprocess timeout in seconds."""
    if mode not in ('text','compat','markdown') or not 1 <= workers <= 64:
        raise ValueError('mode or worker count')
    files = list(files)
    if not files:
        return []
    root = Path(__file__).resolve().parent
    name = 'shunya_engine.exe' if os.name == 'nt' else 'shunya_engine'
    exe = root/'target'/'release'/name
    if not exe.exists():
        exe = root/'bin'/name
    if executable is not None:
        exe = Path(executable).resolve()
    result = subprocess.run(
        [exe, mode, *files],
        env=dict(os.environ, RAYON_NUM_THREADS=str(workers), SHUNYA_FRAMED='1'),
        capture_output=True, timeout=timeout,
    )
    if result.returncode:
        raise RuntimeError(result.stderr.decode(errors='replace'))
    return _decode_frames(result.stdout, len(files))
