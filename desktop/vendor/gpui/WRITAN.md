# GPUI 0.3.0

Source comes from the gpui package on crates.io at Zed commit
531fd5df2f7fb9c6f8406f885c5254dfa5755ba9. The source and build script
are unchanged. The manifest enables BMP, GIF, ICO, JPEG, PNG, TIFF and
WebP in the image crate. This avoids linking the extra decoders and Rayon
that GPUI requests on behalf of other applications. Writan has separate
handling for document formats and other image conversions.

The package excludes standalone examples, benchmarks and test fixtures.
Keep the upstream Apache 2.0 license. Recheck all supported image formats
when updating GPUI or adding an image decoder.
