# GPUI 0.3.0

Source comes from the gpui package on crates.io at Zed commit
531fd5df2f7fb9c6f8406f885c5254dfa5755ba9. The manifest enables BMP, GIF, ICO, JPEG, PNG, TIFF and
WebP in the image crate. This avoids linking the extra decoders and Rayon
that GPUI requests on behalf of other applications. Writan has separate
handling for document formats and other image conversions.

The package excludes standalone examples, benchmarks and test fixtures.
Keep the upstream Apache 2.0 license. Recheck all supported image formats
when updating GPUI or adding an image decoder.


Use resvg and usvg 0.51 to share the shaping and font parsers with the
Linux text stack and PDF engine. The SVG resolver adapts the existing
system and bundled fonts, emoji preference and bounded fallback storage
to the split font selection and loading API. Resolve font keys against
the initial set of faces, before adding owned copies of system files.

Keep height estimates when invalidating list measurements. Previously the
initial layout discarded even explicit estimates, so a zero-overdraw list
with a tall first page could never scroll far enough to load the next page.
Items are still measured when they enter the viewport.
