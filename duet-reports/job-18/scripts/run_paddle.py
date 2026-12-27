"""Read pages with PP-OCR through ONNX Runtime on one thread.

usage: run_paddle.py v5|v6 MODELS_V5 PAGES OUT [prefix ...]
Writes OUT/pp-<version>/<page>.json: boxes, texts, scores, seconds, peak memory so far.
LONGEST_SIDE=1400 makes large pages smaller first, which saves memory.
"""
import json, os, resource, sys, time
from pathlib import Path
from rapidocr import RapidOCR

version, models, pages, out, *only = sys.argv[1:]
params = {
    "Global.log_level": "error",
    "Global.max_side_len": int(os.environ.get("LONGEST_SIDE", "2000")),
    "EngineConfig.onnxruntime.intra_op_num_threads": 1,
    "EngineConfig.onnxruntime.inter_op_num_threads": 1,
}
if version == "v5":
    from rapidocr import ModelType, OCRVersion
    params.update({
        "Det.ocr_version": OCRVersion.PPOCRV5, "Rec.ocr_version": OCRVersion.PPOCRV5,
        "Det.model_type": ModelType.MOBILE, "Rec.model_type": ModelType.MOBILE,
        "Det.model_path": f"{models}/det/det.onnx", "Rec.model_path": f"{models}/rec/rec.onnx",
        "Rec.rec_keys_path": f"{models}/ppocrv5_dict.txt",
    })
import cv2
cv2.setNumThreads(1)
start = time.time()
engine = RapidOCR(params=params)
load = time.time() - start
folder = Path(out) / f"pp-{version}"
folder.mkdir(parents=True, exist_ok=True)
for page in sorted([p for p in Path(pages).iterdir() if p.suffix in (".png", ".jpg")]):
    if only and not any(page.stem.startswith(o) for o in only):
        continue
    wall, cpu = time.time(), time.process_time()
    r = engine(str(page))
    wall, cpu = time.time() - wall, time.process_time() - cpu
    (folder / f"{page.stem}.json").write_text(json.dumps({
        "seconds": wall, "cpu": cpu, "load": load,
        "peak_mb": resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024,
        "boxes": [] if r.boxes is None else [[[float(x) for x in pt] for pt in b] for b in r.boxes],
        "texts": list(r.txts or []), "scores": [float(s) for s in (r.scores or [])],
    }, ensure_ascii=False))
    print(version, page.stem, f"{wall:.1f}s", len(r.txts or []), flush=True)
