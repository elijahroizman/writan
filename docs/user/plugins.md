# Plugins

Word, PowerPoint, Excel, CSV, PDF, Markdown, text and images are built in. LaTeX is optional and off until you turn it on, in the onboarding on first launch or later in **Settings › Plugins**.

| Plugin | Opens | Size | How it arrives |
| --- | --- | --- | --- |
| LaTeX | `.tex` documents | about 140 KB (TeX itself is separate) | Downloaded |

Writan checks every downloaded plugin's signature before installing it. Turning a downloaded plugin off removes its files; turning it back on downloads it again. Tabs using the plugin close first, and Writan asks about unsaved changes.

## LaTeX

LaTeX works like Markdown: source and preview side by side, and ⌘E (Ctrl+E on Windows and Linux) switches between the preview, both, and the source.

Typing `\` lists LaTeX's commands, as VS Code's LaTeX extension does: `\frac{}{}`, `\section{}`, `\alpha` and the rest. Keep typing to narrow the list, then press Tab or Return to put one in; Tab then moves between its braces. `\begin{` lists the environments and adds the matching `\end`, `\ref{` lists the labels in every file of the document, `\cite{` lists the keys in its `.bib` files with their titles, and commands made with `\newcommand` are listed too.

LaTeX compiles with the TeX installed on your computer a few seconds after you stop typing (set how long in **Settings › Plugins**). The PDF shows in Writan's own viewer, and errors and the outline are in the sidebar. Click an error or warning to go to its line; if it's in an included file, that file opens. When an error cuts the PDF short, the preview goes back to your place once it's whole again. A document compiles from the folder it's saved in, so `\input` and pictures beside it work.

### Bibliographies and packages

Writan runs BibTeX or Biber when your citations or a `.bib` file change. `.bib`, `.sty` and `.cls` files open as plain text, and an error in a `.bib` file opens it at the line. Edit one, and the document compiles again when you go back to it.

If the document needs a package your TeX doesn't have, an **Install** button appears under **Problems**. It asks first, then gets the package from CTAN with `tlmgr` (and updates `tlmgr` itself if it has to). If `biber` is missing, the same button offers it. MiKTeX installs packages by itself. On Linux, if TeX came from your system's package manager, add the package with that.

### Moving between source and PDF

Click in the PDF preview to move the cursor to the matching source line. To go back, place the cursor on a line and choose **Show in PDF** in the sidebar. A circle marks the match for two seconds. Both directions use the `synctex` command that comes with TeX.

### Documents with several files

Open a chapter on its own and Writan compiles the document it's part of, showing the PDF at that chapter. It finds the document by looking for the `.tex` file that brings the chapter in with `\input`, `\include`, `\subfile` or `\import`, in the chapter's folder and up to three folders above. To name it yourself, put `% !TEX root = ../main.tex` in the first 30 lines of the chapter. The sidebar says which document a chapter is part of.

TeX reads the files on disk. Autosave takes care of that; with it off, save a chapter to see its changes in the PDF. A document compiles again when you go back to its tab after changing one of its files.

Clicking text from another file in the PDF opens that file, if it's in the same folder or a subfolder.

### Getting TeX

If there's no TeX when you turn LaTeX on, Writan offers to install it:

- **Mac:** MacTeX or the smaller BasicTeX, through Homebrew if you have it, otherwise MacTeX's own installer (its signature is checked).
- **Windows:** MiKTeX, just for your user account, through winget. If winget isn't there or fails, MiKTeX's own installer is downloaded and checked against its published SHA-256.
- **Debian, Ubuntu:** TeX Live through apt, after asking for your password.

You can hide the install window while it runs; **Settings › Plugins** shows the progress. When you turn LaTeX off, Writan asks whether to remove TeX too (only if it knows how it was installed). It's unticked unless you choose it.

Installing and removing TeX on Windows are still being tested. If either fails, the message includes what winget or the installer said. Put that in an [issue](https://github.com/elijahroizman/writan/issues).
