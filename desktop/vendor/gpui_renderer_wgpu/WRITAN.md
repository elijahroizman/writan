Based on gpui_renderer_wgpu 0.3.0 from crates.io, upstream commit
531fd5df2f7fb9c6f8406f885c5254dfa5755ba9. Apache 2.0, see LICENSE-APACHE.

Writan specializes the quad pipelines for solid backgrounds and solid borders.
This avoids compiling gradient color interpolation and perimeter dashing on the
first draw with a software Vulkan driver. Any batch using those features takes
the original path. Keep the two entry points in sync when updating GPUI.

CPU adapters use painter order without the opaque prepass and grayscale
glyph antialiasing. A virtual display has no reliable LCD stripe order. This
also removes two pipelines from the first frame on a software renderer.
Hardware adapters retain subpixel rendering and the depth prepass.
