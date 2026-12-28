# Stress test samples

Original generated fixtures (no downloaded document text or images). Regenerate the corpus-fix DOCX fixtures (`table-content-controls.docx`, `cjk-list-markers.docx`, `tracked-changes.docx`) with `python3 tests/stress/samples/make-corpus-samples.py` (Python stdlib only; fixed ZIP timestamps).

Raw content controls are preserved on save; rendering/editing their contents remains a separate limitation.

`legacy.ppt`, `legacy-design.ppt` and `legacy-no-slides.ppt` (old PowerPoint files) come from `make-legacy-ppt.py` (Python stdlib only).

`legacy.xls` and `legacy.ods` (the same workbook, in two old formats) come from `make-legacy-sheets.py`, which needs LibreOffice and python3-openpyxl.

`dark-pages.pdf` (colored text, fills and a picture) comes from `make-dark-pages-samples.py`, which needs reportlab and Pillow.

`formulas.pdf` (seven pages of prose with formulas in TeX's fonts) comes from `make-formulas.py` and pdfTeX.

`protected-2007.docx` (password `writan`) is a one-line document LibreOffice saved with a password, which it does as Office 2007 did. The `S2-password.*` files have the password `user`.
