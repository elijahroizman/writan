# Table model

The training code for `src/lib/tableModel.bin`, the network behind **AI tables in PDF to Word**. It reads where a page's words and drawn lines are, never the text, and says which table, row and column each word is in. `crates/office-convert-wasm/src/pdf_docx/net.rs` runs it, and [Converting PDFs to Word](../../../docs/internals/pdf-to-word.md#the-two-networks) says how it's used.

`decode.py` turns scores into cells the way `net.rs` does, so change both together. `export.py` also writes `net_test.bin`, which checks `net.rs` against PyTorch.

## Train it again

You need an NVIDIA GPU and about 30 GB of disk. It takes an hour or two on an RTX 5070 Ti.

From [PubTables-1M](https://huggingface.co/datasets/bsmock/pubtables-1m), put these in `raw/`:

- `PubTables-1M-PDF_Annotations.tar.gz` and `PubTables-1M-Detection_Page_Words.tar.gz`
- `PubTables-1M-Detection_Images_Val.tar.gz` as `val.tar.gz`, and `…_Test.tar.gz` as `test.tar.gz`

```sh
python prepare.py ann && python prepare.py words
python prepare.py lines val.tar.gz && python prepare.py lines test.tar.gz
python prepare.py join
python train.py --out first --steps 60000
python train.py --out second --init first/last.pt --steps 130000 --lr 5e-4
python train.py --out third --init second/last.pt --steps 60000 --lr 3e-4 --hard 0.4
python export.py third/last.pt ../../../src/lib/tableModel.bin
```

It trains on the pages of PubTables-1M's validation and test splits, because those are the smaller downloads. Don't compare its scores with published ones for that test split. One paper in 50 is held out, and the scores are on those.

PubTables-1M is by Smock, Pesala and Abraham, under the [Community Data License Agreement – Permissive 2.0](https://cdla.dev/permissive-2-0/), which puts no conditions on a model trained on the data.
