"""Optional bounded page rendering adapter; PDFium is not linked into ShunyaPDF."""
import argparse, json, math, os, shutil, tempfile
from pathlib import Path

def render(input_pdf, output_dir, dpi=150, pages=None, max_pixels=40_000_000):
    import pypdfium2 as pdfium
    target = Path(output_dir)
    if target.exists():
        raise FileExistsError(target)
    if not 36 <= dpi <= 600 or max_pixels <= 0:
        raise ValueError("DPI must be 36–600 and pixel limit positive")
    temp = Path(tempfile.mkdtemp(prefix=".shunya-render-",dir=target.parent))
    try:
        records = []
        with pdfium.PdfDocument(str(input_pdf),password=os.environ.get("SHUNYA_PDF_PASSWORD")) as doc:
            selected = list(range(1,len(doc)+1)) if pages is None else list(pages)
            if not selected or len(set(selected))!=len(selected) or any(i<1 or i>len(doc) for i in selected):
                raise ValueError("invalid or repeated page selection")
            for number in selected:
                page=doc[number-1]
                try:
                    w,h=page.get_size()
                    if math.ceil(w*dpi/72)*math.ceil(h*dpi/72)>max_pixels:
                        raise ValueError(f"page {number} exceeds pixel limit")
                    bitmap=page.render(scale=dpi/72,draw_annots=True)
                    try:
                        image=bitmap.to_pil()
                        filename=f"page-{number:04d}.png"
                        image.save(temp/filename)
                        records.append(dict(page=number,file=filename,width=image.width,height=image.height,dpi=dpi))
                    finally:
                        bitmap.close()
                finally:
                    page.close()
        (temp/"manifest.json").write_text(json.dumps({"backend":"PDFium", "pages":records},indent=2))
        # Rename only to a new directory; create target first to prevent clobbering.
        target.mkdir()
        try:
            for file in temp.iterdir(): file.rename(target/file.name)
        except BaseException:
            shutil.rmtree(target);raise
        return records
    finally:
        shutil.rmtree(temp,ignore_errors=True)

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("input");p.add_argument("output");p.add_argument("--dpi",type=int,default=150)
    p.add_argument("--pages",help="Comma separated one-based page numbers")
    p.add_argument("--max-pixels",type=int,default=40_000_000)
    a=p.parse_args()
    print(json.dumps(render(a.input,a.output,a.dpi,None if a.pages is None else map(int,a.pages.split(",")),a.max_pixels)))
