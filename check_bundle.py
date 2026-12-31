"""Test the shipped native library from an unpacked release without a Cargo build."""
from pathlib import Path
import shunyapdf as sp
import shunya
from tempfile import TemporaryDirectory
import pymupdf as f
with TemporaryDirectory() as td:
    path=Path(td)/'input.pdf'
    with f.open() as writer:
        writer.new_page().insert_text((35,68),'Total 52.19')
        writer.new_page()
        writer.save(path)
    a=sp.extract([path],backend='native')
    assert a==shunya.extract([path])==[['Total 52.19\n','']]
    with sp.open(path,backend='shadow') as doc:
        assert [p.get_text() for p in doc]==a[0] and not doc.differences
        assert len(doc.checked)==2
    print('Native CLI, library and shadow check passed')
