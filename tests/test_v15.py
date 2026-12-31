"""Independent form, navigation, native render, and split checks."""
from test_v14_toolkit import ROOT,cli,m,Canvas,Image,ImageReader,unittest,tempfile,Path,subprocess,json
class Release15(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.r=Path(self.tmp.name)
    def tearDown(self):self.tmp.cleanup()
    def test_nested_outlines_and_xmp(self):
        p=self.r/'source.pdf'
        with m.open() as d:
            for i in range(3): d.new_page().insert_text((30,50),f'Page {i+1}')
            d.set_toc([[1,'Parent',1],[2,'Child',2],[1,'Third',3]])
            d.set_metadata({'title':'First metadata'})
            d.set_page_labels([{'startpage':0,'prefix':'S-','style':'D','firstpagenum':3}])
            d.set_xml_metadata('<?xml version="1.0"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><test>retained</test></x:xmpmeta>')
            d[0].insert_link({'kind':m.LINK_GOTO,'from':m.Rect(10,60,80,80),'page':2})
            d.save(p)
        q=self.r/'merged.pdf';cli('merge',q,p,p)
        with m.open(q) as d:
            self.assertEqual(d.get_toc(),[[1,'Parent',1],[2,'Child',2],[1,'Third',3],[1,'Parent',4],[2,'Child',5],[1,'Third',6]])
            self.assertIn('retained',d.get_xml_metadata());self.assertEqual(d.metadata['title'],'First metadata')
            self.assertEqual(d[3].get_links()[0]['page'],5)
            self.assertEqual([p.get_label() for p in d],['S-3','S-4','S-5']*2)
        q=self.r/'subset.pdf';cli('pages',p,q,'3,1')
        with m.open(q) as d:
            self.assertEqual(d.get_toc(),[[1,'Parent',2],[1,'Third',1]])
            self.assertIn('retained',d.get_xml_metadata());self.assertEqual(d[1].get_links()[0]['page'],0)
            self.assertEqual([p.get_label() for p in d],['S-5','S-3'])
        q=self.r/'split';cli('split',p,q,2)
        with m.open(sorted(q.glob('*.pdf'))[0]) as d:self.assertEqual(d.get_toc(),[[1,'Parent',1],[2,'Child',2]])
    def test_named_destination_collisions(self):
        a=self.r/'named.pdf'
        with m.open() as d:
            for i in range(2):d.new_page().insert_text((30,40),str(i))
            d.set_toc([[1,'Named',2]])
            d[0].insert_link({'kind':m.LINK_GOTO,'from':m.Rect(10,60,80,80),'page':1})
            d.save(a)
        b=self.r/'named-patched.pdf'
        with m.open(a) as d:
            target=d.page_xref(1)
            d.xref_set_key(d.pdf_catalog(),'Names',f'<< /Dests << /Names [(target) [{target} 0 R /Fit]] >> >>')
            link=d[0].get_links()[0]['xref'];d.xref_set_key(link,'A','null');d.xref_set_key(link,'Dest','(target)')
            item=d.get_outline_xrefs()[0];d.xref_set_key(item,'A','null');d.xref_set_key(item,'Dest','(target)')
            d.save(b)
        c=self.r/'merged-named.pdf';cli('merge',c,b,b)
        with m.open(c) as d:
            self.assertEqual(d.get_toc(),[[1,'Named',2],[1,'Named',4]])
            self.assertEqual(d.xref_get_key(d[0].get_links()[0]['xref'],'Dest')[1].replace(' ',''),f'[{d.page_xref(1)}0R/Fit]')
            self.assertEqual(d.xref_get_key(d[2].get_links()[0]['xref'],'Dest')[1].replace(' ',''),f'[{d.page_xref(3)}0R/Fit]')
    def test_multiline_choice_comb(self):
        p=self.r/'form.pdf';c=Canvas(str(p));c.drawString(40,740,'Form')
        c.acroForm.textfield(name='Notes',x=40,y=600,width=200,height=100,value='Old',fieldFlags='multiline')
        c.acroForm.choice(name='Region',x=40,y=550,width=180,height=25,value='A',options=['A','B','C'])
        c.acroForm.listbox(name='Multiple',x=40,y=440,width=180,height=80,value=['A'],options=['A','B','C'],fieldFlags='multiSelect')
        c.acroForm.textfield(name='Code',x=40,y=400,width=200,height=25,value='123',maxlen=6,fieldFlags='comb')
        c.showPage();c.save()
        q=self.r/'filled.pdf';cli('fill',p,q,'Notes=First line\nSecond line with more words','Region=B','Multiple=A\nC','Code=ABC123')
        f={x['name']:x['value'] for x in json.loads(cli('forms',q).stdout)}
        self.assertEqual(f,{'Notes':'First line\nSecond line with more words','Region':'B','Multiple':'A\nC','Code':'ABC123'})
        z=self.r/'flat.pdf';cli('flatten',q,z)
        with m.open(z) as d:
            self.assertFalse(list(d[0].widgets()));self.assertIn('First line',d[0].get_text());self.assertIn('Second line',d[0].get_text())
        self.assertNotEqual(cli('fill',p,self.r/'invalid.pdf','Code=1234567',check=False).returncode,0)
        self.assertNotEqual(cli('fill',p,self.r/'invalid2.pdf','Region=Invalid',check=False).returncode,0)
    def test_split_image_subgraph(self):
        p=self.r/'image.pdf';c=Canvas(str(p))
        for i in range(4):
            c.drawString(50,700,str(i));c.drawImage(ImageReader(Image.new('RGB',(20,20),(i*40,100,200))),50,500,40,40);c.showPage()
        c.save();q=self.r/'split';cli('split',p,q,1)
        with m.open(p) as original:
            for i,f in enumerate(sorted(q.glob('*.pdf'))):
                with m.open(f) as d:
                    self.assertEqual(len(d),1);self.assertEqual(d[0].get_text(),original[i].get_text())
                    self.assertEqual(d[0].get_pixmap().samples,original[i].get_pixmap().samples)
    def test_native_render(self):
        exe=ROOT/'bin/shunya_render'
        if not exe.exists():self.skipTest('optional renderer not built')
        p=self.r/'render.pdf';c=Canvas(str(p),pagesize=(300,400));c.setFillColorRGB(1,0,0);c.rect(30,40,80,60,fill=1,stroke=0);c.setFillColorRGB(0,0,0);c.drawString(40,300,'Native text');c.showPage();c.save()
        q=self.r/'png';subprocess.run([str(exe),str(p),str(q),'72','1'],check=True,timeout=30)
        with Image.open(q/'page-0001.png') as im:
            self.assertEqual(im.size,(300,400));self.assertEqual(im.convert('RGB').getpixel((60,330)),(255,0,0))
            self.assertEqual(im.convert('RGB').getpixel((10,10)),(255,255,255))
            self.assertTrue(any(max(px)<100 for px in im.convert('RGB').crop((35,80,150,115)).getdata()))
        self.assertNotEqual(subprocess.run([str(exe),str(p),str(q),'72','1'],capture_output=True).returncode,0)
if __name__=='__main__':unittest.main(verbosity=2)
