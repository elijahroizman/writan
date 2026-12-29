# Fonts, spelling and right-to-left text

How Writan shows a document's fonts, checks its spelling, and handles Hebrew and Arabic.

## When you don't have a document's font

Writan uses the font if your computer has it. If not, it uses one that comes with Writan. For these, the replacement has the same letter widths, so lines break where they do in Office:

| Font | Shown in |
| --- | --- |
| Calibri | Carlito |
| Cambria | Caladea |
| Arial, Helvetica | Liberation Sans |
| Arial Narrow | Writan Sans Narrow |
| Times New Roman | Liberation Serif |
| Courier New | Liberation Mono |

Any other missing font shows in the closest of these, and lines can break in other places. [Check layout](layout-check.md) lists the missing ones. Installing the font fixes it.

An exported PDF contains the fonts you see, so it looks the same on other computers.

## Check spelling

Misspelled words get a red wavy line wherever you type. Right-click one for corrections, or choose:

- **Ignore Spelling** to leave the word alone until you quit Writan.
- **Learn Spelling** to add it to your dictionary.

Writan uses your computer's own spell checker and language. In Excel, a cell is checked while you type in it, and formulas aren't. In LaTeX, commands, math and comments are left alone.

### If nothing is underlined

- **Linux**: install a Hunspell dictionary for your language, such as `hunspell-en-us` (Debian, Ubuntu) or `hunspell-en_us` (Arch).
- **Windows**: some regional languages, such as Australian English, need their **Basic typing** feature in Windows Settings. Without it, Writan uses another English dictionary.

On Windows and Linux, Hebrew and Arabic words are checked only when that's the language you've set.

## Write right to left

Hebrew, Arabic and other right-to-left text shows the right way round in Word, PowerPoint and Excel, also when it's mixed with English.

In Word, typing Hebrew or Arabic in an empty paragraph makes that paragraph run right to left. To change it yourself, use **Left-to-right paragraph** and **Right-to-left paragraph** under **Paragraph** in the inspector.

PowerPoint and Excel show right-to-left paragraphs and sheets as the file has them.
