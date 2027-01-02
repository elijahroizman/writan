# Omarchy

On [Omarchy](https://omarchy.org), Writan follows your Omarchy theme and fits its tiled windows.

## Follow the Omarchy theme

Writan uses the **Omarchy** theme until you pick another one. It takes the colors of your current Omarchy theme. When you switch theme in Omarchy, Writan changes with it.

With every theme, Writan uses Omarchy's monospace font and Hyprland's rounded corners.

To go back to it after trying another theme, choose **Omarchy** in **Settings › Appearance**.

## Close and resize the window

Writan has no window buttons on Omarchy. Close it with Hyprland's keys, Super+W by default. The window fits small tiles: see [small windows](tabs-and-windows.md#use-a-small-window).

## Change the launcher icon

With the Omarchy theme on, Writan's icon matches Omarchy's **Papercraft**, **Arcade** and **Cutout** icon sets. With any other Writan theme, or the **Original** set, you see Writan's own icon.

The drawings are `writan.svg.tpl` in the folder of each set, such as `~/.config/omarchy/icons/papercraft`:

- **To keep Writan's own icon**, delete the file. Writan won't put it back while you stay on the Omarchy theme.
- **To draw your own**, edit the file and delete the comment at its top. Writan then leaves it alone.

Omarchy 3 has no icon sets, so it always shows Writan's own icon.

## Update

`omarchy update` updates Writan with the rest of the system. The update button in Writan works too, without a password. See [Updating](updating.md#linux).

## Check spelling

Install a dictionary, such as `hunspell-en_us`. See [Fonts, spelling and right-to-left text](fonts-and-spelling.md#check-spelling).
