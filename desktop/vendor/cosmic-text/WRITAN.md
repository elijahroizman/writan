# Shared font stack

Based on cosmic-text 0.19.0 from crates.io at pop-os/cosmic-text commit
c24886c2471e5606587c46090cd25dbbf209186b. Keep the upstream MIT and
Apache 2.0 licenses.

Use the same fontdb, HarfRust and Skrifa versions as the SVG renderer.
The shaping call passes the existing shape plan and features through
ShapeOptions. Omit upstream examples, tests and benchmarks. Remove this
patch once the renderer dependencies converge. Compare multilingual
shaping, ligatures and font fallback when updating.
