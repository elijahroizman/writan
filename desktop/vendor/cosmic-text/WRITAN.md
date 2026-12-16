# Shared font stack

Based on cosmic-text 0.19.0 from crates.io at pop-os/cosmic-text commit
c24886c2471e5606587c46090cd25dbbf209186b. Keep the upstream MIT and
Apache 2.0 licenses.

Use the same fontdb, HarfRust and Skrifa versions as the SVG renderer.
HarfRust 0.16 owns a reference to the original font data. Pass its normalized
variation coordinates, shape plan and features to the in-place buffer API.
Omit upstream examples, tests and benchmarks. Remove this
patch once the renderer dependencies converge. Compare multilingual
shaping, ligatures and font fallback when updating.
