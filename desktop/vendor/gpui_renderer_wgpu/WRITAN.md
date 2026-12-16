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

On Linux and FreeBSD the build script parses and validates the same four
shader variants that upstream builds at runtime. The binary embeds the
compressed Naga modules and loads them through wgpu's safe shader API.
Only the application's own shaders use this path. Keep both Naga pins in
sync with wgpu when upgrading. Serialized modules are internal to one build
and never read from documents, user settings or disk caches.

The Linux text backend now passes the selected variable weight through
cosmic-text shaping and Swash rasterization. Distinct weights have distinct
font IDs, so the glyph atlas can display regular and bold runs side by side.
Reset the scaler coordinates on every return to the default face.
