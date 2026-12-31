from test_v14_toolkit import m,cli,unittest,tempfile,Path
class PageEdit19(unittest.TestCase):
    def setUp(self):
        d=tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.root=Path(d.name)
        self.src=self.make('a')

    def make(self,key):
        src=self.root/(key+'.pdf')
        with m.open() as d:
            for i in range(3):
                p=d.new_page()
                p.insert_text((40,40),f'{key}-{i}')
                x=p.get_contents()[0]
                d.update_stream(x,b'% large encoded payload\n'*4096+d.xref_stream(x),compress=False)
            d.save(src)
        return src

    def payloads(self,path):
        with m.open(path) as d:
            return [(p.get_text(),d.xref_stream_raw(p.get_contents()[0])) for p in d]

    def test_incremental_rotation_and_reopen(self):
        out=self.root/'first.pdf'
        cli('rotate',self.src,out,'90','2')
        self.assertTrue(out.read_bytes().startswith(self.src.read_bytes()))
        self.assertEqual(self.payloads(self.src),self.payloads(out))
        second=self.root/'second.pdf'
        cli('rotate',out,second,'-90','1-2')
        with m.open(second) as d:
            self.assertFalse(d.is_repaired)
            self.assertEqual([p.rotation for p in d],[270,0,0])
        self.assertEqual(self.payloads(self.src),self.payloads(second))

    def test_full_rewrite(self):
        out=self.root/'rewrite.pdf'
        cli('rotate',self.src,out,'90',env={'SHUNYA_FULL_REWRITE':'1'})
        self.assertFalse(out.read_bytes().startswith(self.src.read_bytes()))
        self.assertEqual(self.payloads(self.src),self.payloads(out))

    def test_merge_split_payloads(self):
        other=self.make('b')
        merged=self.root/'merged.pdf'
        expected=self.payloads(self.src)+self.payloads(other)
        cli('merge',merged,self.src,other)
        self.assertEqual(self.payloads(merged),expected)
        folder=self.root/'parts'
        cli('split',merged,folder,'2')
        actual=[row for f in sorted(folder.glob('*.pdf')) for row in self.payloads(f)]
        self.assertEqual(actual,expected)

    def test_xref_stream_rotation(self):
        path=self.root/'stream.pdf'
        with m.open(self.src) as d:d.save(path,use_objstms=1)
        out=self.root/'rotated.pdf'
        cli('rotate',path,out,'180')
        self.assertEqual(self.payloads(path),self.payloads(out))
        with m.open(out) as d:
            self.assertFalse(d.is_repaired)
            self.assertTrue(all(p.rotation==180 for p in d))

    def test_links_retain_only_in_part_targets(self):
        linked=self.root/'linked.pdf'
        with m.open(self.src) as d:
            p=d[0]
            for page in [1,2]:
                p.insert_link({"kind":m.LINK_GOTO,"from":m.Rect(0,page*15,40,page*15+10),"page":page,"to":m.Point(0,0)})
            p.insert_link({'kind':m.LINK_URI,'from':m.Rect(0,60,40,70),'uri':'https://example.org/'})
            d.save(linked)
        folder=self.root/'links'
        cli('split',linked,folder,'2')
        with m.open(sorted(folder.glob('*.pdf'))[0]) as d:
            links=d[0].get_links()
            self.assertEqual([x['page'] for x in links if x['kind']==m.LINK_GOTO],[1])
            self.assertEqual([x['uri'] for x in links if x['kind']==m.LINK_URI],['https://example.org/'])
