# File types

What Writan opens, what it saves, and what can get lost on the way.

## What Writan opens

| Kind | Types |
| --- | --- |
| [Word](word.md) | `.docx` `.docm` `.dotx` `.dotm` `.doc` `.rtf` `.odt` |
| [PowerPoint](powerpoint.md) | `.pptx` `.pptm` `.ppsx` `.ppsm` `.potx` `.potm` `.ppt` `.odp` |
| [Excel](excel.md) | `.xlsx` `.xlsm` `.xltx` `.xltm` `.xls` `.xlsb` `.ods` |
| [CSV](csv.md) | `.csv` `.tsv` |
| [PDF](pdf.md) | `.pdf` |
| [Markdown](markdown.md) | `.md` `.markdown` |
| Text | `.txt` `.bib` `.sty` `.cls` |
| [Images](images.md) | `.png` `.jpg` `.jpeg` `.heic` `.heif` `.webp` `.avif` `.gif` `.bmp` `.tif` `.tiff` `.ico` `.svg` `.emf` `.wmf` |
| [LaTeX](latex.md) | `.tex`, once you turn on **Settings › General › Write LaTeX** |

Saving keeps a file's own type, apart from the older formats below and [pictures that aren't PNG or JPEG](images.md#edit-other-kinds-of-picture). To turn one type into another, see [Export and print](export-and-print.md).

## Older Office formats and OpenDocument

Writan converts these on your computer when you open them:

| File | Becomes |
| --- | --- |
| `.doc`, `.rtf`, `.odt` | `.docx` |
| `.xls`, `.xlsb`, `.ods` | `.xlsx` |
| `.ppt`, `.odp` | `.pptx` |

Opening one writes nothing. When you edit it, Writan saves a new file beside it: `Report.docx` next to `Report.doc`, or `Report 2.docx` if that name is taken. The original stays as it was. The bar under the document says where your edits go.

What conversion loses:

| From | What changes |
| --- | --- |
| All of them except `.rtf` | Macros are left out |
| `.doc`, `.rtf` | Embedded objects become pictures, and form fields become plain text |
| `.odt` | Charts and embedded objects become pictures |
| `.xls`, `.xlsb`, `.ods` | PivotTables keep their cells but no longer update |
| `.ods` | A formula Excel has no function for keeps only its value |
| `.ppt`, `.odp` | Animations, transitions and sounds are left out. Embedded charts and objects become pictures |

Lines can also break in other places than in the original app.

## Macros

Writan never runs macros. Saving a `.docm`, `.pptm` or `.xlsm` keeps them unchanged, so they still work in Office. **Save As** offers a file with macros only the types that can hold them.

## Templates and slide shows

- **A template opens as a new document**, as in Office, and the first save asks where to put it. To change the template itself, use **Save As** and save over it.
- **A slide show** (`.ppsx`, `.ppsm`) opens for editing, like a presentation.

## Passwords

To protect a Word, PowerPoint or Excel file, open the command palette (⌘K) and choose **Password…**. The same command changes or removes a password. Writan saves the file at once, and Office asks for the same password.

If you forget the password, nobody can open the file.

- **Earlier versions**: when a file gets its first password, Writan offers to delete the versions it kept from before, because those have none. Versions kept after that are protected too.
- **After a crash**: type the password, and your unsaved edits come back. Until then, the file can't be saved.
- **Sharing and AI agents**: neither works with a protected file. Remove the password first.

A PDF with a password asks for it when you open it.

## What saving keeps unchanged

In an Office file, Writan writes the parts you didn't touch back as they were, including features it doesn't show. A part you edit is rebuilt, and anything in that part Writan doesn't know gets Writan's defaults.

If you're about to change something complicated in an important file, [version history](saving.md#go-back-to-an-earlier-version) has the file as it was before Writan first saved it.

## Limits

- Writan can't open protected `.doc`, `.ppt`, `.xls`, `.xlsb` or OpenDocument files. Remove the password in Office or LibreOffice first.
- Files from Word 95, PowerPoint 95 and older don't open.
- Files that open with a certificate, or that an organization protects with rights management, don't open.
- An Office file doesn't open if it unpacks to more than 4 GB, or if one XML part inside it is over 128 MB. Pictures and media don't count toward the second limit.
