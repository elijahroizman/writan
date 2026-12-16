# Linux desktop notifications

Based on notify-rust 4.18.2 from crates.io at hoodie/notify-rust commit
7841a687bea2212396a0c269ef1092b78ef3a270. Only gpui_platform_linux uses
this dependency in Writan. The XDG backend uses zbus 5.19, which the
desktop portals and accessibility stack already use. The Windows backend,
its dependency and upstream test targets are excluded. Keep the upstream
MIT and Apache 2.0 licenses when updating.
