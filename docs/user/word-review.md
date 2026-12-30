# Comments, changes and forms in Word

Comments, tracked changes and editing restrictions are all under **Comments** in the inspector. They're saved the way Word saves them. The first time you comment or track a change, Writan asks for the name to sign it with.

## Comment on text

Select the text, which can run over several paragraphs, and press ⌥⌘A (Ctrl+Alt+M on Windows and Linux). Type the comment in the inspector.

- Rest the pointer on highlighted text to read its comment, or click it to find it in the inspector.
- Reply to a comment, resolve it or delete it there. Resolving takes the highlight away and keeps the comment.

## Track changes

Turn on **Track changes**. From then on, new text is underlined and deleted text struck through in each author's color, and lines with changes have a bar beside them. The setting is saved in the document, so it's on for the next person too.

The list shows every change. Click one to see it on the page, and accept or reject it with its two buttons, or use **Accept all** and **Reject all**.

**Show markup** hides the marks, so you can read the text as it would be with everything accepted. The changes are still in the file.

These aren't recorded:

- changes to styles, and to how a list is numbered
- moving, sizing or recoloring pictures and shapes
- adding or removing a form control
- updating a table of contents or an index

## Make a form to fill in

1. Put the caret where the answer goes and pick **Form control** under **Breaks and forms**, a block you show by right-clicking the inspector: text, check box, drop-down list, combo box, date or picture.
2. In the inspector, set its title and placeholder, and for a list its choices, one on each line.
3. Set **Editing** to **Fill in forms only**, so people can't change the rest.

**Can't be deleted** and **Contents can't be edited** lock a single control. **Remove control** takes it away and keeps what's in it.

To fill in a form, click a check box, pick from a list, choose a date in the inspector, or type over the placeholder.

## Limit what people can change

**Editing** sets what the document allows, in Word too. Right-click the inspector and pick **Editing restrictions** to show it:

| Setting | What people can do |
| --- | --- |
| **Unrestricted** | Anything |
| **Track all changes** | Edit, with every change recorded. Nobody can accept or reject any. |
| **Comments only** | Comment |
| **Fill in forms only** | Fill in form controls |
| **Read only** | Read |

You can add a password that's needed to change the setting again. To leave some text open under **Comments only** or **Read only**, select it first and check **The selected text can still be edited**.

Writan follows these limits in files from Word, for everyone in a [shared document](sharing.md) and for [AI agents](ai-agents.md). When an edit isn't allowed, a note says why.

**This isn't encryption.** Other apps may ignore it. To keep people from opening a file, [give it a password](file-types.md).

## Limits

- You can't comment in headers, footers, footnotes or text boxes, or edit a comment you've posted.
- You can't undo past the moment you restricted a document.
- The page doesn't show which parts of a restricted document are open.
- Word can leave parts open for named people. Writan keeps those exceptions, but treats the parts as closed for everyone.
- Filling in a control that Word links to the file's data or properties breaks that link.
