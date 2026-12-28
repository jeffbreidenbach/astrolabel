# astrolabel-core

The Rust library behind Astrolabel charts: self-locating halftone charts
whose printed hatching carries a position code, so a camera can tell
where on the chart it is looking, plus optional data payloads.

```rust
use astrolabel_core::{Chart, Image};

let [c, m, y, k] = Chart::new(5100, 6600).url("https://example.com").coverage(|_x, _y| [0.0, 0.0, 0.0, 0.25])?;

let photo = Image::rgb(width, height, &rgb_bytes);
let fix = photo.decode()?;
let payload = photo.payload(&fix);
```

Most people want the `astrolabel` command (`cargo install astrolabel`)
or the Python package `astrolabel-chart`. See
https://github.com/jeffbreidenbach/astrolabel.

Apache 2.0.
