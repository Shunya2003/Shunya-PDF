"""Python front door to ShunyaPDF. Exact plain text is the migration contract."""
__version__ = "0.23.0"

import ctypes as ct
import json
import os
import sys
from pathlib import Path
from threading import RLock
from functools import lru_cache
from concurrent.futures import ThreadPoolExecutor

P, N = ct.c_void_p, ct.c_size_t

@lru_cache(maxsize=1)
def _library():
    root = Path(__file__).resolve().parent
    if sys.platform == 'win32' or os.name == 'nt':
        name = 'shunya_engine.dll'
    elif sys.platform == 'darwin':
        name = 'libshunya_engine.dylib'
    else:
        name = 'libshunya_engine.so'
    path = root/'target'/'release'/name
    dll = ct.CDLL(str(path if path.is_file() else root/'bin'/name))
    dll.shunya_open.argtypes = [ct.c_char_p,ct.c_uint,ct.POINTER(N),P,N]
    dll.shunya_open.restype = P
    dll.shunya_page.argtypes = [P,N,ct.POINTER(N)]
    dll.shunya_page.restype = P
    dll.shunya_drop.argtypes = [P]
    dll.shunya_drop.restype = None
    return dll

class _Rust:
    def __init__(self,path,backend):
        self.dll=_library()
        self.handle=None
        raw=os.fsencode(path)
        if b'\0' in raw: raise ValueError('NUL in path')
        count,err=N(),ct.create_string_buffer(512)
        self.handle=self.dll.shunya_open(raw,{'native':0,'markdown':1,'compat':2,'structured':3}[backend],
                                         ct.byref(count),err,len(err))
        if not self.handle: raise RuntimeError(err.value.decode(errors='replace'))
        self.count=count.value

    def page(self,index):
        n=N()
        pointer=self.dll.shunya_page(self.handle,index,ct.byref(n))
        if not pointer: raise IndexError(index)
        return ct.string_at(pointer,n.value).decode()

    def close(self):
        if self.handle:
            ptr,self.handle=self.handle,None
            self.dll.shunya_drop(ptr)

    def __del__(self):
        if getattr(self,'handle',None): self.close()

def _delta(page,a,b):
    first=next((i for i,(x,y) in enumerate(zip(a,b)) if x!=y),min(len(a),len(b)))
    kind='whitespace' if ''.join(a.split())==''.join(b.split()) else 'content_or_order'
    return dict(page=page,kind=kind,first_character=first,reference_length=len(a),candidate_length=len(b))

class Page:
    def __init__(self,doc,i):
        self._doc=doc
        self.number=i
    def get_text(self,option='text',**kwargs):
        return self._doc._read(self.number,option,kwargs)
    def get_markdown(self):
        return self._doc._read_mode(self.number,'markdown')
    def get_structured(self):
        return json.loads(self._doc._read_mode(self.number,'structured'))
    def search_for(self,query,*,case_sensitive=False):
        """Return matching (x0, y0, x1, y1) bounding boxes on this page."""
        if not query:
            return []
        needle=query if case_sensitive else query.lower()
        data=self.get_structured()
        rects=[]
        for r in data.get('runs',[]):
            txt=r.get('text','')
            hay=txt if case_sensitive else txt.lower()
            if needle in hay:
                x0=min(r['x'],r['end_x'])
                x1=max(r['x'],r['end_x'])
                y0=max(0.0,min(r['baseline'],r['end_y'])-r['font_size'])
                y1=max(r['baseline'],r['end_y'])
                rects.append((x0,y0,x1,y1))
        return rects
    def render(self, output_png, *, dpi=150):
        """Render this page to a PNG file using the pure-Rust Hayro renderer."""
        import shutil, tempfile
        import shunya_tool
        out = Path(output_png)
        if out.exists():
            raise FileExistsError(out)
        with tempfile.TemporaryDirectory() as td:
            d = Path(td) / "out"
            shunya_tool.render_native(self._doc._path, d, dpi=dpi, page=self.number + 1)
            src = d / f"page-{self.number + 1:04d}.png"
            shutil.copy2(src, out)
        return out
    def __getattr__(self,name):
        if name.startswith('_'): raise AttributeError(name)
        return getattr(self._doc._reference_page(self.number),name)

class Document:
    def __init__(self,path,*,backend='reference',candidate='native'):
        if backend not in ('reference','shadow','native','compat','markdown','structured'): raise ValueError(backend)
        if candidate not in ('native','compat'): raise ValueError(candidate)
        self._path=Path(path).resolve()
        self._lock=RLock()
        self._closed=False
        self.backend=backend
        self._reference=None
        self._rust=None
        self._extra_rust={}
        self.differences={}
        self.checked=set()
        if backend in ('reference','shadow'):
            import pymupdf
            self._reference=pymupdf.open(self._path)
            self.page_count=len(self._reference)
        if backend=='shadow':
            try:
                self._rust=_Rust(self._path,candidate)
                if self._rust.count!=self.page_count:
                    self.differences[-1]=dict(kind='page_count',reference=self.page_count,candidate=self._rust.count)
            except (OSError,RuntimeError,ValueError,AttributeError) as error:
                self.differences[-1]=dict(kind='candidate_unavailable',error=type(error).__name__)
        elif backend!='reference':
            self._rust=_Rust(self._path,backend)
            self.page_count=self._rust.count

    def _reference_page(self,i):
        with self._lock:
            if self._closed: raise ValueError('closed document')
            if self._reference is None:
                raise NotImplementedError('Use reference or shadow for other PyMuPDF operations')
            return self._reference[i]

    def _read(self,i,option,kwargs):
        with self._lock:
            if self._closed: raise ValueError('closed document')
            if option!='text' or kwargs:
                return self._reference_page(i).get_text(option,**kwargs)
            if self.backend not in ('shadow','reference'): return self._rust.page(i)
            baseline=self._reference_page(i).get_text()
            if self.backend=='shadow' and self._rust is not None and i not in self.checked:
                try:
                    other=self._rust.page(i)
                    if other!=baseline:self.differences[i]=_delta(i,baseline,other)
                except (IndexError,RuntimeError,UnicodeError) as error:
                    self.differences[i]=dict(page=i,kind='candidate_error',error=type(error).__name__)
                self.checked.add(i)
            return baseline

    def _read_mode(self,i,mode):
        with self._lock:
            if self._closed: raise ValueError('closed document')
            if self.backend==mode and self._rust is not None:
                return self._rust.page(i)
            handle=self._extra_rust.get(mode)
            if handle is None:
                handle=_Rust(self._path,mode)
                self._extra_rust[mode]=handle
            return handle.page(i)

    def search(self,query,*,case_sensitive=False):
        """Search all pages for query and return list of {page, x0, y0, x1, y1, text}."""
        if not query:
            return []
        needle=query if case_sensitive else query.lower()
        hits=[]
        for i in range(len(self)):
            data=json.loads(self._read_mode(i,'structured'))
            for r in data.get('runs',[]):
                txt=r.get('text','')
                hay=txt if case_sensitive else txt.lower()
                if needle in hay:
                    hits.append(dict(
                        page=i+1,
                        x0=min(r['x'],r['end_x']),
                        y0=max(0.0,min(r['baseline'],r['end_y'])-r['font_size']),
                        x1=max(r['x'],r['end_x']),
                        y1=max(r['baseline'],r['end_y']),
                        text=txt,
                    ))
        return hits

    def __len__(self): return self.page_count
    def __getitem__(self,i):
        if not isinstance(i,int):raise TypeError('integer page index required')
        if i<0:i+=len(self)
        if not 0<=i<len(self):raise IndexError(i)
        return Page(self,i)
    load_page=__getitem__
    def __iter__(self):
        for i in range(len(self)):yield self[i]
    def __enter__(self): return self
    def __exit__(self,*args): self.close()
    def __copy__(self): raise TypeError('open each document separately')
    def close(self):
        with self._lock:
            if self._closed:return
            self._closed=True
            if self._rust is not None:self._rust.close()
            for h in self._extra_rust.values():h.close()
            self._extra_rust.clear()
            if self._reference is not None:self._reference.close()

open=Document

def extract(files,*,backend='reference',workers=1):
    """Return lists of pages in input order. Parallel calls run only in native backends."""
    if not 1<=workers<=64: raise ValueError('workers must be 1..64')
    if backend=='shadow': raise ValueError("Use open(...,backend='shadow') to retain diagnostics")
    if backend=='reference' and workers!=1: raise ValueError('Reference API is serial')
    def read(path):
        with open(path,backend=backend) as doc: return [page.get_text() for page in doc]
    if workers==1:return list(map(read,files))
    with ThreadPoolExecutor(workers) as pool:return list(pool.map(read,files))


def iter_structured(path, *, safe_read=True, recover=False):
    """Yield one native page dictionary at a time; check the exit status on exhaustion.
    Close the generator if abandoning it early. Never silently fall back to OCR.
    """
    import subprocess, json
    root = Path(__file__).resolve().parent
    name = 'shunya_engine.exe' if os.name == 'nt' else 'shunya_engine'
    exe = root/'target'/'release'/name
    if not exe.is_file(): exe = root/'bin'/name
    env = os.environ.copy()
    env.pop('SHUNYA_FRAMED', None)
    if safe_read: env['SHUNYA_SAFE_READ'] = '1'
    else: env.pop('SHUNYA_SAFE_READ', None)
    # File-backed stderr prevents a pipe deadlock, even for malformed inputs.
    import tempfile
    with tempfile.TemporaryFile() as err:
        proc = subprocess.Popen([str(exe), 'jsonl-recover' if recover else 'jsonl', os.fspath(path)],
                                stdout=subprocess.PIPE, stderr=err, env=env)
        try:
            for line in proc.stdout:
                yield json.loads(line)
            if proc.wait():
                err.seek(0)
                raise RuntimeError(err.read(8192).decode(errors='replace').strip())
        finally:
            proc.stdout.close()
            if proc.poll() is None:
                proc.terminate()
                proc.wait()
