# Math model

The two networks that read formulas when a PDF becomes a Word document (`src/lib/mathModel.bin`, 1.5 MB). `src/pdf_docx/math.rs` runs them; [pdf-and-ocr.md](../../../docs/internals/pdf-and-ocr.md) says how the converter uses them.

- The **tagger** says which characters of a page are in a formula, and where each formula starts.
- The **reader** gets one formula's symbols, with their boxes and sizes, and writes its structure by pointing at them. What each symbol is comes from a table of the fonts' codes, made along the way.

| File | |
| --- | --- |
| `label/` | Takes LaTeX formulas and gives each symbol a color of its own, with the structure the reader should write (a Rust program that uses `office-math`) |
| `make.py` | Sets the formulas with pdfTeX in 19 font families, and finds each symbol in the PDF by its color |
| `pack.py` | Gathers them, and makes the table of what each font's codes mean |
| `model.py`, `train.py` | The reader and its training |
| `pages.py` | Sets pages of prose with formulas in it, for the tagger |
| `tag.py` | The tagger and its training |
| `export.py` | Writes both with 8-bit weights, and the table |

## Training it again

It takes an NVIDIA GPU, TeX Live in `~/.cache/texlive`, and an evening on an RTX 5070 Ti, most of it pdfTeX. In `data/`, put im2latex-100k's `train.parquet`, `val.parquet` and `test.parquet`, one part of latex-formulas as `big.parquet`, and arXiv abstracts as `abs.jsonl`.

```sh
(cd label && cargo build --release)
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

The reader writes 99.1% of the formulas in im2latex-100k's test split exactly right (6,441 of the 6,502 that pdfTeX sets and `label` can follow), as the converter runs it: on its own from start to finish, and held to the page by `Grammar`. (`train.py` scores the next word given the right ones before it, which comes out about the same.) The tagger finds 95% of the formulas on pages it hasn't seen. Real papers are harder: their formulas are longer, and sit in text.

## Data

The networks learn from formulas set again in LaTeX, not from anyone's pages, and none of the data is in this repository or the app.

- [im2latex-100k](https://huggingface.co/datasets/yuntian-deng/im2latex-100k) (Deng, Kanervisto and Rush; CC0) and [latex-formulas](https://huggingface.co/datasets/OleehyO/latex-formulas) (OpenRAIL): formulas from arXiv papers.
- [arXiv abstracts](https://huggingface.co/datasets/gfissore/arxiv-abstracts-2021): the prose around them, from arXiv's metadata, which is [CC0](https://info.arxiv.org/help/license/index.html).
