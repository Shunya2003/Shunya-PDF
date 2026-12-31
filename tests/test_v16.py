"""End-to-end validation with a reader independent of the toolkit."""
from test_v14_toolkit import m,cli,unittest,tempfile,Path
class AttachmentMerge(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=Path(tmp.name)
    def source(self,n,items):
        p=self.root/f'{n}.pdf'
        with m.open() as d:
            d.new_page().insert_text((40,40),f'Page {n}')
            for key,value in items:
                d.embfile_add(key,value,filename='original.bin',desc='Description')
            d.save(p,deflate=True)
        return p
    def test_collision(self):
        a=self.source(1,[('data',b'abc'),('data (2)',b'xyz')])
        b=self.source(2,[('data',bytes(range(256)))])
        out=self.root/'out.pdf'
        cli('merge',out,a,b)
        with m.open(out) as d:
            self.assertEqual({k:d.embfile_get(k) for k in d.embfile_names()},
              {'data':b'abc','data (2)':b'xyz','data (3)':bytes(range(256))})
            self.assertEqual(d.embfile_info('data (3)')['filename'],'original.bin')
            self.assertEqual([p.get_text().strip() for p in d],['Page 1','Page 2'])
    def test_tree(self):
        a=self.source(1,[('nested',b'payload')])
        with m.open(a) as d:
            x=d.pdf_catalog()
            typ,v=d.xref_get_key(x,'Names/EmbeddedFiles')
            child=d.get_new_xref();d.update_object(child,v)
            d.xref_set_key(x,'Names/EmbeddedFiles',f'<</Kids [{child} 0 R]>>')
            d.save(self.root/'nested.pdf')
        out=self.root/'out.pdf'
        cli('merge',out,self.root/'nested.pdf',self.source(2,[]))
        with m.open(out) as d:self.assertEqual(d.embfile_get('nested'),b'payload')
    def test_cycle(self):
        a=self.source(1,[])
        with m.open(a) as d:
            x=d.get_new_xref();d.update_object(x,f'<</Kids [{x} 0 R]>>')
            d.xref_set_key(d.pdf_catalog(),'Names',f'<</EmbeddedFiles {x} 0 R>>')
            d.save(self.root/'cycle.pdf')
        out=self.root/'out.pdf'
        r=cli('merge',out,self.root/'cycle.pdf',a,check=False)
        self.assertNotEqual(r.returncode,0)
        self.assertFalse(out.exists())
    def test_marked_prefix(self):
        import shunya
        p=self.root/'marked.pdf'
        with m.open() as d:
            for op in ['(X ) Tj','[(X) 15 ( )] TJ']:
                page=d.new_page()
                page.insert_text((40,50),'Prior')
                x=page.get_contents()[0]
                d.update_stream(x,d.xref_stream(x)+(
                    ' BT /helv 12 Tf 40 700 Td /Lbl << /ActualText (Label X ) >> BDC '+op+' EMC ET').encode())
            d.save(p)
        self.assertEqual(shunya.extract([p])[0],['PriorLabel \nX \n']*2)
if __name__=='__main__':unittest.main()
