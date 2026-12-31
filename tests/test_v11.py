"""Independent generated geometry, table, form and streaming regression fixtures."""
import io, json, os, subprocess, sys, tempfile, unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import pymupdf as m
from reportlab.pdfgen.canvas import Canvas
from reportlab.lib.utils import ImageReader
from PIL import Image
import shunyapdf

ROOT=Path(__file__).resolve().parents[1]
EXE=ROOT/'target/release/shunya_engine'
if not EXE.exists(): EXE=ROOT/'bin/shunya_engine'
def cli(p,mode):
    env=os.environ.copy();env.pop('SHUNYA_FRAMED',None)
    return subprocess.run([str(EXE),mode,str(p)],env=env,capture_output=True,check=True).stdout
class StructuredTests(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(); self.root=Path(self.tmp.name)
    def tearDown(self): self.tmp.cleanup()
    def test_table_missing_cell_and_markdown_escaping(self):
        p=self.root/'table.pdf';c=Canvas(str(p))
        expected=[['Item','Qty','Price'],['A | B','1','12.50'],['Second','','22.00'],['Third','3','30.00']]
        c.setFont('Helvetica',12)
        for i,row in enumerate(expected):
            for x,t in zip([40,200,350],row):
                if t:c.drawString(x,700-i*20,t)
        c.drawString(40,580,'Invoice: TEST-01')
        c.showPage();c.save()
        result=json.loads(cli(p,'jsonl'))
        self.assertEqual(result['tables'][0]['rows'],expected)
        self.assertIn({'row':4,'label':'Invoice','value':'TEST-01'},result['key_values'])
        md=cli(p,'markdown').decode()
        self.assertIn(r'| A \| B | 1 | 12.50 |',md)
        self.assertIn('| Second |  | 22.00 |',md)
        with m.open(p) as d:self.assertEqual(result['text'],d[0].get_text())
        with shunyapdf.open(p,backend='structured') as d:self.assertEqual(json.loads(d[0].get_text()),result)
        self.assertEqual(list(shunyapdf.iter_structured(p)),[result])
    def test_images_and_blank_pages(self):
        p=self.root/'images.pdf';c=Canvas(str(p))
        im=Image.new('RGB',(12,12),'white')
        c.drawImage(ImageReader(im),10,10,50,50);c.showPage()
        c.showPage();c.drawString(20,30,'Native text');c.showPage();c.save()
        rows=list(shunyapdf.iter_structured(p,safe_read=False))
        self.assertEqual([r['page'] for r in rows],[1,2,3])
        self.assertEqual([r['has_text'] for r in rows],[False,False,True])
        self.assertEqual([r['image_draws'] for r in rows],[1,0,0])
    def test_widget_metadata(self):
        p=self.root/'widget.pdf';d=m.open();page=d.new_page()
        w=m.Widget();w.field_type=m.PDF_WIDGET_TYPE_TEXT;w.field_name='Reference';w.field_value='TEST';w.rect=m.Rect(30,100,160,130);page.add_widget(w)
        d.save(p);d.close()
        r=json.loads(cli(p,'jsonl'))
        self.assertEqual([(f['name'],f['type'],f['value']) for f in r['fields']],[('Reference','Tx','TEST')])
        self.assertEqual(r['fields'][0]['rect'],[30,100,160,130])
    def test_inverted_mediabox(self):
        p=self.root/'inverted.pdf';d=m.open();page=d.new_page(width=631,height=842)
        page.insert_text((400,500),'Visible');d.xref_set_key(page.xref,'MediaBox','[0 842 631 0]')
        d.xref_set_key(page.xref,'CropBox','[0 0 631 842]');d.save(p);d.close()
        r=json.loads(cli(p,'jsonl'));self.assertEqual(r['text'],'Visible\n');self.assertEqual(r['width'],631)
    def test_recovery_not_silent(self):
        p=self.root/'badstream.pdf';d=m.open();page=d.new_page()
        page.insert_text((40,80),'Already extracted')
        x=page.get_contents()[0]
        d.update_stream(x,d.xref_stream(x)+b'\n<j\n')
        d.new_page().insert_text((40,80),'Next intact page')
        d.save(p);d.close()
        with self.assertRaises(RuntimeError):list(shunyapdf.iter_structured(p))
        rows=list(shunyapdf.iter_structured(p,recover=True))
        self.assertEqual(rows[0]['error'],'hex')
        self.assertTrue(rows[0]['uncertain'])
        self.assertIn('Already extracted',rows[0]['text'])
        self.assertEqual(rows[1]['text'],'Next intact page\n')
        self.assertIsNone(rows[1]['error'])
if __name__=='__main__':unittest.main(verbosity=2)
