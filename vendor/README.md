# Vendored crates

- `rustypipe/`: rustypipe 0.11.4 (GPL-3.0) from crates.io, with one change in
  `src/util/visitor_data.rs` (`new_visitor_data`): a failed request returns an error instead of
  `unwrap()`. With `panic = "abort"` the panic killed Wavy whenever that request failed (no network,
  a dropped connection). Remove this folder and the `[patch.crates-io]` entry in `Cargo.toml` once a
  release fixes it.
