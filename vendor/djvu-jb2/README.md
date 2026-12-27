djvu-jb2 0.46.0 from crates.io, without its tests and with one change: `MAX_PIXELS` in `src/image.rs` is 128 instead of
64 million pixels. Pages of old registers, scanned at 600 dpi, are larger than the original allows.

When a later version of djvu-rs opens them, delete this folder and `[patch.crates-io]` in Heartwood's Cargo.toml.
