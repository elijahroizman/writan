# Linux platform integration

Based on gpui_platform_linux 0.3.0 from crates.io at Zed commit
531fd5df2f7fb9c6f8406f885c5254dfa5755ba9. Keep the Apache 2.0 license.

The upstream platform stores Zed GitHub account credentials through oo7.
Writan has no callers for that interface. The Linux implementation returns
no saved account and rejects writes and deletions. A future feature using
this interface will need a Writan-specific service name. Pairing and shared
documents use the Writan services crate independently.

Omitting oo7 and using the same D-Bus version for notifications and desktop
portals removes a second D-Bus client and portal library from the binary.
