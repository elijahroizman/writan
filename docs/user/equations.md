# Equations

Type an equation in LaTeX and Writan lays it out as real math. In Word documents and presentations it's saved as an Office equation, so Word and PowerPoint can edit it too.

## Add an equation in Word or PowerPoint

1. Press ⌥=, or pick **Insert › Equation** in the inspector.
2. Type the LaTeX, such as `\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}`. The preview follows as you type, and the buttons below the field add common parts.
3. Pick **Inline** for math in a sentence, or **Display** for a line of its own.
4. Set the size and color, then press ⌘Enter.

In Word, you can select LaTeX that's already in the text and press ⌥= to turn it into an equation.

## Change an equation

Double-click it, or select it and click **Edit equation** in the inspector. That also works for equations made in Word or PowerPoint, which open written out as LaTeX.

## Number an equation

In Word, select it and use **References › Caption** with the label **Equation**. You can then [refer to it](word-references.md#refer-to-something-else-in-the-document) by number.

## Write equations in Markdown

| | In a line | On its own line |
| --- | --- | --- |
| Dollar signs | `$x^2$` | `$$x^2$$` |
| Brackets | `\(x^2\)` | `\[x^2\]` |

A price such as "$5 and $10" stays text. See [Markdown](markdown.md). Whole LaTeX documents are compiled by TeX instead: see [LaTeX](latex.md).

## What LaTeX works

Most everyday math does, with amsmath's environments, your own `\newcommand` macros, and chemistry with `\ce{…}`. A command Writan doesn't know shows in red.

## Limits

- Every equation is drawn in one font, Latin Modern Math. One set in Cambria Math looks different here than in Word.
- A long equation doesn't break onto a second line. Split it yourself with `aligned` or `split`.
- In PowerPoint text, an equation with words beside it stays in the line, also when you pick **Display**. One in a group opens once you ungroup it.
- Editing an equation from Word or PowerPoint replaces it, so formatting that LaTeX can't express is lost, such as a different font on part of it.
- `\cancelto` reaches Word as a struck-out term, without its value.
- `\href`, `\class`, `\style` and `\toggle` show their content without the link, style or switching.
- `\ce` handles common formulas, charges, states and arrows, not all of mhchem.
- Equations can't be added in Excel.
