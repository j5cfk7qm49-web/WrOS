#!/bin/bash
# The timed run: one program at a time, one thread, AVX hidden.
cd /home/claude/ocr; T=/nix/store/cnlwfrbhz7l7wk450q6scvxmz16lkp8l-tesseract-5.5.4/bin/tesseract
P=${1:-$PWD/no_avx.so} O=${2:-out-noavx}
LD_PRELOAD=$P python3 ../rep18/scripts/run_tesseract.py $T tess tp $O 1 fast std best
LD_PRELOAD=$P python3 ../rep18/scripts/run_tesseract.py $T tess tp $O 1 fast std --sauvola
for v in v5 v6; do LD_PRELOAD=$P venv/bin/python ../rep18/scripts/run_paddle.py $v ppv5/x/onnxocr/models/ppocrv5 tp $O; done
echo finished
