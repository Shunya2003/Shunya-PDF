from readers import *
import time,statistics
os.environ['RAYON_NUM_THREADS']='1'
rows=[r for r in map(json.loads,open('data/audit.jsonl')) if 'ref' in r and not r['old'] and 'Rust' in r and 'PDFBlood' in r]
paths=[Path('data/inputs')/r['file'] for r in rows]
print(len(rows),sum(len(r['ref']) for r in rows),flush=True)
results={}
cmds={'v19':['bin/shunya_engine','markdown'],'v18':['bin/v18','markdown'],'PDFBlood':[pb,'markdown','--jobs','1']}
for i in range(3):
 keys=list(cmds)
 for k in keys[i:]+keys[:i]:
    t=time.perf_counter()
    proc=subprocess.run(cmds[k]+paths,capture_output=True,timeout=600,check=True)
    elapsed=time.perf_counter()-t
    h=hashlib.sha256(proc.stdout).hexdigest()
    row=results.setdefault(k,dict(seconds=[],sha256=h,bytes=len(proc.stdout)))
    assert row['sha256']==h
    row['seconds'].append(elapsed)
    print(k,elapsed,len(proc.stdout),flush=True)
    Path('md19.json').write_text(json.dumps(results,indent=2))
