from test_v14_toolkit import m,cli,unittest,tempfile,Path

class DictionaryRoundTrip(unittest.TestCase):
    def test_escaped_name_and_stream(self):
        with tempfile.TemporaryDirectory() as td:
            src,out=[Path(td)/x for x in ('a.pdf','b.pdf')]
            with m.open() as d:
                p=d.new_page()
                p.insert_text((20,50),'stream test')
                d.xref_set_key(p.xref,'Custom','/A#20B#23C#2FD')
                d.save(src,deflate=True)
            with m.open(src) as d:
                key=d.xref_get_key(d[0].xref,'Custom')
                stream=d[0].read_contents()
            cli('rotate',src,out,'90')
            with m.open(out) as d:
                self.assertEqual(key,d.xref_get_key(d[0].xref,'Custom'))
                self.assertEqual(stream,d[0].read_contents())
                self.assertEqual(d[0].rotation,90)
