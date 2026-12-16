GPUI's Linux backend uses notify-rust 4.19.0 (hoodie/notify-rust,
67a27808c2a6bd0e972529dc8ea162b271639c3f). The two XDG imports use zbus 6 names.
This copy omits the Windows backend, its dependency, and upstream test
targets. Cargo resolves target-specific dependencies even on platforms that
never build them. Only gpui_platform_linux uses this crate in Writan.
Keep the upstream MIT and Apache 2.0 licenses when refreshing it.
