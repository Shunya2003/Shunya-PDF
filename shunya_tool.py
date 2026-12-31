"""Python wrapper for the separate native ShunyaPDF toolkit. No PDF runtime imported."""
import json, os, subprocess, warnings
from pathlib import Path
_ROOT=Path(__file__).resolve().parent
def run(*args, password=None, new_password=None, owner_password=None):
    env=os.environ.copy()
    for key,value in [('SHUNYA_PDF_PASSWORD',password),('SHUNYA_PDF_NEW_PASSWORD',new_password),('SHUNYA_PDF_OWNER_PASSWORD',owner_password)]:
        if value is not None:env[key]=value
    name='shunya_tool.exe' if os.name=='nt' else 'shunya_tool'
    exe=_ROOT/'target'/'release'/name
    if not exe.exists():exe=_ROOT/'bin'/name
    p=subprocess.run([str(exe),*map(str,args)],env=env,capture_output=True,text=True,check=True)
    if p.stderr.strip(): warnings.warn(p.stderr.strip(), RuntimeWarning, stacklevel=2)
    return p.stdout
def inspect(path,kind="metadata",**kwargs):
    if kind not in ("metadata","bookmarks","links","forms","audit"):raise ValueError("unknown inspect kind")
    return json.loads(run(kind,path,**kwargs))
def audit(path,**kwargs):
    """Return a JSON security and privacy audit report for a PDF."""
    return json.loads(run("audit",path,**kwargs))
def scrub(path,out,**kwargs):
    """Strip Info/XMP metadata, JavaScript, auto-actions, and embedded files."""
    return run("scrub",path,out,**kwargs)
def watermark(path,out,text,pages="all",**kwargs):
    """Add a diagonal gray text watermark to selected pages."""
    return run("watermark",path,out,text,pages,**kwargs)
def crop(path,out,rect,pages="all",**kwargs):
    """Set CropBox (x0,y0,x1,y1 tuple or comma string) on selected pages."""
    spec=",".join(map(str,rect)) if not isinstance(rect,str) else rect
    return run("crop",path,out,spec,pages,**kwargs)
def redact(path,out,rect,pages="all",**kwargs):
    """True visual + content redaction of area (x0,y0,x1,y1) on selected pages."""
    spec=",".join(map(str,rect)) if not isinstance(rect,str) else rect
    return run("redact",path,out,spec,pages,**kwargs)
def redact_text(path,out,text,pages="all",**kwargs):
    """Erase matching text from content streams and draw opaque black redaction boxes."""
    return run("redact-text",path,out,text,pages,**kwargs)
def signatures(path,**kwargs):
    """Inspect digital signatures and ByteRange full-file coverage."""
    return json.loads(run("signatures",path,**kwargs))
def sign(path,out,cert_pem,key_pem,reason=None,location=None,**kwargs):
    """Apply an Adobe-compatible PKCS#7 detached digital signature."""
    args=["sign",path,out,cert_pem,key_pem]
    if reason is not None:
        args.append(reason)
        if location is not None:
            args.append(location)
    return run(*args,**kwargs)
def verify_signatures(path,ca_pem=None,**kwargs):
    """Cryptographically verify PKCS#7/CMS PDF signatures and ByteRange integrity."""
    args=["verify-signatures",path] + ([ca_pem] if ca_pem else [])
    return json.loads(run(*args,**kwargs))
def xfa(path,**kwargs):
    """Extract XFA XML form packets as a list of {name, xml} dicts."""
    return json.loads(run("xfa",path,**kwargs))
def from_markdown(md_path,out_pdf,**kwargs):
    """Generate a multi-page PDF from a Markdown file."""
    return run("from-markdown",md_path,out_pdf,**kwargs)
def from_images(out_pdf,image_paths,**kwargs):
    """Generate a multi-page PDF from JPEG images."""
    return run("from-images",out_pdf,*image_paths,**kwargs)
def compress(path,out,**kwargs):
    """Deduplicate identical streams, Flate-compress, and prune orphaned objects."""
    return run("compress",path,out,**kwargs)
def fill(path,out,values,**kwargs):
    if not isinstance(values,dict) or not all(isinstance(k,str) and isinstance(v,str) and '=' not in k for k,v in values.items()):raise ValueError("fields must be string name/value pairs")
    return run("fill",path,out,*[f"{k}={v}" for k,v in values.items()],**kwargs)
def render(*args,**kwargs):
    from shunya_render import render as fn
    return fn(*args,**kwargs)

def render_native(input_pdf, output_dir, dpi=150, page=None, timeout=120):
    """Experimental pure-Rust Hayro backend; independent subprocess.
    
    PDFium remains the compatibility renderer. No automatic fallback.
    """
    name='shunya_render.exe' if os.name=='nt' else 'shunya_render'
    exe=_ROOT/'native-render'/'target'/'release'/name
    if not exe.exists():exe=_ROOT/'bin'/name
    subprocess.run([str(exe),str(input_pdf),str(output_dir),str(dpi),"all" if page is None else str(page)],check=True,timeout=timeout)
    return json.loads((Path(output_dir)/'manifest.json').read_text())
