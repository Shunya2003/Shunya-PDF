from pathlib import Path
import json, statistics, html, csv
def load(name):
    return json.loads(Path(name+'.json').read_text())
def esc(s):
    return html.escape(str(s))
def table(headers,rows):
    return '<div><table><thead><tr>'+''.join(f'<th>{esc(v)}</th>' for v in headers)+'</tr></thead><tbody>'+''.join('<tr>'+''.join(f'<td>{esc(v)}</td>' for v in row)+'</tr>' for row in rows)+'</tbody></table></div>'
def seconds(row):
    if not row:return '—'
    if any('signed PDF' in x for x in row.get('errors',[])):return 'Signature guard'
    t=row['seconds']
    if len(t)<3 or not all(row.get('valid',[True])):return 'Failed'
    return f'{statistics.median(t):.3f}'
def row(name,d):
    return [name]+[seconds(next((d[n] for n in keys if n in d),None)) for keys in [('ShunyaPDF 0.19','v19','ShunyaPDF'),('ShunyaPDF 0.18','v18','ShunyaPDF v18'),('PDFBlood 0.2.1','PDFBlood'),('PyMuPDF','ref')]]
headers=['Workload · seconds','v0.19','v0.18','PDFBlood','PyMuPDF']
b=load('bench19')
ext={k:dict(seconds=v) for k,v in load('extended19')['extended']['1'].items()}
md=load('md19')
paired=load('paired-final19')
out="""<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content="width=device-width,initial-scale=1"><title>ShunyaPDF 0.19.0 · Benchmark</title>
<style>
body{margin:auto;max-width:920px;padding:5vw;font:16px/1.55 system-ui;color:#203448;background:#f7f9fb}
header{color:#006856;font-weight:700;letter-spacing:.12em;font-size:13px}
h1{font-size:clamp(32px,5vw,56px);line-height:1.06;letter-spacing:-.04em;margin:20px 0}
h2{margin:38px 0 10px}div{overflow:auto}table{white-space:nowrap;border-collapse:collapse;width:100%;background:white;font-variant-numeric:tabular-nums}
th,td{padding:10px 14px;border-bottom:1px solid #dbe2e8;text-align:right}th{background:#19354c;color:white;font-size:14px}
td:nth-child(2){color:#006856;font-weight:bold;background:#e5f5f0}td:first-child,th:first-child{text-align:left}summary{cursor:pointer;font-weight:bold;margin:18px 0}small{color:#475f70}
</style><header>SHUNYAPDF / 0.19.0 &nbsp; · &nbsp; NATIVE RUST</header>
"""
from collections import Counter
counts=Counter(c for r in load('v19-results')['extended'] for c in r['categories'])
n=counts['exact']
miss=3707-n
out+=f"""<h1>{364+n:,} of 4,071 pages match exactly</h1>
<p>{n-3687} additional page matches PyMuPDF 1.26.6 byte for byte, including whitespace. All previously exact pages stayed exact. The {miss} misses include {counts['whitespace']} whitespace differences, {counts['other']} other text differences and {counts['failure']} pages in seven rejected files.</p>"""
out+=table(['Development set','v0.19','v0.18','Total','Exact rate'],[['Original',364,364,364,'100%'],['Extended',f'{n:,}','3,687','3,707',f'{n/3707:.2%}']])
compare=[]
trials=[]
for label,path in [('Original¹','widgetfree19-original'),('Extended','editing19-extended')]:
    for op,d in load(path).items():
        keys=['ShunyaPDF','ShunyaPDF v18','PDFBlood']
        assert all(len(d[k]['seconds'])==3 and d[k]['valid']==[True]*3 for k in keys)
        x,y,z=[statistics.median(d[k]['seconds'])*1000 for k in keys]
        compare.append([label+' · '+op,round(x),round(y),round(z),f'{100*(x/y-1):+.1f}%', 'ShunyaPDF' if x<z else 'PDFBlood'])
        for name,k in zip(['v0.19','v0.18','PDFBlood'],keys):
            trials.append([label+' · '+op,name,*[f'{t*1000:.1f}' for t in d[k]['seconds']],f"{statistics.median(d[k]['rssMiB']):.1f}"])
wins=sum(r[-1]=='ShunyaPDF' for r in compare)
out+=f'<h2>Editing speed on real pages</h2><p>ShunyaPDF recorded the lower median in {wins} of six comparisons against PDFBlood. Each row uses 300 pages. These are three-round measurements. Negative percentages indicate less time than v0.18. See the separate six-round comparison below for timing variability.</p>'
out+=table(['Median · ms','v0.19','v0.18','PDFBlood','Time change','Faster engine'],compare)
out+='<p>¹ The original test copies exclude interactive widgets. The signature guard rejected the fixture containing signatures. The inputs stayed unchanged.</p>'
out+='<details><summary>View each editing trial and peak memory</summary>'+table(['Workload','Engine','Run 1 · ms','Run 2 · ms','Run 3 · ms','Median peak MiB'],trials)+'</details>'
repeats=[]
runs=[]
for label,key in [('Original¹','original'),('Extended','extended')]:
    for action,engines in load('repeat19-'+key).items():
        times=[]
        cpus=[]
        for engine in ['ShunyaPDF','ShunyaPDF v18','PDFBlood']:
            data=engines[engine]
            assert data['valid']==[True]*6 and len(data['cpuSeconds'])==6
            times.append(statistics.median(data['seconds'])*1000)
            cpus.append(statistics.median(data['cpuSeconds'])*1000)
            runs.append([label+' · '+action,engine,*[round(v*1000) for v in data['seconds']]])
        repeats.append([label+' · '+action,*[round(v) for v in times+cpus]])
out+='<h2>Six-round editing check</h2><p>A separate comparison runs each engine in all six possible orders. Elapsed time includes startup, I/O and scheduling delays. CPU time adds the user and system time consumed by the process. All values are medians in milliseconds.</p>'
out+='<p>In six rounds v0.19 had lower medians than v0.18 on all six workloads and led PDFBlood in four. Extended merge and rotation beat PDFBlood in both experiments. The original merge and extended split rankings changed between experiments.</p>'
out+=table(['Workload','0.19 elapsed' ,'0.18 elapsed','Blood elapsed','0.19 CPU','0.18 CPU','Blood CPU'],repeats)
out+='<details><summary>All six elapsed times in milliseconds</summary>'+table(['Workload','Engine','1','2','3','4','5','6'],runs)+'</details>'
out+='<h2>Text and Markdown</h2><p>Median elapsed seconds over three rotated rounds. Lower is faster. The original 17 files were merged for timing. The extended timing subset contains 349 files readable by all engines. Accuracy above includes all files.</p>'
out+=table(headers,[row('Original text · 364',b['text']),row('Extended text · 3,490',ext),row('Original Markdown · 364',b['markdown']),row('Extended Markdown · 3,490',md)])
out+='<p>Single worker on Linux x86-64. PDFBlood 0.2.1 and ShunyaPDF use command-line tools. PyMuPDF runs in a new process on the original set and in process on the extended set. Markdown formats differ. A dash means unmeasured.</p>'
out+='<h2>Version comparison</h2><p>Six additional alternating rounds on the merged original set. Text and Markdown outputs had identical hashes between versions. Timing varies on this shared host, so the runs cannot establish a guarantee of unchanged speed.</p>'
out+='<p>Original Markdown and extended text took longer than in v0.18. Both were faster than PDFBlood in the three-round comparison.</p>'
out+=table(headers[:3],[row(k.title(),v)[:3] for k,v in paired.items()])
out+='<h2>Editing validation and additional runs</h2><p>Each workload uses three 100-page inputs. Original uses the first 300 pages. Extended uses 100 pages from each of the three longest documents in the timing subset. Generated uses ReportLab fixtures. Inputs were repackaged before timing. The signature guard refused editing of the original fixture. A second fixture excludes interactive widgets from the copies.</p>'
rows=[]
for name,file in [('Original','editing19-original'),('Original without widgets','widgetfree19-original'),('Extended','editing19-extended'),('Generated','toolkit-bench19')]:
    for op,d in load(file).items():rows.append(row(name+' · '+op,d)[:4])
out+=table(headers[:4],rows)
out+='<p>Successful edits passed text and page order checks, plus split counts or rotation where applicable. Failed means incomplete runs or a validation failure. Visual fidelity and metadata were outside this comparison.</p>'
out+=f'<details><summary>All {miss} unresolved pages</summary>'+table(['File','Page','Difference'],[r[1:4] for r in list(csv.reader(open('remaining19.csv')))[1:]])+'</details>'
out+='<small>See the release archive for raw measurements, comparison scripts and input manifests. These are development datasets. OCR and rendering were excluded.</small></html>'
Path('Benchmark-0.19.0.html').write_text(out)
