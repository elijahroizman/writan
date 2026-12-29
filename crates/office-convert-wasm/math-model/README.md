# Math model

The training code for `src/lib/mathModel.bin`, the two networks that read formulas when a PDF becomes a Word document. `crates/office-convert-wasm/src/pdf_docx/math.rs` runs them, and [Converting PDFs to Word](../../../docs/internals/pdf-to-word.md#the-two-networks) says how they're used.

- The **tagger** says which characters of a page are in a formula, and where each formula starts.
- The **reader** gets one formula's symbols with their boxes and sizes, and writes its structure by pointing at them. What each symbol is comes from a table of the fonts' codes, made along the way.

## Train it again

You need an NVIDIA GPU and TeX Live in `~/.cache/texlive`. It takes an evening on an RTX 5070 Ti, mostly pdfTeX.

In `data/`, put im2latex-100k's `train.parquet`, `val.parquet` and `test.parquet`, one part of latex-formulas as `big.parquet`, and arXiv abstracts as `abs.jsonl`. Then:

```sh
(cd label && cargo build --release)      # gives each symbol a color, to find it in the PDF by
python make.py data/train.parquet --out work/a --n 80000 --per 60
python make.py data/big.parquet --out work/b --n 180000 --per 60
python make.py data/val.parquet --out work/va --n 8500 --per 60
python make.py data/test.parquet --out work/te --n 10500 --per 60
python pack.py work/m1 work/a work/b work/va work/te
python train.py --out runs/reader --steps 70000 --width 128 --enc 4 --dec 2
python pages.py --out work/pages.pkl --n 60000
python pages.py --out work/pages-test.pkl --n 1500 --skip 200000
python tag.py --train work/pages.pkl --val work/pages-test.pkl --out runs/tagger --width 112 --steps 40000
python export.py runs/reader runs/tagger work/m1 ../../../src/lib/mathModel.bin
```

## Scores to beat

- The reader writes 99.1% of the formulas in im2latex-100k's test split exactly right, run as the converter runs it.
- The tagger finds 95% of the formulas on pages it hasn't seen.

Real papers are harder, because their formulas are longer and sit in text. Compare on those too.

## Data

The networks learn from formulas set again in LaTeX, not from anyone's pages. None of the data is in this repository or the app.

- [im2latex-100k](https://huggingface.co/datasets/yuntian-deng/im2latex-100k) (Deng, Kanervisto and Rush; CC0) and [latex-formulas](https://huggingface.co/datasets/OleehyO/latex-formulas) (OpenRAIL): formulas from arXiv papers.
- [arXiv abstracts](https://huggingface.co/datasets/gfissore/arxiv-abstracts-2021): the prose around them, from arXiv's metadata, which is [CC0](https://info.arxiv.org/help/license/index.html).
