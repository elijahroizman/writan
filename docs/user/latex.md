# LaTeX

Write LaTeX with the PDF beside it. Writan makes the PDF with TeX, a separate program on your computer, and on most systems it can install it for you.

## Turn on LaTeX

Turn on **Write LaTeX** in **Settings › General**. If your computer has no TeX, Writan offers to install it:

| System | What it installs |
| --- | --- |
| Mac | MacTeX (6.9 GB, everything) or BasicTeX (140 MB, the common packages) |
| Windows | MiKTeX (140 MB), for your user account only |
| Debian, Ubuntu | TeX Live (about 1 GB) or its basics (about 400 MB) |

On Arch, Fedora and openSUSE, Writan shows a command to run in a terminal instead. On other Linux systems, install TeX Live with your package manager. Writan notices when you come back to it.

You can hide the window while Writan installs TeX. **Settings › General** has **Show progress**.

Turning **Write LaTeX** off closes your LaTeX tabs, and asks about unsaved changes. If Writan can remove TeX as well, it offers to, but only does it if you tick the box.

## Write

⌘E switches between the PDF, the source and PDF side by side, and the source. The PDF updates a few seconds after you stop typing. **Settings › General** sets how many.

Suggestions appear as you type. Press Tab or Return to take one.

| Type | To get |
| --- | --- |
| `\` | Commands, including ones you made with `\newcommand`. Tab moves between a command's braces. |
| `\begin{` | Environments, with the matching `\end` added |
| `\ref{` | Labels from every file of the document |
| `\cite{` | Entries from its `.bib` files, with their titles |

The sidebar has an outline and the PDF's settings. **Engine** picks pdfLaTeX, XeLaTeX or LuaLaTeX. **Automatic** chooses from what the document uses.

## Get the PDF

In the sidebar, **Save PDF as…** saves it. **Open PDF in a new tab** opens it as a PDF you can print or mark up. That tab follows the document as you write, until you edit, save or close it.

## Jump between source and PDF

- Click in the PDF to go to that line in the source.
- Put the cursor on a line and click **Show in PDF** in the sidebar to go the other way. A circle marks the spot for two seconds.

## Fix errors

Errors and warnings are listed under **Problems** in the sidebar. Click one to go to its line, also when it's in another file of the document.

If the document needs a package your TeX doesn't have, **Problems** has an **Install** button for it. MiKTeX gets packages by itself. If TeX came from your Linux system's package manager, install the package there, then click **Compile now**.

Citations and bibliographies are worked out for you, with BibTeX or Biber, whenever they change.

## Split a document into files

Open a chapter on its own and Writan makes the PDF of the whole document, showing that chapter. The sidebar says which document it's part of.

Writan looks for a `.tex` file that brings the chapter in, in the chapter's folder and up to three folders above. If it doesn't find the right one, add this line near the top of the chapter:

```latex
% !TEX root = ../main.tex
```

TeX reads the other files from disk, so their changes show once they're saved. [Autosave](saving.md) does that for you. With it off, the sidebar names the files to save.

## Limits

- A new document has to be saved before it can use pictures or other files beside it.
- Files [on a server](files-on-servers.md) can be edited, but not made into a PDF. Save a copy on your computer for that.
- TeX is stopped if one run takes more than two minutes.
- Changing a picture the document uses doesn't update the PDF by itself. Click **Compile now**.
- Installing and removing TeX on Windows is still being tested. If it fails, please [report it](https://github.com/elijahroizman/writan/issues) with the message you got.
