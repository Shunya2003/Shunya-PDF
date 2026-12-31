"""Download public inputs into inputs/ and verify the exact snapshot. Run on Linux."""
from pathlib import Path
import json,hashlib,zipfile,subprocess,tempfile,shutil
repos={'jsvine':'jsvine/pdfplumber/af4c1b149d736e876197c345a6b0378d17b3d189','pdfminer':'pdfminer/pdfminer.six/0bd92531dde2a51931503ddfacf26d8c529c0b63','py-pdf':'py-pdf/sample-files/ef81aaf7595f8662f063375a9cd5cb6671ffb295','pymupdf':'pymupdf/PyMuPDF/cd8be6339b0ae51cb83c128098bcb15de0ac4f5e'}
dest=Path('inputs');dest.mkdir(exist_ok=True)
def fetch(url,path):
 subprocess.run(['curl','-fsSL','--retry','2',url,'-o',str(path)],check=True)
with tempfile.TemporaryDirectory() as temp:
 archives={}
 for d in json.load(open('manifest.json')):
  if 'file' not in d:continue
  path=dest/d['file']
  if not path.exists():
   src=d['source']
   if src.startswith('https://'):fetch(src,path)
   else:
    name,_,entry=src.split('/',2)
    if name not in archives:
     repo,rev=repos[name].rsplit('/',1)
     z=Path(temp)/name
     fetch(f'https://codeload.github.com/{repo}/zip/{rev}',z)
     archives[name]=zipfile.ZipFile(z)
    archive=archives[name]
    path.write_bytes(archive.read(archive.namelist()[0].split('/')[0]+'/'+entry))
  if hashlib.sha256(path.read_bytes()).hexdigest()!=d['sha256']:raise ValueError(path)
