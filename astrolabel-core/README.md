# astrolabel-core

The Rust library behind Astrolabel charts: self-locating halftone charts
whose printed hatching carries a position code, so a camera can tell
where on the chart it is looking, plus optional data payloads. It holds
the code, the chart encoder and decoder, the region check and a
simulator.

Most people want the `astrolabel` command (`cargo install astrolabel`)
or the Python package `astrolabel-chart`. See
https://github.com/jeffbreidenbach/astrolabel.

Apache 2.0.
