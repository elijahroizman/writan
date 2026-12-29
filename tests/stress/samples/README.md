# Sample files

Small files made for these tests. None has text or pictures from a downloaded document. To change one, change its script and run it again:

| Files | Script | Needs |
| --- | --- | --- |
| `table-content-controls.docx`, `cjk-list-markers.docx`, `tracked-changes.docx` | `make-corpus-samples.py` | Python |
| `legacy.ppt`, `legacy-design.ppt`, `legacy-no-slides.ppt` | `make-legacy-ppt.py` | Python |
| `legacy.xls`, `legacy.ods` (the same workbook) | `make-legacy-sheets.py` | LibreOffice, python3-openpyxl |
| `dark-pages.pdf` | `make-dark-pages-samples.py` | reportlab, Pillow |
| `formulas.pdf` | `make-formulas.py` | pdfTeX |

Most files that start with `S1-`, `S2-` or `S3-` come from `core-samples.py` and `ui-samples.py` in `tests/stress/gen`, and the `L1-` ones from `layout-check-samples.py`.

Passwords: `protected-2007.docx` has `writan`, and is encrypted as Office 2007 did it. The `S2-password.*` files have `user`.
