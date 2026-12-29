# The PowerPoint engine

What's particular to presentations. The view is in `crates/office-slides/src/view`. Word and Excel use its drawing code for their shapes, so a change to how a shape looks shows in all three. Read [the office engine](office-engine.md) first.

## Slides, layouts and masters

- **A slide is known by its part's name** (`ppt/slides/slide3.xml`), in shared documents and in version history. Its place changes when someone moves a slide.
- **Layouts and masters are slides too,** at the indexes from `DESIGNS` on, so whatever edits a slide edits them. After each change they're written to their own part and read again for the slides that use them (`designs.rs`).
- **Text in a layout's placeholder is only an example.** Its formatting goes to the list styles that slides inherit, not to the runs.
- **PowerPoint looks up a placeholder's look only for a frame directly on the slide.** One that's grouped or copied elsewhere has it written out (`placeholder.rs`), or it loses its font and place.

Drawings of charts and SmartArt are kept by what they're made of (`graphics.rs`). Fonts, styles and the theme aren't in that key, so a change to those has to call `touch_all()`.

## Text on the clipboard

Text copied from a slide is there four ways, and a paste takes the first it knows:

- **As the slide has it**, for other slides: what the text says itself, which follows the box it's put in as in PowerPoint, and the same with what it inherited written out, for a new box that has nothing to follow (`rich.rs`). Theme colors and fonts stay the theme's in both, so in another presentation they're that one's.
- **With its look worked out** (`crates/office-engine/src/rich.rs`), for Word documents. Word puts its text there too, for slides.
- **As HTML**, for other apps. Theirs is read in the page (`src/lib/richText.ts`), never put in it.
- **As plain text.**

Ink that's only the shape's stays with the shape, and so do a web page's own blacks, whites and grays. White words for a dark shape would be gone on a light slide.

## Slides from another presentation

A copy is a small presentation with only the picked slides (`copied.rs`). Pasting adds the parts they point at to the package **outside the undo history**, each named by its bytes:

- Everyone sharing the deck gets the same names, and the parts go in the change's `extra`, all of them each time. One that was too big to send can have been dropped since.
- Saving leaves out what no slide shows. Until then they stay for redo, also when undoing a theme puts back an older package (`put_design`).
- A pasted slide's `relationship_source` is a part that holds only relationships, so its markup keeps its ids.
- An edited chart keeps its name when it's saved. So a part with the right name can hold something else, and `Brought::put` compares them.

## Two people on one slide

Changes merge by frame, then by paragraph, table cell or part of a shape's look (`merge_slide` in `collab.rs`). Traps:

- **A group is one frame.** Two changes inside one group at once don't merge, and the later one is dropped. The person who made it can put it back.
- **Typing can resize a box,** so two people typing in one always collide on its size. Both changes to it count (`place_of_both`).
- **What a change brings along** has to run on the merged slide too. Lines that follow their shapes (`connect.rs`) do.

## Things that move by themselves

Some changes follow from others, and are part of the same entry to undo. None of them happens when a file is opened: a file that's opened and saved keeps its own sizes and places.

- **Boxes that fit their text** (`autofit.rs`) resize after a command that changed their text or size. The height is the one PowerPoint saves, which is slightly more than the lines it draws. A group around the box follows, and nothing else in it may move on the slide.
- **Attached lines** (`connect.rs`) move with their shapes. A line that's moved itself lets go.
- **Animations** go with their shapes and paragraphs (`follow` in `crates/office-slides/src/timing.rs`).

For the size of a group, PowerPoint counts a child turned between 45° and 135° as lying on its side, and any other as not turned at all.

## Fills, effects and letters

A shape's look always has one plain CSS color as well, for the inspector and anything else that can't show more. A slide's display list starts with a plain rectangle too. That one says whether a dark page draws the slide dark (`slidePaper` in `src/engine/pageColors.ts`), so keep it first.

- **Text with a gradient or a pattern is still text,** in a layer with `ink`. The page shows the fill through the letters.
- **Emoji** keep their own colors in such text, but only when the font has any. The same emoji is plain in some fonts, as flags are on Windows. Only drawing it tells (`host.colored` in `src/engine/host.ts`).
- **3-D shapes** become ordinary outlines (`solid.rs`), so the screen and PDFs get the same. Bevels and light were measured in a PDF that PowerPoint made, in its default light and material. The others are only close.

### WordArt

Bent text is laid out as usual, then the outlines of its letters are bent and drawn as paths (`wordart.rs`). Only the PDF module can read the fonts, so the view lists the outlines it needs and the page fetches them (`src/engine/slides/wordart.ts`). Until they're here, and while the text is edited, it shows flat. A letter that no font file has is placed along the curve as text.

## Photos and memory

A web view decodes a picture whole, however small it's drawn. A strip of camera photos can hold hundreds of megabytes.

- **Thumbnails** show small copies, made in a worker (`src/engine/slides/thumbs.ts`).
- **Chromium keeps every photo an `<img>` has shown,** decoded at full size, up to 512 MB. It does so even after the element is gone and its URL revoked. So big photos on slides are canvases there (`src/engine/slides/photos.ts`). WebKit lets go by itself and keeps the `<img>`.
- **A canvas holds what Chromium itself would scale from,** so the slide looks the same. Photos at an odd angle, moving PNGs and HDR photos stay an `<img>`, since a canvas would look different.
- **Code that draws a big photo once** should use `createImageBitmap` and close it, for the same reason.

## Videos and sounds

A clip is a picture (its poster) whose markup names the file twice, as `a:videoFile` or `a:audioFile` and as `p14:media`. When it starts, loops and mutes is in the slide's animations, not on the picture. Trims, fades and bookmarks stay in the markup.

A clip can be 500 MB, and most ways to carry one would copy it:

- Above 16 MB, a copied clip has only its name on the clipboard, so it can be pasted only in the same deck.
- Crash recovery stores the whole presentation instead of logging a change with one that big (`MOST_LOGGED` in `crates/office-engine/src/collab.rs`).
- To play, its bytes are copied to a blob, which goes when the slide does.

## Animations

`Timing` in `crates/office-slides/src/timing.rs` reads PowerPoint's nested time nodes as one list in playing order, and writes them back. What an effect does stays its own markup. The engine has no list of kinds. That and the player are in `src/editors/pptx/animations`, so a new kind goes there.

Some effects can be played and kept but not made, such as text that comes in letter by letter. Don't drop what the interface doesn't offer.

## What PowerPoint insists on

- **An equation in a shape or table** has to be in `mc:AlternateContent`, with a picture of it for older versions. The model has the shape itself, and its origin has the wrapper. Saving puts it back, adds one for a new equation and drops it with the last (`wrap_equations` in `crates/office-core/src/formats/pptx/write.rs`).
- **Markup pasted from another slide** names pictures as `media:<id>`, as relationship ids mean something else there. Saving relates them.
- **The order of what's in a slide** matters. See [what files say another way](office-compiler.md#what-files-say-another-way).
