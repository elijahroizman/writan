# PDFs: viewing, saving, forms and text recognition

The PDF editor runs PDFium in a worker (`src/editors/pdf/engine/worker.ts`), and most of this page is about what PDFium leaves out or gets wrong. Exporting Office documents to PDF is separate code, in `src/lib/pdf/exporter.ts` and `crates/office-pdf`. Converting a PDF to Word has [its own page](pdf-to-word.md).

## Rules that hold everywhere

- **An unchanged document saves its original bytes.** PDFium rewrites the whole file, which breaks certificate signatures and can alter content it doesn't support. Never route an untouched document through `save` in the worker.
- **Looking at a page changes nothing in the file.** PDFium writes into the open document just to show a page. Whatever it adds has to come out before a save, an extraction or a copy ([below](#drawings-pdfium-makes)).
- **Repairs happen on the saved bytes, not in the open document.** Bookmarks, page labels, form fields and metadata are fixed in the file a save writes, so undo still has everything.
- **A repair that can't read the file leaves it as PDFium wrote it.** Don't turn a cosmetic repair into a failed save.
- **Startup loads neither the PDF writer nor Tesseract.** Both load inside their own workers, when first needed.

## The order of a save

Each step in `save` and `trimmed` depends on the ones before it:

1. `settleDrawings` takes out the drawings PDFium made for the screen.
2. PDFium writes the file: whole objects and one classic cross-reference table. The later steps read only that layout.
3. `withoutFonts` takes out the fonts added so that PDFium could show the text.
4. `dropXfa`, `joinFields` and `pagesRemoved` repair the form, the bookmarks and the page labels.
5. `compact` drops repeated pictures and unused objects.
6. `repairMetadata` repairs metadata streams.
7. `packObjects` puts small objects back into object streams. It has to be last, because the other steps can't read packed objects.

## What PDFium does to a saved file

| PDFium | Fixed in `src/editors/pdf/engine/` |
| --- | --- |
| Writes a picture again for each stamp that shows it, and keeps objects nothing uses, such as replaced drawings. | `compact.ts` |
| Writes every object on its own, so a file that used object streams can double in size. | `pack.ts` |
| Drops the `/Filter` of metadata streams, and doesn't encrypt them in an encrypted file. Compressed metadata becomes unreadable, and a protected file shows its metadata to anyone. | `metadata.ts` |
| Takes a deleted page out of the page tree only. Its bookmarks, form fields, answers and page labels stay. | `pages.ts` |
| Leaves a copied page's fields pointing into the source document. Saving after the source closes crashes. | `relink.ts` |

Constraints on those repairs:

- A file with a certificate signature whose byte range still fits is neither compacted nor packed.
- A file that came with a classic table keeps one, because PDF/A-1 and PDF/X-1a ask for it.
- `/EncryptMetadata false` means the document's own metadata stays unencrypted.
- Undo puts back a copy of a deleted page, with new object numbers. To a save, the copy has to count as the page itself, or its bookmarks and label go.

## Encryption

`src/editors/pdf/engine/crypt.ts` is the standard security handler, revisions 2 to 6. Any step that moves or adds a string in an encrypted file has to encrypt it for its new object. Strings inside an object stream are the exception: the stream is encrypted as a whole.

AES runs in JavaScript, synchronously, because a form has thousands of strings and an `await` for each would take longer than the save. AES-128 always has a 128-bit key, whatever `/Length` says.

## Cut-off files

PDFium can't open a file that lost its trailer. `src/editors/pdf/engine/recover.ts` finds the objects that are still whole and adds a cross-reference stream for them. Two constraints:

- Read by bytes, never as one string: a file over half a gigabyte doesn't fit in one.
- An encrypted file of revision 2 to 4 that lost its `/ID` can't be decrypted, since the key is made from it. The editor says so instead of asking for the password again.

## Text whose font isn't in the file

PDFium draws such text with a font from the system, or with its 14 standard fonts, which stop at Western European letters. It keeps the first font it picks for as long as the document is open, so the fonts have to be there before it reads a page. That's why `src/editors/pdf/engine/fontScan.ts` reads the file's own bytes for the fonts it needs while PDFium starts.

- Opening doesn't wait for fonts. The first request for a page does, for at most 10 seconds.
- The scan never reads a page's content, and has limits on objects and unpacked bytes. When it can't read something it says so, and PDFium saves a plain copy to scan instead.
- PDFium's form code guesses a script from what's typed (Chinese for curly quotes), so it gets no system fonts while a field is filled in.

**Arabic and other joined scripts.** PDFium asks for one glyph per letter, but an Arabic letter's shape depends on its neighbours. The file does say which shape it means, by code. So `src/editors/pdf/engine/otherScripts.ts` works out from the pages which sides each code joins on, has `crates/office-pdf/src/glyph_font.rs` make a font with a glyph for each code, and adds it to the copy that PDFium opens. A save takes that font out again. Extracted pages keep it.

`tests/stress/ui/pdf-missing-fonts.mjs` and `tests/repo/pdf-font-scan.case.mjs` check this.

## Text people type

PDFium doesn't embed a font for what's typed in a field or text box, and leaves out letters outside Windows-1252. The worker reports such text as `undrawn`. `src/editors/pdf/engine/textDrawing.ts` then finds a font, and `crates/office-pdf/src/writer/text_box.rs` makes a one-page PDF that becomes the annotation's drawing.

- The answer counts as an edit, and goes in the recovery journal, before its drawing is ready. A slow or missing font can't lose it.
- Whatever copies the text (`COPIES` in `src/editors/pdf/engine/client.ts`) waits for the drawing. Add any new method that copies pages to that list.
- `EPDFAnnot_SetAppearanceFromPage` moves the page's resources into a form named `EPDFWRAP`. The page has to draw only a form of that name, or its fonts aren't found.
- PDFium cuts characters beyond U+FFFF to 16 bits in a field, so `setFieldValue` writes the value again.

## Forms

- **XFA.** A form with `/XFA` keeps its answers there a second time, and other readers would show the old ones. Once an answer changes, saves drop `/XFA`. A form that is only XFA keeps it.
- **Inserted pages.** PDFium can't edit `/AcroForm`, so inserted fields join it only when a save writes them there (`joinFields`). Until then PDFium's form finds such a field only on a page it has been shown, and `fillEverywhere` shows it all of them.
- **Fields of the same name are one field** in a PDF. An inserted or duplicated page gets new names for its fields, or typing in one form would fill in the other. The recovery journal keeps the names it gave.
- **Deleted pages.** Their fields stay in the open document's form, so `deletePages` renames them. Otherwise they'd take the answers when undo brings the page back.
- **Counting.** The Form section asks the worker for fields in batches that stop after 10 ms, so a page coming into view never waits long.

`tests/stress/ui/pdf-duplicate-form.mjs`, `tests/stress/ui/pdf-form-save.mjs` and `tests/stress/ui/pdf-xfa.mjs` check these.

## Drawings PDFium makes

To show a page, PDFium draws each field and mark that has no `/AP` of its own, and an overlay for marks to redact, into the open document. `watchPages` notes which had none before a page is first used, and `settleDrawings` takes those out again. Fields that were filled in and marks that were changed keep theirs. Code that loads a page without `acquirePage` bypasses the note, and its drawings end up in the saved file.

## Annotation names

The editor knows an annotation by its `/NM`, which many files leave out or use twice. `nameMarks` gives those a name in the open document, and `ownNames` puts the old ones back in everything that's written.

The names come from object numbers and places in the file, so they're the same when a background tab's engine stops and opens the file again. Crash recovery must not rely on them: a page that's copied again can have other object numbers.

## Comments

A comment is a mark's `/Contents`, and a reply is a note with `/IRT`. The rules for threads, deleting and locks are in `src/editors/pdf/notes.ts`.

- PDFium can't put an annotation back as it was. So deleting only hides the mark, under the key `WritanRemoved`, and `dropRemoved` takes it out of everything that's written.
- Editing drops `/RC`, the formatted copy that Acrobat would show instead of the new text.
- A file's permissions decide about comments, new ones too, but not about marks without one.

## Crash recovery

`src/editors/pdf/recoveryWal.ts` journals edits and replays them in order after the password prompt. If one fails, the replay stops there, keeps what it applied and warns the person, because later edits can depend on the failed one.

A PDF's tab has its editor before the password is typed, and what that editor gives then is the file without the edits. Ask `notBack` before saving or storing it.

An edit that can't be tied to exactly one annotation needs a full snapshot. So do pages inserted from other files, restored pages, and stamp pictures over 256 KiB.

## Layers

PDFium draws the layers a file shows but can't list or switch them, so `src/editors/pdf/engine/layers.ts` reads them from the file by PDFium's own rules.

- **Switching** draws pages from a second PDFium document. It reads the open file's bytes through a callback, followed by the changes and the switched states, so it costs no second copy of the file. The open document never changes, so neither does a save.
- **Copied pages** bring copies of their layers that the document's list doesn't know, and those always show. `src/editors/pdf/engine/layerCopies.ts` matches them with the originals.
- **Flattening** gives a page resources of its own, which hide those it had from the page tree. `ownResources` puts them on the page first.

`tests/properties/pdf-layers.test.mjs` and `tests/stress/ui/pdf-layers.mjs` check this.

## Memory

- PDFium's memory stops at 2 GB, and decoding a JPEG 2000 picture takes about 13 bytes a pixel. `fitPictures` keeps a whole page at a scale where each such picture decodes to at most 60 million pixels.
- In a very small bitmap, PDFium skips more sizes than the picture holds and leaves it out, which made blank thumbnails. The bitmap is then made larger and cut.
- Attached files are read only when opened or saved, up to 512 MB.
- Each cache in `src/editors/pdf/engine/store.ts` has a limit and goes with the document.

## Selecting and searching text

Selection, copy, highlights and search share one model of a page's text, `src/editors/pdf/text/model.ts`, built from PDFium's glyph positions and any recognized words. The browser's own selection isn't used, and pages hold no positioned text.

- A caret is a page and a position in that page's reading order. Search matches carry glyph ids. Recognized words start at `OCR_BASE`, past any PDFium index.
- PDFium reorders left-to-right words inside right-to-left lines. The model uses the order in which the page draws its runs instead.
- PDFium drops characters beyond U+FFFF that come as `/ActualText`. The worker reads them with `FPDFPageObjMark_GetParamBlobValue`, since the string version loses bytes.
- Highlight quads go top left, top right, bottom left, bottom right as the text reads, or other readers draw them wrong on turned pages.

## Exporting to PDF

- **Fonts.** The page draws text in the document's font when the computer has it, so the PDF has to embed the same face, or lines won't match the screen. `src-tauri/src/system_fonts.rs` finds it. Faces that forbid embedding, or have no TrueType outlines, fall back to the bundled font with the same widths.
- **Font lookup** reads only name and OS/2 tables of the files the system lists for a family. Scanning every installed font took a second on a Windows computer with a cold disk cache.
- **Limits.** The page keeps up to 32 MiB of fetched fonts, and one export embeds up to 64 MiB.
- **Hidden text.** A row taller than a page is filtered by each page's bounds. A PDF clip alone leaves the hidden text searchable.
- **Private picture formats.** `WAM1` (text as a mask with one color) and `WDF1` (a Deflate strip taken over as it is) pass between `src/lib/pdf/exporter.ts` and `crates/office-pdf/src/image_pdf.rs`. Change both together.

## Text recognition

macOS and Windows use the system's own text recognition, and Linux and the web use Tesseract. All give the same `OcrPageResult` (`src/lib/ocr/types.ts`), and nothing after that knows which engine read the page.

- **Builds differ.** `vite.config.ts` swaps in `src/lib/ocr/tesseractStub.ts` on macOS and Windows, so those apps have no Tesseract to fall back on. Test a change on both kinds.
- **Speed decides the level on a Mac.** Vision's accurate level took 0.7 to 1.5 s a page on CI's Mac, so pages are read at the fast level first. The accurate one is for languages the fast level doesn't read, and for pages it finds nothing on.
- **Windows gives no confidence** and lists a right-to-left line's words from left to right. `src-tauri/src/system_ocr/windows.rs` makes up for both.
- **Turned pages.** The system engines read neither sideways nor upside-down text. The backend turns the page itself when the upright reading is poor.
- **Arabic** isn't offered on macOS and Windows, because Vision reads it only at the slow level.

To compare engines, `node scripts/compare-ocr.mjs` reads the scans in `tests/fixtures/ocr` with Tesseract. In `src-tauri`, `cargo test --lib system_ocr -- --nocapture` reads them with the system's engine. CI does that on macOS and Windows.

## Searchable copies

**Save searchable copy…** (`src/editors/pdf/searchable.ts`) adds recognized words as invisible text after the end of the file, so every byte before them stays.

- **Encrypted files.** lopdf 0.43 gets the wrong key from some passwords without noticing, and would write text nobody can read. PDFium therefore opens each encrypted copy and has to find the added text (`checkReadable`), or nothing is saved. lopdf 0.48 does better but made the PDF engine 290 KB bigger.
- **Signed files** are written anew without the signature, after asking. One that's also encrypted is refused, since that would lose the encryption.
- Pages can be moved, turned or deleted while it reads. It writes only when its words fit the pages as they are.

`tests/stress/ui/offline-ocr.mjs` checks this.
