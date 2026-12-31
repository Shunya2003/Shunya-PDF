"""Six editing rounds on 300 repackaged real pages."""
import json,os,subprocess,tempfile,statistics
from pathlib import Path
from reportlab.pdfgen.canvas import Canvas
import pymupdf as m
pb=os.getenv('PDFBLOOD','/tmp/pdfblood')
import hashlib
validated_text={}
def read(paths):
    out=[]
    for p in paths:
        key=hashlib.sha256(p.read_bytes()).digest()
        if key not in validated_text:
            with m.open(p) as d:
                validated_text[key]=[q.get_text() for q in d]
        out.extend(validated_text[key])
    return out
with tempfile.TemporaryDirectory() as td:
    root=Path(td);inputs=[];truth=[]
    import sys
    dataset=sys.argv[1]
    if dataset=='original':
        paths=[Path('original-inputs')/n for n in json.load(open('data/original.json'))['PyMuPDF']]
    else:
        rows=[r for r in map(json.loads,open('data/audit.jsonl')) if 'ref' in r and not r['old'] and 'Rust' in r and 'PDFBlood' in r]
        paths=[Path('data/inputs')/r['file'] for r in sorted(rows,key=lambda r:-len(r['ref']))[:3]]
    with m.open() as combined:
        offsets=[]
        for path in paths:
            offsets.append(len(combined))
            with m.open(path) as d:combined.insert_pdf(d,widgets=(dataset!="original"))
        for f in range(3):
            p=root/f'input-{f}.pdf'
            inputs.append(p)
            with m.open() as part:
                start=f*100 if dataset=='original' else offsets[f]
                part.insert_pdf(combined,from_page=start,to_page=start+99)
                part.save(p)
    truth=read(inputs);assert len(truth)==300
    merged=root/'baseline.pdf'
    with m.open() as d:
        for p in inputs:
            with m.open(p) as src:d.insert_pdf(src)
        d.save(merged)
    with m.open(merged) as d:
        rotations=[(p.rotation+90)%360 for p in d]
    scores={}
    for action in ['merge','rotate','split']:
        rows={}
        for i in range(6):
            engines=['ShunyaPDF','ShunyaPDF v18','PDFBlood']
            if i>=3:engines.reverse()
            j=i%3
            for engine in engines[j:]+engines[:j]:
                target=root/f'{action}-{i}-{engine}'
                if action!='split':target=target.with_suffix('.pdf')
                if engine.startswith('ShunyaPDF'):
                    e='bin/tool-v18' if engine.endswith('v18') else 'bin/shunya_tool'
                    cmd={'merge':[e,'merge',target,*inputs],'rotate':[e,'rotate',merged,target,'90'],'split':[e,'split',merged,target,'100']}[action]
                else:
                    cmd={'merge':[pb,'merge',*inputs,'-o',target],'rotate':[pb,'rotate',merged,'--by','90','-o',target],'split':[pb,'split',merged,'--every','100','-o',target]}[action]
                with tempfile.NamedTemporaryFile() as stat:
                    proc=subprocess.run(['./measure19',stat.name,*map(str,cmd)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=120)
                    if proc.returncode:
                        rows.setdefault(engine,dict(seconds=[],rssMiB=[],errors=[])).setdefault('errors',[]).append(proc.stderr.decode(errors='replace')[:300]);continue
                    t,r,cpu=map(float,stat.read().split())
                if action=='split':
                    paths=sorted(target.glob('*.pdf'))
                    actual=read(paths)
                    # PDFBlood filenames may sort by a different convention.
                    counts=[len(m.open(x)) for x in paths]
                    valid=actual==truth and counts==[100,100,100]
                else:
                    valid=read([target])==truth
                    if action=='rotate':
                        with m.open(target) as d:valid=valid and [p.rotation for p in d]==rotations
                row=rows.setdefault(engine,dict(seconds=[],rssMiB=[],valid=[]))
                row.setdefault('cpuSeconds',[]).append(cpu);row['seconds'].append(t);row['rssMiB'].append(r/1024);row.setdefault('valid',[]).append(valid)
                print(action,engine,round(t,3),round(r/1024,2),valid,flush=True)
        scores[action]=rows
        Path(f'repeat19-{dataset}.json').write_text(json.dumps(scores,indent=2))
