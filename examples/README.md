# examples — host simulation vs embedded binaries

This directory holds `std` host binaries used to develop and validate the
`no_std` firmware algorithms **before** any hardware exists. The software-first
workflow is:

1. Write the algorithm in a firmware crate (`tpt-biosig-*`), tested with
   `#[cfg(test)]` unit tests on the host.
2. Drive it from a host-sim binary here with synthetic signals to sanity-check
   end-to-end behaviour (BPM, SpO2, vein topology, EIT maps, …).
3. Only once the numbers look right, port the driver into `tpt-biosig-hal` and
   run it on the ESP32 target.

## `host-sim`

A single-binary tour of the pipelines:

- Builds a synthetic PPG waveform, runs `PpgProcessor`, prints BPM / SpO2.
- Synthesizes a 32×32 NIR frame with a hand-drawn vein, runs the Phase 5
  pipeline (preprocess → Sauvola segment → morphology → Zhang-Suen
  skeletonize) and prints the vessel topology.

Run with:

```sh
cargo run -p host-sim
```

Embedded counterparts (Phase 10) are **not** here yet: they will live in
`tpt-biosig-hal` and be flashed to the ESP32-S3 (imaging/ultrasound) and
ESP32-C6 (sensors) targets defined in `.cargo/config.toml`.
