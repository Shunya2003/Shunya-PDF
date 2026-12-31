"""Verify frozen v18 -> v19 parity and emit a machine-readable unresolved ledger."""
import json,csv,collections
from pathlib import Path
a=json.load(open('v18-results.json'));b=json.load(open('v19-results.json'))
remaining=[]; improved=[]; regressed=[]
for k in a:
    assert len(a[k])==len(b[k])
    for x,y in zip(a[k],b[k]):
        assert x['file']==y['file'] and x['pages']==y['pages']
        assert len(x['categories'])==len(y['categories'])==x['pages']
        for i,(u,v) in enumerate(zip(x['categories'],y['categories']),1):
            if u=='exact' and v!='exact':regressed.append((k,x['file'],i,v))
            if u!='exact' and v=='exact':improved.append((k,x['file'],i,u))
            if v!='exact':remaining.append((k,x['file'],i,v,' '.join(y.get('error','').split())))
assert not regressed,regressed
with open('remaining19.csv','w') as f:
    w=csv.writer(f);w.writerow(['set','file','page','category','document_error']);w.writerows(remaining)
print('New exact pages:',len(improved));print('Remaining:',len(remaining),dict(collections.Counter(r[3] for r in remaining)))
