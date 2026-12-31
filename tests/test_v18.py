from test_v14_toolkit import m,cli,unittest,tempfile,Path
import shunya

class Native18(unittest.TestCase):
    def setUp(self):
        t=tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.src=Path(t.name)/'source.pdf'

    def test_empty_clipping_path(self):
        with m.open() as d:
            p=d.new_page()
            p.insert_text((30,50),'Hidden')
            x=p.get_contents()[0]
            d.update_stream(x,b'q 0 0 m 400 0 l h W n '+d.xref_stream(x)+b' Q')
            p.insert_text((60,90),'Visible')
            d.save(self.src)
        for mode in ['text','markdown']:
            self.assertEqual(shunya.extract([self.src],mode)[0][0].strip(),'Visible')

    def field(self,flags):
        with m.open() as d:
            p=d.new_page()
            w=m.Widget()
            w.field_name='entry'
            w.field_type=m.PDF_WIDGET_TYPE_TEXT
            w.field_value='Sample'
            w.field_flags=flags
            w.rect=m.Rect(20,20,200,60)
            p.add_widget(w)
            d.xref_set_key(next(p.widgets()).xref,'AP','null')
            d.save(self.src,clean=True,garbage=4)
        return shunya.extract([self.src])[0][0]

    def test_missing_appearance(self):
        self.assertEqual(self.field(0),'Sample\n')

    def test_missing_password_appearance(self):
        self.assertEqual(self.field(8192),'')

    def test_seek_and_roundtrip(self):
        out=self.src.with_name('rotated.pdf')
        with m.open() as d:
            for i in range(10):
                p=d.new_page()
                p.insert_text((30,50),f'Page {i}')
                d.xref_set_key(p.xref,'Blob','<00abff28915c29>')
                d.xref_set_key(p.xref,'Num','-4.25')
                d.xref_set_key(p.xref,'Note',r'(A\(B\\C\rD)')
            d.save(self.src,deflate=True)
        cli('rotate',self.src,out,'90')
        with m.open(self.src) as a,m.open(out) as b:
            self.assertEqual(len(b),10)
            for x,y in zip(a,b):
                self.assertEqual(x.read_contents(),y.read_contents())
                for k in ('Blob','Num','Note'):
                    self.assertEqual(a.xref_get_key(x.xref,k),b.xref_get_key(y.xref,k))

    def test_extra_operand_before_tj(self):
        with m.open() as d:
            p=d.new_page()
            p.insert_text((20,50),'Initial')
            x=p.get_contents()[0]
            d.update_stream(x,b'BT /helv 12 Tf 20 650 Td (extra) (kept) Tj ET')
            d.save(self.src)
        self.assertEqual(shunya.extract([self.src])[0][0],'kept\n')

    def test_large_indirect_stream(self):
        out=self.src.with_name('indirect.pdf')
        with m.open() as d:
            for i in range(4):
                p=d.new_page()
                p.insert_text((40,40),f'Page {i}')
                x=p.get_contents()[0]
                payload=b'%padding\n'*2000+d.xref_stream(x)
                d.update_stream(x,payload,compress=False)
                length=d.get_new_xref()
                d.update_object(length,str(len(payload)))
                d.xref_set_key(x,'Length',f'{length} 0 R')
            d.save(self.src)
        cli('rotate',self.src,out,'90')
        with m.open(self.src) as a,m.open(out) as b:
            self.assertEqual(len(b),4)
            self.assertEqual([p.read_contents() for p in a],[p.read_contents() for p in b])
