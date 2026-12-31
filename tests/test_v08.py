"""Generated fixtures: no downloaded corpus is required. Run from the project root."""
import struct
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import pymupdf as fitz
import shunya
import shunyapdf

class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
    def tearDown(self):
        self.tmp.cleanup()
    def save(self, document, name='fixture.pdf', **kwargs):
        path = self.root/name
        with document:
            document.save(path, **kwargs)
        return path
    def assert_parity(self, path):
        with fitz.open(path) as doc:
            ref = [p.get_text() for p in doc]
        self.assertEqual(shunya.extract([path]), [ref])
        self.assertEqual(shunyapdf.extract([path], backend='native'), [ref])
        return ref
    def test_core_font_widths_and_blank_page(self):
        doc=fitz.open()
        page=doc.new_page()
        page.insert_text((35,70),'WWWW',fontname='helv',fontsize=12)
        page.insert_text((35+fitz.get_text_length('WWWW',fontname='helv',fontsize=12)+4,70),'next',fontname='helv',fontsize=12)
        doc.new_page()
        ref=self.assert_parity(self.save(doc))
        self.assertEqual(ref[1],'')
        self.assertIn('WWWW next', ref[0])
    def test_selected_widget_appearance(self):
        doc=fitz.open()
        page=doc.new_page()
        page.insert_text((20,40),'Choice')
        widget=fitz.Widget()
        widget.field_name='checkbox'
        widget.field_type=fitz.PDF_WIDGET_TYPE_CHECKBOX
        widget.rect=fitz.Rect(40,55,66,81)
        widget.field_value=True
        page.add_widget(widget)
        ref=self.assert_parity(self.save(doc))
        self.assertEqual(ref[0], 'Choice\n3\n')
    def test_annotation_with_rotation(self):
        doc=fitz.open()
        page=doc.new_page()
        page.insert_text((20,40),'Body')
        page.add_freetext_annot(fitz.Rect(80,60,160,180),'Note',fontsize=12,rotate=90)
        ref=self.assert_parity(self.save(doc))
        self.assertIn('Note', ref[0])
    def test_legacy_empty_password(self):
        doc=fitz.open()
        doc.new_page().insert_text((35,70),'Authenticated text')
        path=self.save(doc,encryption=fitz.PDF_ENCRYPT_RC4_40,owner_pw='owner-test',user_pw='')
        self.assertEqual(self.assert_parity(path),['Authenticated text\n'])
    def test_password_required(self):
        doc=fitz.open()
        doc.new_page().insert_text((35,70),'Restricted text')
        path=self.save(doc,encryption=fitz.PDF_ENCRYPT_RC4_40,owner_pw='owner-test',user_pw='user-test')
        with fitz.open(path) as d:
            self.assertTrue(d.needs_pass)
        with self.assertRaisesRegex(RuntimeError, 'password required'):
            shunya.extract([path])
        with self.assertRaisesRegex(RuntimeError, 'password required'):
            shunyapdf.extract([path], backend='native')
    def test_frames_and_empty_batch(self):
        self.assertEqual(shunya.extract([]),[])
        self.assertEqual(shunya._decode_frames(struct.pack('<IQQ',2,0,0),1),[['','']])
        for data in [b'', struct.pack('<I',0xffffffff), struct.pack('<IQ',1,100),struct.pack('<I',0)+b'extra']:
            with self.assertRaises(ValueError):
                shunya._decode_frames(data,1)

if __name__=='__main__':unittest.main(verbosity=2)
