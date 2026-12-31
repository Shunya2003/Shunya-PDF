"""Generated ground-truth native toolkit integration tests, plus rendering adapter."""
import os,sys,tempfile,unittest,subprocess,json,shutil
from pathlib import Path
import pymupdf as m
from reportlab.pdfgen.canvas import Canvas
from PIL import Image
from reportlab.lib.utils import ImageReader
ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT))
TOOL=ROOT/'target/release/shunya_tool'
if not TOOL.exists():TOOL=ROOT/'bin/shunya_tool'
from shunya_render import render
def cli(*args,env=None,check=True):
    return subprocess.run([str(TOOL),*map(str,args)],capture_output=True,text=True,env=dict(os.environ,**(env or {})),check=check,timeout=30)
def texts(p):
    with m.open(p) as d:return [q.get_text().strip() for q in d]
class Toolkit(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.root=Path(self.tmp.name);self.source=self.root/'source.pdf'
        c=Canvas(str(self.source),pageCompression=0)
        for i in range(3):
            c.drawString(50,700,f'Page {i+1}');c.showPage()
        c.save()
    def tearDown(self):self.tmp.cleanup()
    def dest(self,name):return self.root/(name+'.pdf')
    def test_page_editing(self):
        p=self.dest('reorder');cli('pages',self.source,p,'3,1,2');self.assertEqual(texts(p),['Page 3','Page 1','Page 2'])
        p=self.dest('delete');cli('delete',self.source,p,'2');self.assertEqual(texts(p),['Page 1','Page 3'])
        p=self.dest('merge');cli('merge',p,self.source,self.source);self.assertEqual(texts(p),['Page 1','Page 2','Page 3']*2)
        d=self.root/'split';cli('split',p,d,2);self.assertEqual([texts(x) for x in sorted(d.glob('*.pdf'))],[['Page 1','Page 2'],['Page 3','Page 1'],['Page 2','Page 3']])
        p=self.dest('rotate');cli('rotate',self.source,p,90,'2');self.assertEqual(texts(p),texts(self.source))
        with m.open(p) as d:self.assertEqual([q.rotation for q in d],[0,90,0])
    def test_metadata_bookmarks_links(self):
        p=self.dest('meta');cli('metadata-set',self.source,p,'Title=Shunya résumé','Author=Test');self.assertEqual(json.loads(cli('metadata',p).stdout)['metadata']['Title'],'Shunya résumé')
        b=self.dest('bookmark');cli('bookmark-add',p,b,2,'Section two');self.assertEqual(json.loads(cli('bookmarks',b).stdout),[dict(title='Section two',depth=0,page=2)])
        q=self.dest('bookmark2');cli('bookmark-add',b,q,3,'Section three')
        with m.open(q) as d:self.assertEqual(d.get_toc(),[[1,'Section two',2],[1,'Section three',3]])
        r=self.dest('link');cli('link-add',q,r,1,'20,20,120,40','page:3');s=self.dest('link2');cli('link-add',r,s,2,'20,20,120,40','https://example.com')
        self.assertEqual(json.loads(cli('links',s).stdout),[dict(page=1,uri=None,target_page=3),dict(page=2,uri='https://example.com',target_page=None)])
        with m.open(s) as d:self.assertEqual(d[0].get_links()[0]['page'],2)
    def test_compress(self):
        p=self.dest('compressed');cli('compress',self.source,p)
        self.assertEqual(texts(p),texts(self.source))
        self.assertLess(p.stat().st_size,self.source.stat().st_size)
    def test_images(self):
        p=self.dest('images');c=Canvas(str(p));im=Image.new('RGB',(20,15),(17,25,240));c.drawImage(ImageReader(im),50,100,80,60);c.showPage();c.save()
        target=self.root/'export';cli('images',p,target)
        r=json.loads((target/'manifest.json').read_text());self.assertEqual(len(r),1)
        with Image.open(target/r[0]['file']) as i:self.assertEqual((i.size,i.convert('RGB').getpixel((4,4))),((20,15),(17,25,240)))
    def test_fill_flatten_text_checkbox(self):
        p=self.dest('form');c=Canvas(str(p));c.drawString(40,740,'Form')
        c.acroForm.textfield(name='Reference',x=40,y=650,width=160,height=25,value='Old')
        c.acroForm.checkbox(name='Agree',x=40,y=600,checked=False)
        c.showPage();c.save()
        f=self.dest('filled');cli('fill',p,f,'Reference=New value','Agree=Yes')
        field={x['name']:x['value'] for x in json.loads(cli('forms',f).stdout)}
        self.assertEqual(field,{'Reference':'New value','Agree':'Yes'})
        with m.open(f) as d:
            ws=list(d[0].widgets());self.assertEqual([x.field_value for x in ws],['New value','Yes'])
        q=self.dest('flat');cli('flatten',f,q)
        with m.open(q) as d:self.assertFalse(list(d[0].widgets()));self.assertIn('New value',d[0].get_text())
        self.assertEqual(json.loads(cli('forms',q).stdout),[])
        # Independent renderer: flattening should paint the same widget appearances.
        with m.open(f) as a,m.open(q) as b:
            pix1=a[0].get_pixmap();pix2=b[0].get_pixmap()
            self.assertEqual((pix1.width,pix1.height),(pix2.width,pix2.height))
            changed=sum(x!=y for x,y in zip(pix1.samples,pix2.samples))
            self.assertLess(changed/len(pix1.samples),0.005)

    def test_encryption(self):
        p=self.dest('encrypted');env=dict(SHUNYA_PDF_NEW_PASSWORD='test-only-user-pass',SHUNYA_PDF_OWNER_PASSWORD='test-only-owner-pass')
        cli('encrypt',self.source,p,env=env)
        with m.open(p) as d:
            self.assertTrue(d.needs_pass);self.assertEqual(d.authenticate('wrong'),0);self.assertGreater(d.authenticate(env['SHUNYA_PDF_NEW_PASSWORD']),0);self.assertEqual([q.get_text().strip() for q in d],texts(self.source))
        q=self.dest('decrypted')
        blocked=self.dest('blocked')
        self.assertNotEqual(cli('rotate',p,blocked,90,env={'SHUNYA_PDF_PASSWORD':env['SHUNYA_PDF_NEW_PASSWORD']},check=False).returncode,0)
        self.assertFalse(blocked.exists())
        self.assertNotEqual(cli('decrypt',p,q,env={'SHUNYA_PDF_PASSWORD':'wrong'},check=False).returncode,0);self.assertFalse(q.exists())
        cli('decrypt',p,q,env={'SHUNYA_PDF_PASSWORD':env['SHUNYA_PDF_NEW_PASSWORD']});self.assertEqual(texts(q),texts(self.source))
        with m.open(q) as d:self.assertFalse(d.needs_pass)
    def test_external_encryption_owner_password(self):
        p=self.dest('external')
        with m.open() as d:
            d.new_page().insert_text((30,50),'Authenticated test')
            d.save(p,encryption=m.PDF_ENCRYPT_AES_256,user_pw='fixture-user',owner_pw='fixture-owner')
        q=self.dest('clear');cli('decrypt',p,q,env={'SHUNYA_PDF_PASSWORD':'fixture-owner'})
        self.assertEqual(texts(q),['Authenticated test'])
    def test_radio_group(self):
        p=self.dest('radio');c=Canvas(str(p));c.drawString(40,740,'Choose')
        c.acroForm.radio(name='Choice',value='A',x=40,y=650,selected=True)
        c.acroForm.radio(name='Choice',value='B',x=40,y=600,selected=False)
        c.showPage();c.save()
        q=self.dest('selected');cli('fill',p,q,'Choice=B')
        fields=json.loads(cli('forms',q).stdout);self.assertEqual(fields[0]['value'],'B')
        r=self.dest('radioflat');cli('flatten',q,r)
        with m.open(r) as d:self.assertFalse(list(d[0].widgets()))
    def test_signed_document_guard(self):
        p=self.dest('signature-marker')
        with m.open(self.source) as d:
            x=d.get_new_xref();d.update_object(x,'<< /Type /Sig /ByteRange [0 1 2 3] >>')
            d.xref_set_key(d.pdf_catalog(),'Perms',f'<< /DocMDP {x} 0 R >>')
            d.save(p)
        q=self.dest('blocked-signature')
        self.assertNotEqual(cli('rotate',p,q,90,check=False).returncode,0)
        self.assertFalse(q.exists())
    def test_render_and_limits(self):
        out=self.root/'render';r=render(self.source,out,dpi=72,pages=[2]);self.assertEqual([x['page'] for x in r],[2])
        with Image.open(out/r[0]['file']) as im:self.assertEqual(im.size,(596,842))
        with self.assertRaises(ValueError):render(self.source,self.root/'limited',dpi=300,max_pixels=10)
        self.assertFalse((self.root/'limited').exists())
    def test_repair_and_no_clobber(self):
        old=self.source.read_bytes();p=self.dest('damaged');p.write_bytes(old.split(b'startxref')[0]+b'%%EOF\n')
        q=self.dest('repaired');cli('repair',p,q);self.assertEqual(texts(q),texts(self.source))
        self.assertNotEqual(cli('compress',self.source,self.source,check=False).returncode,0);self.assertEqual(self.source.read_bytes(),old)
        self.assertNotEqual(cli('pages',self.source,self.dest('dup'),'1,1',check=False).returncode,0)
if __name__=='__main__':unittest.main(verbosity=2)
