# Real document corpus

`manifest.tsv` lists real-file fixtures (filename, URL, SHA-256, redistribution note, category, bytes). Categories: `published` (public document/template), `regression` (LibreOffice or PDF.js fixture), `derivative` (modified IRS form).

`fetch.sh [destination]` downloads into `~/stress-corpus-files` by default and rejects hash mismatches. Mutable URLs may drift; never update a hash just to make a download pass. Symlink the folder to `dist/dev-samples` to open files via `?open=/dev-samples/<name>`.

Commit only `files/irs-fw9-password.pdf` (a password-protected copy of public-domain [IRS Form W-9](https://www.irs.gov/pub/irs-pdf/fw9.pdf), password `corpus`, used by `ui/offline-ocr.mjs`); other inputs stay out of git because redistribution rights aren't established.
