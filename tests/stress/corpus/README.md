# Real documents

`manifest.tsv` lists each file's address, SHA-256 and category: `published` (a public document or template), `regression` (a LibreOffice or PDF.js test file) or `derivative` (a changed IRS form).

`fetch.sh [folder]` downloads them, into `~/stress-corpus-files` unless you name a folder, and refuses a file whose hash is different. Never update a hash just to make a download pass: the file at that address has changed, and the test may no longer mean anything.

To open them in a test build, link the folder to `dist/dev-samples` and use `?open=/dev-samples/<name>`.

Only `files/irs-fw9-password.pdf` is in git. It's a copy of [IRS Form W-9](https://www.irs.gov/pub/irs-pdf/fw9.pdf), which is in the public domain, with the password `corpus`. Keep the others out, since we may not have the right to share them.
