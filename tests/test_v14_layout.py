"""Independent geometry fixtures for rotated and merged ruled cells."""
import json,tempfile,unittest,sys,subprocess
import pymupdf as m
from pathlib import Path
from reportlab.pdfgen.canvas import Canvas
from test_v11 import cli
class ComplexLayout(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.root=Path(self.tmp.name)
    def tearDown(self):self.tmp.cleanup()
    def make(self,rotation=0):
        p=self.root/f'table-{rotation}.pdf';c=Canvas(str(p),pagesize=(650,800));c.setFont('Helvetica',10)
        if rotation:c.translate(470,100);c.rotate(rotation)
        # Outer edges and true incomplete separators: top two columns merged,
        # first column of the two lower rows merged vertically.
        x=[40,140,240,340];y=[350,320,290,260]
        for a in (x[0],x[3]):c.line(a,y[0],a,y[3])
        c.line(x[2],y[0],x[2],y[3]);c.line(x[1],y[1],x[1],y[3])
        for a in (y[0],y[1],y[3]):c.line(x[0],a,x[3],a)
        c.line(x[1],y[2],x[3],y[2])
        for xx,yy,t in [(50,332,'Merged heading'),(250,332,'Price'),(50,302,'Group A'),(150,302,'Paper'),(250,302,'10'),(150,272,'Ink'),(250,272,'20')]:c.drawString(xx,yy,t)
        c.showPage();c.save();return p
    def check(self,p):
        j=json.loads(cli(p,'jsonl'))
        self.assertEqual(j['tables'][0]['rows'],[['Merged heading','','Price'],['Group A','Paper','10'],['','Ink','20']])
        self.assertEqual(j['tables'][0]['spans'],[{'row':0,'column':0,'row_span':1,'column_span':2},{'row':1,'column':0,'row_span':2,'column_span':1}])
        for t in ('Merged heading','Price','Group A','Paper','10','Ink','20'):self.assertEqual(cli(p,'markdown').decode().count(t),1)
        return j
    def test_merged_grid(self):self.assertEqual(self.check(self.make())['layout_rotation'],0)
    def test_rotated_grid(self):self.assertIn(self.check(self.make(90))['layout_rotation'],(90,270))
    def test_corrupted_text_operands(self):
        p=self.root/'bad.pdf';d=m.open();page=d.new_page();page.insert_text((40,80),'Before')
        x=page.get_contents()[0]
        d.update_stream(x,d.xref_stream(x)+b'\nBT /helv 11 Tf 1 0 0 1 40 700 Tm [(bad) 0..2] TJ 1 0 0 1 40 680 Tm (After number) Tj <GG> Tj 1 0 0 1 40 660 Tm (After hex) Tj ET\n')
        d.save(p);d.close()
        with self.assertRaises(subprocess.CalledProcessError):cli(p,'jsonl')
        j=json.loads(cli(p,'jsonl-recover'))
        self.assertTrue(j['uncertain']);self.assertEqual(j['error'],'number')
        self.assertIn('Before',j['text']);self.assertIn('After number',j['text']);self.assertIn('After hex',j['text'])
        self.assertNotIn('bad',j['text'])
if __name__=='__main__':unittest.main(verbosity=2)
