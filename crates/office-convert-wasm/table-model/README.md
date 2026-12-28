# Table model

The network behind **AI tables in PDF to Word** (`src/lib/tableModel.bin`). It reads where a page's words and drawn lines are, never the text, and says which table, row and column each word is in. `src/pdf_docx/net.rs` runs it; [pdf-and-ocr.md](../../../docs/internals/pdf-and-ocr.md) says how the converter uses it.

| File | |
| --- | --- |
| `prepare.py` | Makes training pages from PubTables-1M: words, drawn lines found in the page pictures, and each table's cells |
| `data.py` | Mixes them: borders redrawn in other styles, several tables on a page, other headings |
| `net.py` | The network (1.7 million parameters) and its loss |
| `train.py` | Trains it, and scores it on papers it doesn't train on |
| `decode.py` | Turns scores into cells, as `net.rs` does |
| `export.py` | Writes the weights as 8-bit numbers, and the small network `net_test.bin` that checks `net.rs` against PyTorch |

## Training it again

It takes an NVIDIA GPU, about 30 GB of disk, and an hour or two on an RTX 5070 Ti. From [PubTables-1M](https://huggingface.co/datasets/bsmock/pubtables-1m), put `PubTables-1M-PDF_Annotations.tar.gz` and `PubTables-1M-Detection_Page_Words.tar.gz` in `raw/`, and `PubTables-1M-Detection_Images_Val.tar.gz` and `…_Test.tar.gz` there as `val.tar.gz` and `test.tar.gz`.

```sh
python prepare.py ann && python prepare.py words
python prepare.py lines val.tar.gz && python prepare.py lines test.tar.gz
python prepare.py join
python train.py --out first --steps 60000
python train.py --out second --init first/last.pt --steps 130000 --lr 5e-4
python train.py --out third --init second/last.pt --steps 60000 --lr 3e-4 --hard 0.4
python export.py third/last.pt ../../../src/lib/tableModel.bin
```

The training pages are the validation and test pages of PubTables-1M's own split, because those come with the smaller downloads. One paper in 50 is held out, and scores are on those.

PubTables-1M is by Smock, Pesala and Abraham, under the [Community Data License Agreement – Permissive 2.0](https://cdla.dev/permissive-2-0/), which puts no conditions on a model trained on the data.
