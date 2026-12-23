# Stress test samples

Original generated fixtures (no downloaded document text or images). Regenerate the corpus-fix DOCX fixtures (`table-content-controls.docx`, `cjk-list-markers.docx`, `tracked-changes.docx`) with `python3 tests/stress/samples/make-corpus-samples.py` (Python stdlib only; fixed ZIP timestamps).

Raw content controls are preserved on save; rendering/editing their contents remains a separate limitation.

`legacy.ppt`, `legacy-design.ppt` and `legacy-no-slides.ppt` (old PowerPoint files) come from `make-legacy-ppt.py` (Python stdlib only).

`shadows.pptx` and `looks.pptx` (`tests/stress/ui/slides-shadows.mjs` and `slides-looks.mjs`) come from `make-look-samples.py` (Python stdlib only).

`dark-pages.docx`, `.pptx`, `.xlsx` and `.pdf` (dark pages in dark mode, `tests/stress/ui/dark-pages.mjs`) come from `make-dark-pages-samples.py`, which needs python-docx, python-pptx, openpyxl, reportlab and Pillow.
