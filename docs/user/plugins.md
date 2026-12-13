# Plugins

Word, PowerPoint, Excel, CSV, PDF, Markdown, text and images are built in. LaTeX is optional and off until you turn it on, in the onboarding on first launch or later in **Settings › Plugins**.

| Plugin | Opens | Size | How it arrives |
| --- | --- | --- | --- |
| LaTeX | `.tex` documents | about 140 KB (TeX itself is separate) | Downloaded |

Writan checks every downloaded plugin's signature before installing it. Turning a downloaded plugin off removes its files; turning it back on downloads it again. Tabs using the plugin close first, and Writan asks about unsaved changes.

## Images

A plain viewer for PNG, JPEG, HEIC, WebP, AVIF, GIF, BMP, TIFF, icons, SVG and Windows metafiles (EMF and WMF). Pinch or ⌘-scroll to zoom, double-click to switch between fitting the window and 100%, and drag to move around.

The toolbar has a few touch-ups: **highlight**, **draw**, **line**, **arrow**, **box**, **select** (to crop, or to copy part of the picture), and **turn** left or right. Hold Shift while highlighting or drawing for a straight line, or while drawing a line or arrow to keep it level, upright or at 45°. ⌘Z undoes, ⌘C copies the picture (or the selection). Changes save into the same file and format; a file you haven't changed is saved back exactly as it was. **⋯** saves a copy as PNG or JPEG, or prints.

Only PNG and JPEG are saved back, so other kinds of picture open for viewing. **Edit a JPEG copy** (for HEIC, WebP and AVIF photos) or **Edit a PNG copy** (for the rest) opens a copy in a new tab to mark up and save. A GIF shows its first frame. A TIFF with several pages shows its first. An SVG or metafile drawing smaller than 2048 pixels is drawn bigger, so it stays sharp when you zoom in.

Writan reads most pictures with the system's own web engine. A HEIC photo the web engine can't read is decoded by the system on macOS, and on Windows when the HEIF Image Extensions and HEVC Video Extensions from the Microsoft Store are installed. Either way the photo keeps its colors, such as an iPhone's Display P3. For what's left, Writan brings its own readers, each loaded the first time a picture needs it: [libheif](https://github.com/strukturag/libheif), under the LGPL-3.0, for HEIC on Linux and on Windows without those extensions, where it shows a photo's colors as sRGB; and a Rust WebAssembly decoder using [image-tiff](https://github.com/image-rs/image-tiff) (MIT) for TIFF outside Safari's engine, [metafile-rs](https://github.com/Dantusaikamal/metafile-rs) (Apache-2.0) for EMF and EMF+, and [wmf-rs](https://github.com/mythrnr/wmf-rs) (MIT) for WMF. AVIF needs a recent system: macOS 13 or later, Windows, or a Linux whose WebKitGTK reads it.

Word documents, presentations and workbooks show their EMF, WMF and TIFF pictures the same way. A HEIC, AVIF, TIFF, BMP or icon picture you put in one goes in as PNG, or as JPEG for an opaque photo, so Word and PowerPoint can show it too.

**Find** (⌘F, or Ctrl+F on Windows and Linux) finds words in the picture. Writan reads the picture's text on your computer the first time you search it, and highlights every match. **Show Recognized Text** in the **⋯** menu shows the text to copy, or saves it as a Word document or a searchable PDF.

## LaTeX

LaTeX works like Markdown: source and preview side by side, and ⌘E (Ctrl+E on Windows and Linux) switches between the preview, both, and the source.

Typing `\` lists LaTeX's commands, as VS Code's LaTeX extension does: `\frac{}{}`, `\section{}`, `\alpha` and the rest. Keep typing to narrow the list, then press Tab or Return to put one in; Tab then moves between its braces. `\begin{` lists the environments and adds the matching `\end`, `\ref{` lists the document's labels, and commands made with `\newcommand` are listed too.

LaTeX compiles with the TeX installed on your computer a few seconds after you stop typing (set how long in **Settings › Plugins**). The PDF shows in Writan's own viewer, and errors and the outline are in the sidebar. A document compiles from the folder it's saved in, so `\input` and pictures beside it work.

### Getting TeX

If there's no TeX when you turn LaTeX on, Writan offers to install it:

- **Mac:** MacTeX or the smaller BasicTeX, through Homebrew if you have it, otherwise MacTeX's own installer (its signature is checked).
- **Windows:** MiKTeX, just for your user account, through winget. If winget isn't there or fails, MiKTeX's own installer is downloaded and checked against its published SHA-256.
- **Debian, Ubuntu:** TeX Live through apt, after asking for your password.

You can hide the install window while it runs; **Settings › Plugins** shows the progress. When you turn LaTeX off, Writan asks whether to remove TeX too (only if it knows how it was installed). It's unticked unless you choose it.

Installing and removing TeX on Windows are still being tested. If either fails, the message includes what winget or the installer said. Put that in an [issue](https://github.com/elijahroizman/writan/issues).
