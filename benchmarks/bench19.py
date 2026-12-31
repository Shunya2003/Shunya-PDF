"""Live same-input benchmark, four extractors; 3 alternating rounds.
PDFBlood tests use local 0.2.1 executable. Timings include process startup."""
import json,os,sys,subprocess,tempfile,statistics,unicodedata,hashlib
from pathlib import Path
import pymupdf
pb=os.getenv('PDFBLOOD','/tmp/pdfblood');jar=os.getenv('PDFBOX','/tmp/pdfbox.jar')
libs=lambda m:list(Path(m.__file__).parent.glob('*.so*'))
def measure(cmd):
    with tempfile.NamedTemporaryFile() as stat,tempfile.TemporaryFile() as out:
        subprocess.run(['./measure',stat.name,*map(str,cmd)],stdout=out,stderr=subprocess.DEVNULL,check=True,timeout=120)
        t,r=map(float,stat.read().split());out.seek(0);raw=out.read()
    return t,r/1024,raw
def normalized(x):return ' '.join(unicodedata.normalize('NFC',x.decode()).split())
with tempfile.TemporaryDirectory() as td:
    p=Path(td)/'combined.pdf'
    with pymupdf.open() as merged:
        for name in json.load(open('data/original.json'))['PyMuPDF']:
            with pymupdf.open(Path('original-inputs')/name) as d:merged.insert_pdf(d)
        merged.save(p)
    engines={
      'ShunyaPDF 0.19':(['bin/shunya_engine','text',p],[Path('bin/shunya_engine')]),
      'ShunyaPDF 0.18':(['bin/v18','text',p],[Path('bin/v18')]),
      'PDFBlood 0.2.1':([pb,'text','--jobs','1',p],[Path(pb)]),
      'PyMuPDF':([sys.executable,'-c','import pymupdf as m,sys; d=m.open(sys.argv[1]); print("\\n".join(p.get_text() for p in d))',p],libs(pymupdf)),
      }
    data={};raws={}
    for i in range(3):
        names=list(engines);k=i
        for n in names[k:]+names[:k]:
            cmd,sizes=engines[n];t,r,raw=measure(cmd);hash_=hashlib.sha256(raw).hexdigest()
            row=data.setdefault(n,dict(seconds=[],rssMiB=[],sizeMiB=sum(x.stat().st_size for x in sizes)/2**20,sha256=hash_))
            assert row['sha256']==hash_,n
            row['seconds'].append(t);row['rssMiB'].append(r);raws[n]=raw
            print('text',n,round(t,3),round(r,2),flush=True)
    markdown={}
    for i in range(3):
        cmds={'ShunyaPDF 0.19':['bin/shunya_engine','markdown',p],'ShunyaPDF 0.18':['bin/v18','markdown',p],'PDFBlood 0.2.1':[pb,'markdown','--jobs','1',p]}
        keys=list(cmds)
        for n in keys[i:]+keys[:i]:
            t,r,raw=measure(cmds[n]);row=markdown.setdefault(n,dict(seconds=[],rssMiB=[],bytes=len(raw),sha256=hashlib.sha256(raw).hexdigest()))
            assert row['sha256']==hashlib.sha256(raw).hexdigest()
            row['seconds'].append(t);row['rssMiB'].append(r);print('markdown',n,round(t,3),round(r,2),flush=True)
    result=dict(pages=364,text=data,markdown=markdown)
    Path('bench19.json').write_text(json.dumps(result,indent=2))
