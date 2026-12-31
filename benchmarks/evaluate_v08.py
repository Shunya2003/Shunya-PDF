"""Recheck frozen v0.7.0 development corpora. Linux only; isolate risky readers.
Run from the project root after obtaining hash-verified inputs.
"""
import argparse
import concurrent.futures as cf
import hashlib
import json
import os
from pathlib import Path
import resource
import struct
import subprocess
import sys
from collections import Counter

def digest(s):
    return hashlib.sha256(s.encode()).hexdigest()

def limits():
    resource.setrlimit(resource.RLIMIT_AS, (2 << 30, 2 << 30))
    resource.setrlimit(resource.RLIMIT_CPU, (45, 46))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))

def run(cmd, env=None):
    return subprocess.run(cmd, capture_output=True, timeout=60, env=env, preexec_fn=limits, check=True)

def native(exe, path):
    data = run([exe, 'text', str(path)], dict(os.environ, SHUNYA_FRAMED='1', RAYON_NUM_THREADS='1')).stdout
    count, = struct.unpack_from('<I', data)
    pos = 4
    if count > (len(data)-pos)//8:
        raise ValueError('invalid page count')
    pages = []
    for _ in range(count):
        n, = struct.unpack_from('<Q', data, pos)
        pos += 8
        if n > len(data)-pos:
            raise ValueError('truncated frame')
        pages.append(data[pos:pos+n].decode())
        pos += n
    if pos != len(data):
        raise ValueError('bad response length')
    return pages

def reference(path):
    # Separate process: even reference extraction of fuzz samples can crash.
    code = "import pymupdf as m,json,sys; m.TOOLS.mupdf_display_errors(False); d=m.open(sys.argv[1]); print(json.dumps([p.get_text() for p in d]))"
    return json.loads(run([sys.executable, '-c', code, str(path)]).stdout)

def evaluate(task):
    exe, path, refs, prev, expected_sha = task
    row = dict(file=path.name, pages=len(refs))
    if not path.exists():
        return dict(row, categories=['unavailable']*len(refs))
    if hashlib.sha256(path.read_bytes()).hexdigest() != expected_sha:
        return dict(row,categories=['unavailable']*len(refs), error='input SHA-256 mismatch')
    try:
        texts = native(exe,path)
        if len(texts)!=len(refs): raise ValueError('wrong page count')
        hashes = [digest(t) for t in texts]
    except (ValueError, UnicodeError, OSError, struct.error, subprocess.SubprocessError) as e:
        detail = getattr(e,'stderr',b'') or b''
        return dict(row, categories=['failure']*len(refs), error=(detail.decode(errors='replace') or str(e))[:200])
    cats = ['exact' if a == b else 'other' for a,b in zip(hashes,refs)]
    # When unchanged from the frozen v07 output, reuse its classification.
    old_hashes = prev.get('hashes',[])
    old_cats = prev.get('categories',[])
    to_classify = []
    for i,c in enumerate(cats):
        if c=='exact': continue
        if i<len(old_hashes) and hashes[i]==old_hashes[i]:
            cats[i]=old_cats[i]
        else:
            to_classify.append(i)
    if to_classify:
        try:
            ref = reference(path)
            if [digest(t) for t in ref] != refs:
                raise ValueError('reference drift')
            for i in to_classify:
                cats[i]='whitespace' if ''.join(ref[i].split())==''.join(texts[i].split()) else 'other'
        except (ValueError, OSError, subprocess.SubprocessError):
            for i in to_classify: cats[i]='unclassified'
    return dict(row, hashes=hashes, categories=cats)

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe',default='target/release/shunya_engine')
    parser.add_argument('--original',default='original-inputs')
    parser.add_argument('--extended',default='data/inputs')
    parser.add_argument('--workers',type=int,default=4)
    parser.add_argument('--output',default='v08-results.json')
    args=parser.parse_args()
    exe=str(Path(args.exe).resolve())
    prev={r['file']:r for r in map(json.loads,open('new-results.jsonl'))}
    old_original=json.load(open('original-result.json'))
    original=json.load(open('data/original.json'))['PyMuPDF']
    refs=[r for r in map(json.loads,open('data/audit.jsonl')) if 'ref' in r and not r['old']]
    orig_sha={n:h for h,_,n,_ in map(str.split,open('corpus.txt'))}
    ext_sha={d['file']:d['sha256'] for d in json.load(open('data/manifest.json')) if 'file' in d}
    tasks=[(exe,Path(args.original)/name,hashes,{'hashes':old_original[name], 'categories':['exact']*len(hashes)},orig_sha[name]) for name,hashes in original.items()]
    tasks += [(exe,Path(args.extended)/r['file'],r['ref'],prev[r['file']],ext_sha[r['file']]) for r in refs]
    with cf.ProcessPoolExecutor(args.workers) as pool:
        results=list(pool.map(evaluate,tasks))
    out={'original':results[:len(original)],'extended':results[len(original):]}
    Path(args.output).write_text(json.dumps(out))
    for key,rows in out.items():
        counts=Counter(c for r in rows for c in r['categories'])
        complete=sum(all(c=='exact' for c in r['categories']) for r in rows)
        print(key, dict(counts), 'complete',complete,'of',len(rows))
    reg=[(r['file'],i+1) for r in out['extended'] for i,c in enumerate(r['categories']) if c!='exact' and prev[r['file']]['categories'][i]=='exact']
    reg += [(r['file'],i+1) for r in out['original'] for i,c in enumerate(r['categories']) if c!='exact']
    print('Regressions from v07:',reg)
    if reg: sys.exit(1)

if __name__=='__main__': main()
