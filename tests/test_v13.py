"""Independent regression fixtures for staggered columns and partial text recovery."""
import json,tempfile,unittest,sys,subprocess
from pathlib import Path
from reportlab.pdfgen.canvas import Canvas
import pymupdf as m
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from test_v11 import cli
class LayoutRecovery(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(); self.root=Path(self.tmp.name)
    def tearDown(self): self.tmp.cleanup()
    def test_staggered_three_columns(self):
        p=self.root/'columns.pdf';c=Canvas(str(p),pagesize=(950,800));c.setFont('Helvetica',9)
        for i in range(5):
            for j in range(3):
                c.drawString(25+300*j,720-i*18-j*5,f'Column {j} line {i} has several words')
        c.showPage();c.save()
        j=json.loads(cli(p,'jsonl')); self.assertEqual(j['tables'],[])
        self.assertEqual(j['column_regions'][0]['columns'],3)
        md=cli(p,'markdown').decode()
        phrases=[f'Column {j} line {i} has several words' for j in range(3) for i in range(5)]
        self.assertEqual([md.index(x) for x in phrases],sorted(md.index(x) for x in phrases))
        for x in phrases:self.assertEqual(md.count(x),1)
    def test_staggered_four_columns(self):
        p=self.root/'four.pdf';c=Canvas(str(p),pagesize=(1250,800));c.setFont('Helvetica',9)
        phrases=[f'Band {j} line {i} has several words' for j in range(4) for i in range(4)]
        for i in range(4):
            for j in range(4):c.drawString(25+300*j,720-i*20-j*4,phrases[j*4+i])
        c.showPage();c.save()
        j=json.loads(cli(p,'jsonl'));self.assertEqual(j['column_regions'][0]['columns'],4)
        md=cli(p,'markdown').decode()
        self.assertEqual([md.index(x) for x in phrases],sorted(md.index(x) for x in phrases))
        self.assertTrue(all(md.count(x)==1 for x in phrases))
    def test_multiple_wrapped_cells(self):
        p=self.root/'wrap.pdf';c=Canvas(str(p));c.setFont('Helvetica',10)
        for y,row in [(720,['Item','Description','Price']),(690,['Item A','Description A','10']),(680,['extra item','extra description','']),(650,['Item B','Description B','20']),(620,['Item C','Description C','30'])]:
            for x,t in zip([40,205,350],row):
                if t:c.drawString(x,y,t)
        c.showPage();c.save()
        j=json.loads(cli(p,'jsonl'));self.assertEqual(j['tables'][0]['rows'][1],['Item A extra item','Description A extra description','10'])
        self.assertEqual(len(j['rows']),5)
    def test_spacious_table(self):
        p=self.root/'spacious.pdf';c=Canvas(str(p));c.setFont('Helvetica',10)
        expected=[['Item','Description','Price'],['A','Paper','10'],['B','Ink','20'],['C','Pen','30']]
        for i,row in enumerate(expected):
            for x,t in zip([40,205,365],row):c.drawString(x,735-i*38,t)
        c.showPage();c.save()
        self.assertEqual(json.loads(cli(p,'jsonl'))['tables'][0]['rows'],expected)
    def test_short_ruled_table_not_borderless(self):
        expected=[['Item','Qty','Price'],['Paper','2','10']]
        for ruled in (False,True):
            p=self.root/f'short-{ruled}.pdf';c=Canvas(str(p));c.setFont('Helvetica',10)
            for i,row in enumerate(expected):
                for x,t in zip([40,205,365],row):c.drawString(x,735-i*38,t)
            if ruled:
                for y in [750,712,674]:c.line(35,y,460,y)
                for x in [35,195,355,460]:c.line(x,750,x,674)
            c.showPage();c.save()
            j=json.loads(cli(p,'jsonl'))
            self.assertEqual([t['rows'] for t in j['tables']],[expected] if ruled else [])
    def test_missing_font_restarts_at_known_position(self):
        p=self.root/'font.pdf';d=m.open();page=d.new_page();page.insert_text((40,80),'Intact before')
        x=page.get_contents()[0];d.update_stream(x,d.xref_stream(x)+b'\nBT /MissingFont 11 Tf 1 0 0 1 40 700 Tm (unreadable) Tj /helv 11 Tf (position unknown) Tj 1 0 0 1 40 680 Tm (Intact after) Tj ET\n')
        d.save(p);d.close()
        with self.assertRaises(subprocess.CalledProcessError):cli(p,'jsonl')
        j=json.loads(cli(p,'jsonl-recover'))
        self.assertTrue(j['uncertain']);self.assertEqual(j['error'],'font dictionary')
        self.assertIn('Intact before',j['text']);self.assertIn('Intact after',j['text'])
        self.assertNotIn('unreadable',j['text']);self.assertNotIn('position unknown',j['text'])
    def test_corrupt_form_does_not_hide_later_parent_text(self):
        p=self.root/'form.pdf';c=Canvas(str(p));c.beginForm('Bad')
        c.drawString(20,50,'Form fragment');c.endForm()
        c.drawString(20,720,'Parent before');c.doForm('Bad');c.drawString(20,680,'Parent after');c.showPage();c.save()
        d=m.open(p);form=d[0].get_xobjects()[0][0];d.update_stream(form,d.xref_stream(form)+b'\n<j\n')
        q=self.root/'badform.pdf';d.save(q);d.close()
        with self.assertRaises(subprocess.CalledProcessError):cli(q,'jsonl')
        j=json.loads(cli(q,'jsonl-recover'))
        self.assertTrue(j['uncertain']);self.assertEqual(j['error'],'hex')
        self.assertIn('Parent before',j['text']);self.assertIn('Parent after',j['text'])
if __name__=='__main__':unittest.main(verbosity=2)
