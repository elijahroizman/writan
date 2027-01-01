# Appearance

Choose light or dark, a color theme, and whether documents turn dark too. It's all in **Settings › Appearance**.

Themes change colors. The font, text size, corners and controls always match your system: a Mac, Windows, Omarchy or another Linux desktop.

## Choose light or dark

Pick **System**, **Light** or **Dark**. ⇧⌘L switches between light and dark from anywhere.

## Choose a theme

Click a theme's name to use it for light and dark. Click one of its two circles to use it for only light or only dark, so you can pair two themes.

To change theme without opening Settings, press ⌃⌘T on a Mac or Ctrl+Alt+A on Windows and Linux.

On Windows, the **Writan** theme uses your Windows accent color, and changes when you change it.

If a theme's text would be hard to read, Writan uses the nearest shade that isn't. Scrollbars too, except on Windows, where they're Windows' own.

## Keep pages white in dark mode

In dark mode, Word, PowerPoint, Excel and PDF pages turn dark too, and their colors change so you can read them. Only the screen changes. Saving, printing, exporting and sharing use the real colors.

- To see how a page will print, click the half-filled circle in the bar under the document. Click it again to go back.
- To keep every page white, turn off **Dark pages in dark mode**.
- To keep only PDFs white, turn off **Dark PDF pages**.

Pictures keep their colors. Scanned PDF pages and slides with a dark or picture background stay as they are.

## Add a theme

Click **Add theme**, then search for one, such as Dracula or Nord. The results are openly licensed VS Code themes from [Open VSX](https://open-vsx.org).

**Choose files…** in the same window takes a theme exported from Writan or T3 Code, or a VS Code color theme.

## Make your own

**Create theme** starts from a copy of the theme you're using, and the whole window shows your changes as you make them.

1. Pick an accent, and a tone for light and one for dark. The other colors follow from those.
2. Turn on **Every color** to set single colors. Click the pointer button and then anything in Writan to find its color.
3. Use **Custom CSS** for what colors can't change. It can't load files from the internet.

A theme's **⋯** menu edits, duplicates, exports or deletes it.

## Use theme files

**Show folder** (**Show in Finder** on a Mac) opens the themes folder. A theme saved there as `<name>.json` shows up in Settings at once:

```json
{
  "name": "Dusk",
  "accent": "#7aa2f7",
  "light": "#dfe3f5",
  "dark": "#1a1b26",
  "variants": { "dark": { "panel": "#16161e", "page": "#202124" } }
}
```

`variants` sets single colors, and `page` is the color of dark pages.

For a background picture, put one with the same name beside the file, such as `dusk.jpg`, up to 16 MB. Then show it from the theme's `css` with `var(--theme-background-image)`.

## Ask an agent

An agent [connected to Writan](ai-agents.md) on this computer can make a theme and switch to it. Ask, for example, "give Writan a solarized theme". For changes that go beyond colors, see [Custom interface](custom-interface.md).

## Change the app icon

**App icon** has **Dark**, **Accent** and **Light**. **Accent** takes the theme's accent color. GNOME's dock can take ten seconds to show the new icon.
