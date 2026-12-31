from readers import *
from time import perf_counter
from statistics import median
from concurrent.futures import ProcessPoolExecutor

def run(key,w,paths):
 if key=='v19':return shunya.extract(paths,workers=w,executable='bin/shunya_engine')
 if key=='v18':return shunya.extract(paths,workers=w,executable='bin/v18')
 if key=='PDFBlood':return blood(paths,w)
 if w==1:return list(map(reference,paths))
 with ProcessPoolExecutor(w) as pool:return list(pool.map(reference,paths))
def hashes(docs):return [list(map(digest,d)) for d in docs]
def compare(name,paths,checks):
 keys=list(checks)
 print(name,len(paths),sum(map(len,checks['ref'])),flush=True)
 for w in (1,):
  times=results[name][w]={k:[] for k in keys}
  for i in range(3):
   for key in keys[i:]+keys[:i]:
    t=perf_counter()
    docs=run(key,w,paths)
    delta=perf_counter()-t
    h=hashes(docs)
    if checks[key] is None:
     assert list(map(len,h))==list(map(len,checks['ref']))
     checks[key]=h
     Path('blood-original.json').write_text(json.dumps(h))
    assert h==checks[key],(key,[p.name for p,a,b in zip(paths,h,checks[key]) if a!=b])
    del docs
    times[key].append(delta)
    print(name,w,i,key,delta,flush=True)
    Path('extended19.json').write_text(json.dumps(results,indent=2))
  print(name,w,{k:median(v) for k,v in times.items()},flush=True)
if __name__=='__main__':
 results={'extended':{}}
 def load(n):return {r['file']:r['hashes'] for r in json.load(open(n+'-results.json'))['extended'] if 'hashes' in r}
 a,b=load('v18'),load('v19')
 rows=[r for r in map(json.loads,open('data/audit.jsonl')) if 'ref' in r and not r['old'] and 'Rust' in r and 'PDFBlood' in r and r['file'] in a and r['file'] in b]
 paths=[Path('data/inputs')/r['file'] for r in rows]
 compare('extended',paths,dict(v19=[b[p.name] for p in paths],v18=[a[p.name] for p in paths],PDFBlood=[r['PDFBlood'] for r in rows],ref=[r['ref'] for r in rows]))
