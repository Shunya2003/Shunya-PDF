"""Independent fixtures for wrapped table cells, columns, and source safety."""
import json,tempfile,unittest,sys,subprocess
from pathlib import Path
from reportlab.pdfgen.canvas import Canvas
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from test_v11 import cli
class LayoutV12(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.root=Path(self.tmp.name)
    def tearDown(self):self.tmp.cleanup()
    def test_two_prose_columns(self):
        p=self.root/'columns.pdf';c=Canvas(str(p),pagesize=(650,800));c.setFont('Helvetica',9)
        for i in range(5):
            c.drawString(25,720-i*16,f'Left paragraph row {i} contains several words')
            c.drawString(340,720-i*16,f'Right paragraph row {i} contains several words')
        c.showPage();c.save()
        j=json.loads(cli(p,'jsonl'))
        self.assertEqual(j['column_regions'],[{'start_row':0,'end_row_exclusive':5,'columns':2,'reading_order':'column-major'}])
        self.assertEqual(j['tables'],[])
        md=cli(p,'markdown').decode()
        self.assertLess(md.index('Left paragraph row 4'),md.index('Right paragraph row 0'))
        self.assertEqual(sum(md.count(f'Left paragraph row {i}') for i in range(5)),5)
        self.assertEqual(sum(md.count(f'Right paragraph row {i}') for i in range(5)),5)
    def test_wrapped_cell(self):
        p=self.root/'wrap.pdf';c=Canvas(str(p));c.setFont('Helvetica',10)
        rows=[(720,['Item','Qty','Price']),(690,['Long description','2','10.00']),(680,['continued line','','']),(650,['Other','1','11.00']),(620,['Last','3','12.00'])]
        for y,row in rows:
            for x,t in zip([40,205,350],row):
                if t:c.drawString(x,y,t)
        c.showPage();c.save()
        j=json.loads(cli(p,'jsonl'))
        self.assertEqual(j['tables'][0]['rows'],[['Item','Qty','Price'],['Long description continued line','2','10.00'],['Other','1','11.00'],['Last','3','12.00']])
        self.assertEqual(len(j['rows']),5)
        self.assertEqual(cli(p,'markdown').decode().count('continued line'),1)
if __name__=='__main__':unittest.main(verbosity=2)
