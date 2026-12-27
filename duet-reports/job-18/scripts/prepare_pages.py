"""Turn the files of the four collections into the pages that were read.

usage: prepare_pages.py LAYOUT OCR LEPTONICA OCRD PAGES
The first four are clones of the repositories [A] to [D] in ../pages.md.
"""
import sys
from pathlib import Path
from PIL import Image

layout, ocr, lept, ocrd, out = map(Path, sys.argv[1:])
Image.MAX_IMAGE_PIXELS = None
A, B, C, D = layout / "data/images", ocr / "data", lept / "prog", ocrd / "data"
CU, TA, SO = "cu31924087948174", "annalsoftacitusp00taci", "sophoclesplaysa05campgoog"
FILES = {
    "en-01-preface": A / f"{CU}_0010.png", "en-02-notes": A / f"{CU}_0036.png",
    "en-03-notes": A / f"{CU}_0038.png", "en-04-notes": A / f"{CU}_0041.png",
    "en-05-tacitus": A / f"{TA}_0010.png", "en-06-tacitus-notes": A / f"{TA}_0044.png",
    "en-07-tacitus-columns-notes": A / f"{TA}_0035.png", "en-08-index": A / f"{TA}_0697.png",
    "en-09-ajax-notes": A / f"{SO}_0018.png", "en-10-ajax-notes": A / f"{SO}_0035.png",
    "en-11-contents": A / f"{SO}_0012.png", "en-12-lucasta": C / "lucasta.047.jpg",
    "en-13-lucasta-small": C / "lucasta.150.jpg",
    "en-14-manifesto": D / "communist_manifesto/data/OCR-D-IMG/OCR-D-IMG_0015.png",
    "en-15-cookbook-photo": D / "page_dewarp/data/OCR-D-IMG/OCR-D-IMG-boston_cooking_a.jpg",
    "en-16-cookbook-photo": D / "page_dewarp/data/OCR-D-IMG/OCR-D-IMG-boston_cooking_b.jpg",
    "en-17-blackletter": C / "brothers.150.jpg",
    "en-18-verse-bleed": D / "DIBCO11-machine_printed/data/OCR-D-IMG/OCR-D-IMG_PR3.png",
    "en-19-law-faded": D / "DIBCO11-machine_printed/data/OCR-D-IMG/OCR-D-IMG_PR8.png",
    "en-20-picture": C / "lion-page.00010.jpg", "en-21-title-picture": D / "indian-ferns/data/OCR-D-IMG/0004.tif",
    "en-22-readings-table": A / f"{CU}_0023.png", "en-23-preface": A / f"{CU}_0014.png",
    "en-24-tacitus": A / f"{TA}_0014.png", "en-25-ajax-opening": B / SO / f"imgs/{SO}_0014.png",
    "de-01-kant": D / "kant_aufklaerung_1784/data/OCR-D-IMG/INPUT_0020.tif",
    "de-02-pembroke": D / "pembroke_werke_1766/data/DEFAULT/FILE_0010_DEFAULT.jpg",
    "de-03-herold-columns": D / "scribo-test/data/OCR-D-IMG/OCR-D-IMG-orig.tif",
    "de-04-grenzboten": D / "grenzboten-test/data/OCR-D-IMG-BIN/p179470.tif",
    "de-05-kant-title": D / "kant_aufklaerung_1784/data/OCR-D-IMG/INPUT_0017.tif",
    "de-06-schneidewin": B / "sophokle1v3soph/imgs/sophokle1v3soph_0011.png",
    "la-01-columns": C / "lapide.052.100.jpg", "la-02-breviary": C / "breviar.38.150.jpg",
    "la-03-zanotti": C / "zanotti-78.jpg", "la-04-notes-two-columns": A / f"{TA}_0358.png",
    "la-05-lobeck": B / "bsb10234118/imgs/bsb10234118_0012.png", "fr-01-cavalerie": C / "cavalerie.29.jpg",
}
out.mkdir(parents=True, exist_ok=True)
for name, path in FILES.items():
    page = Image.open(path)
    if page.mode in ("P", "RGBA", "CMYK"):
        page = page.convert("RGB")
    if "photo" in name:  # the phone lay on its side
        page = page.rotate(-90, expand=True)
    page.convert("L").save(out / f"{name}.png")
