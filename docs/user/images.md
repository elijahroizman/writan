# Images

View pictures, mark them up, crop and turn them, and edit the pictures inside your documents.

## View a picture

Writan opens PNG, JPEG, HEIC, WebP, AVIF, GIF, BMP, TIFF, icons, SVG, and Windows drawings (EMF and WMF).

- Pinch, or hold ⌘ and scroll, to zoom.
- Double-click to switch between fitting the window and full size.
- Drag to move around. A drag that starts on a mark you've made moves the mark.

**Find** (⌘F) finds words in the picture. To copy its text, see [Scans and text recognition](text-recognition.md#get-the-text-out-of-a-picture).

## Mark up, crop and turn

The toolbar has tools to highlight, draw, and add lines, arrows, boxes and text, and buttons to turn the picture. Hold Shift to keep a stroke straight, or a line or arrow level, upright or at 45°.

To add text, pick **Text**, click where it goes and type. Click elsewhere or press Esc when you're done. The color buttons change it while you type. Zoom in for smaller text, or out for bigger.

To change a mark, pick the hand and click it:

- Drag it to move it, or drag a corner, or the end of a line, to resize it.
- Click a color to change its color.
- Double-click text to type in it again.
- Press Delete to remove it. **Eraser** removes marks too: click one, or drag across several.

To crop, pick the select tool, drag over the part to keep and click **Crop**. To copy only that part, press ⌘C instead. To copy the whole picture, right-click it and pick **Copy**.

Saving writes your changes into the same file. Marks become part of the picture: once you close it, you can't undo, change or erase them.

## Hide private details

Pick **Blur or black out**, choose which, and drag over what to hide. In the saved picture it's gone, not just covered. **Black out** is the safer one for passwords and numbers, since some blurred text can be guessed from its shape.

The file from before is still in [version history](saving.md#go-back-to-an-earlier-version), which stays on the computer the file is on.

## Edit other kinds of picture

You can mark up every kind of picture Writan opens. PNG and JPEG files are saved as they are, which includes macOS screenshots.

Writan can't write the other kinds, so your edits go to a new file beside the original, which stays as it was. A HEIC photo gets a JPG, and the rest get a PNG: `Photo.jpg` next to `Photo.heic`, or `Photo 2.jpg` if that name is taken.

## Work on several pictures

Open several pictures together and they share one tab. You can select them in **File › Open…**, drop them on the window (on the tabs, if a document is open that would take them in), or open them from Finder or File Explorer.

- Click a picture in the sidebar to work on it. Each one stays its own file, and saving changes only that file.
- Drag a picture in the sidebar to change the order.
- The × on a thumbnail closes that picture.

**Export as PDF…** at the bottom of the sidebar makes one PDF with a page for each picture, in that order, with your edits.

## Edit a picture inside a document

1. In a Word document or on a slide, right-click the picture and pick **Edit image**, or select it and click **Edit** in the inspector. It opens in a tab of its own.
2. Make your changes.
3. Press ⌘S. The edited picture goes back into the document as one change, which the document's undo takes back.

To paste the picture into another app, right-click it and pick **Copy image**.

**Save as…** in that tab saves a separate copy and leaves the document alone.

If the same picture is used in several places in the document, it changes in all of them. For pictures in notes, see [Markdown](markdown.md#add-pictures).

## Limits

- A GIF shows only its first frame, and a TIFF only its first page. An edited copy has only that one.
- See-through parts of a HEIC picture turn white when you edit it.
- AVIF needs a recent system, such as macOS 13 or later.
- Pictures in Excel workbooks and PDFs can't be opened for editing. Neither can pictures inside a group in Word.
- In Windows drawings (EMF), text turned on its side, such as a chart's axis title, is squashed together.
