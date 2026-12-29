# Sign and fill in PDFs

Put your signature on a PDF, fill in its form, and make a copy that others can't easily change.

## Make a signature

1. In the PDF's inspector, click **Add signature** under **Sign**.
2. Choose **Draw**, **Type** or **Picture**. With a picture, **Remove the paper** makes the white background see-through.
3. Click **Save signature**.

**Add initials** works the same way. Writan keeps up to six signatures and six sets of initials, on this computer only. A new one after that replaces the oldest. To remove one, click the × on it.

## Sign a page

Click a signature under **Sign**, then click the page where it goes. It's selected afterwards, so you can drag it into place or resize it from its corner.

If the PDF has its own signature field, it shows **Sign here**. Click it and your signature fills the field.

**Date** adds today's date the same way. **Check** and **Cross** are for boxes that are only drawn on the page and can't be clicked.

## Fill in a form

Click a field and type, or click a box to tick it. The **Form** section in the inspector shows how many fields are filled, and has:

- **Next empty**, which jumps to the next field you haven't filled in.
- **Show fields**, which tints every field so none gets missed.

Return enters what you typed, and Escape puts back what the field had. In a list that takes several answers, pick one to add it, and pick it again to take it off.

To fill in the same page twice, [duplicate it](pdf.md#rearrange-pages). The copy starts with the same answers, and changing them leaves the first page alone.

## Send a copy that can't be filled in again

**Save flattened copy…** makes the answers, signatures and marks part of the page, so they can't be selected or edited as fields and marks. It's under **Form**, or under **Page** when the PDF has no form. The PDF you have open stays as it was.

If the PDF has [layers](pdf.md#show-and-hide-layers), the copy opens with the same ones showing. Hidden layers are switched off but still in the file, so don't rely on this to remove something private.

## Limits

- Your signature is a picture on the page. Writan can't add a certificate (cryptographic) signature.
- Changing a PDF that already has a certificate signature makes that signature invalid. [Writan asks first](pdf.md#limits).
- Buttons and scripts in forms do nothing, so totals that a form works out by itself don't update.
- A form made only with Adobe's XFA format shows its placeholder page and can't be filled in.
- Some forms hold their answers both as ordinary fields and as XFA. Filling one in removes the XFA part when you save, and any calculations only that part had stop working in Adobe Acrobat.
- If your computer has no font for a letter you type, the answer is saved but that letter doesn't show. Writan tells you which one.
