# PowerPoint

Writan opens and edits PowerPoint presentations (`.pptx`), and saves them in the same format. The slide list is on the left, the slide in the middle with its speaker notes below, and the inspector on the right. See [File types](file-types.md) for older files, templates and files with macros.

The inspector changes with what's selected. Click an empty part of the slide to see the settings of the slide itself on **Main**. **Insert** has everything to add, and **Design** is about the whole presentation. Less common blocks, such as **Effects**, **Link** and **Alt text**, are hidden at first: right-click the inspector to show them.

## Add and arrange slides

- **Add one:** click **+** above the slide list and pick a layout, or press ⇧⌘N (Ctrl+M on Windows and Linux) for a slide with the same layout as the current one.
- **Move one:** drag it in the slide list.
- **Pick several:** ⌘-click them, or ⇧-click for all in between. The inspector then changes them together.
- **Copy to another presentation:** pick the slides, copy them, then click a slide in the other presentation and paste. They go after it.
- **Duplicate, hide or delete:** right-click a slide. A hidden slide stays in the file, and is left out of the slideshow, print and PDFs.
- **See older versions of one slide:** right-click it and pick **History**.

Pasted slides take on the look of the presentation they're pasted in, on the layout with the same name or else the closest one. Everything on them comes along, with their notes, animations and transitions. A link to another slide goes along if that slide was copied too.

To give a slide another layout, choose it from the list under **Slide** in the inspector.

## Group slides in sections

1. Right-click the slide where the section should start and pick **Add section**.
2. Type its name and press Enter.

Click a section's heading to pick its slides, or the arrow beside it to fold them away. Drag the heading to move the whole section. Drag a slide under another heading to put it in that section.

Right-click the heading to rename or remove the section. **Remove section** keeps the slides, and they join the section before it. **Delete section and slides** deletes them too.

## Write on a slide

**Insert › Text box** adds a text box. Double-click text to change it, and press Esc when you're done. If you select a box and start typing, what you type replaces all its text. In a table, Tab goes to the next cell.

In a list, Tab at the start of an item moves it a level in, and ⇧Tab a level out. **Increase indent** and **Decrease indent** in the inspector do the same from anywhere in it.

Text you paste on a slide gets a text box of its own. If a shape or text box is selected, it goes at the end of the text there instead.

It keeps its formatting, from another slide, a Word document, a web page or another app: bold, italic, underline, color, size, font, lists and links. Between slides, whatever wasn't set on the text itself follows the box you paste in. Press ⇧⌘V (Ctrl+Shift+V) to paste only the words.

**Text** in the inspector formats the selected words, or all the text of the selected objects. **Spacing and columns**, a hidden block, has superscript, line spacing, space between paragraphs, and columns for a text box.

You can also use the [format painter](format-painter.md), [insert equations](equations.md), and [find and replace](find-and-replace.md) text on all slides and in their notes.

## Speaker notes

Type notes in the box under the slide. They show in [presenter view](presenting.md), not on the slides. The note button in the bar at the bottom hides the box. In a short window it's hidden until you click that button.

## Comment on a slide

A comment can be on the slide, an object, some words or a table cell.

1. Select what it's about. With nothing selected, the comment is on the slide.
2. Press ⌥⌘A (Ctrl+Alt+M on Windows and Linux), or right-click and pick **Add comment**.
3. Write it and click **Comment**.

**Comments** in the inspector lists the slide's comments, to answer, resolve or delete. You can edit the ones signed with your name.

Each comment has a mark with its author's initials on the slide. Click it to open the comment, or drag it out of the way. The slide list marks slides with open comments. The marks don't show in the slideshow, in print or in a PDF, and a copy of a slide starts without comments.

## Link an object

Select a shape, text box, line or picture, and use **Link** in the inspector, which you show by right-clicking it. **On click** says what a click on it does in the slideshow: open a web address, go to another slide, or end the show. A link to a slide follows that slide when you move it.

Tables, charts and groups can only open a web address. For ready-made buttons, use the **Action buttons** in **Insert › Shape**.

## Limits

- Pasted slides can't keep the look of the presentation they're from.
- Slides can be copied between presentations open in Writan, not to or from PowerPoint.
- Only the words of speaker notes are copied with a slide, not pictures added on its notes page in PowerPoint.
- More than 16 MB of copied slides, such as ones with a long video, can only be pasted while their presentation is open.
- A table pasted from a web page or another app becomes text with tabs between the cells. Pictures in the text are left out.
- Text in a group can't be edited until you ungroup it.
- Only whole objects can be given a link. Links on words from PowerPoint are kept and work in the slideshow, but can't be added or changed.
- Reactions and assigned tasks from PowerPoint show on comments, but can't be added or changed.
- PowerPoint shows a comment on a table cell as one on the whole table.
- A presentation with the older kind of comments keeps them until you resolve one, or put one on an object. All of them are then saved as the kind PowerPoint reads since 2021.
