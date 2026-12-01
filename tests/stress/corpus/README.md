# Real document corpus

`manifest.tsv` lists published documents and fixtures used to check fidelity on real files: a filename, source URL, SHA-256, redistribution note, category and byte count. `published` means an actual public document or template. `regression` means a LibreOffice or PDF.js fixture. `derivative` means an IRS form changed by us.

`fetch.sh [destination]` downloads the exact inputs (default `~/stress-corpus-files`) and rejects hash mismatches. Mutable government URLs and GitHub `master` URLs may change; don't update a hash just to make a download pass. To open one in a test build, link the folder as `dist/dev-samples` and open `?open=/dev-samples/<name>`.

Only `files/irs-fw9-password.pdf` is committed, a password-protected copy of the public-domain [IRS Form W-9](https://www.irs.gov/pub/irs-pdf/fw9.pdf) (password `corpus`), used by `ui/offline-ocr.mjs`. The other inputs stay out of the repository because their redistribution rights weren't established.
