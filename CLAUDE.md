# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project overview

`tpt-biosig` is a privacy-first, `no_std` Rust workspace that turns an ESP32-S3/ESP32-C6 edge
device into a DIY multi-modal biosensing "tricorder": PPG/SpO2, ECG/EMG, NIR vein imaging,
bioimpedance (BIA/EIT), ultrasound (beamforming/B-mode/Doppler), eye tracking, and sensor fusion
into a shared spatial/temporal frame. See `spec.txt` for the full design doc and `todo.md` for the
authoritative phase-by-phase progress checklist — check `todo.md` before assuming a feature is
implemented; doc comments in a crate's `lib.rs` describe the intended design and can be ahead of
what's actually wired up.

Core principles (from `spec.txt`) that should guide any change:
- **Data sovereignty**: zero telemetry; data never leaves the local network unless the user
  explicitly encrypts and routes it.
- **Strict `no_std` / `no_alloc`** on all firmware crates for deterministic, low-power execution.
- **From-scratch math/DSP**: no `libm`/`std` float transcendentals in firmware code — everything
  goes through `tpt-biosig-math::scalar`.
- **Physics-domain separation**: crates are organized by underlying physics (optical,
  electromagnetic, acoustic), not by feature.
- **Hardware agnosticism**: sensor/AFE access goes through `embedded-hal` traits and the
  `tpt-biosig-core` sensor traits, never hard-coded to a specific chip outside `tpt-biosig-hal`.
- **FHIR R5 interoperability** for exported data.

The system is three tiers: **Edge firmware** (ESP32-S3 compute node + ESP32-C6 low-power co-pilot,
all crates except gateway/dashboard) → **Gateway** (`tpt-biosig-gateway`, a std Rust daemon on a
Pi/home server that ingests `postcard`-framed `BiometricPacket`s over BLE/Wi-Fi and writes them to
SQLite or InfluxDB) → **Dashboard** (`tpt-biosig-dashboard`, an Axum backend + WASM frontend for
visualization/FHIR export).

## Commands

The workspace is under active, non-linear development — **`cargo check --workspace` is not
guaranteed to pass at any given time.** Prefer per-crate commands and check `todo.md`'s Progress
Log for which crates currently compile before debugging a failure as if it were your own change.

```sh
cargo check -p tpt-biosig-<crate>            # fastest sanity check for one crate
cargo test -p tpt-biosig-<crate>             # run a crate's host-side tests
cargo test -p tpt-biosig-<crate> <test_name> # run a single test by name (substring match)
cargo test --workspace --exclude tpt-biosig-hal  # intended CI shape once everything compiles
cargo clippy --workspace -- -D warnings
cargo fmt
```

Firmware crates only build/test on the host today (`no_std` is asserted via `#![cfg_attr(not(test),
no_std)]`, so `cargo test` pulls in `std` while `cargo build --release` does not). There is no
`.cargo/config.toml` or ESP toolchain wired up yet — cross-compiling to `xtensa-esp32s3-none-elf` /
`riscv32imac-unknown-none-elf` is Phase 10 work and not currently possible out of the box.

`Cargo.lock` is gitignored; expect it to be regenerated locally/in CI rather than pinned.

## Architecture

### Dependency graph (must stay acyclic)

```
tpt-biosig-core   (data models, sensor traits, FHIR mappings — no deps on domain crates)
tpt-biosig-math   (from-scratch linear algebra / FFT / solvers — no deps on anything above)
        │
        ▼
tpt-biosig-dsp    (filters, peak/zero-cross detection, envelopes, Hilbert — depends on math only)
        │
        ▼ (each depends on core + math + dsp, and NOT on each other)
tpt-biosig-optical | tpt-biosig-bioelectric | tpt-biosig-acoustic | tpt-biosig-impedance | tpt-biosig-vision
        │
        ▼
tpt-biosig-fusion  (combines outputs of the domain crates into one spatial/temporal frame)
        │
        ▼
tpt-biosig-link → tpt-biosig-gateway → tpt-biosig-dashboard
tpt-biosig-hal (sensor/AFE drivers — depends on core + math + embedded-hal; consumed by firmware binaries, not by other crates)
```

`tpt-biosig-dsp` depending on nothing but `math`, and never on the domain crates, is a deliberate
invariant (see "Open Architectural Decisions" in `todo.md`) — don't introduce a dependency from
`dsp` back into `optical`/`bioelectric`/`acoustic`/etc.

### The `no_std` test pattern

Every firmware crate follows the same shape — replicate it exactly when adding a new module or
crate:

```rust
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;
```

Production builds are `no_std`/`no_alloc`: all storage is fixed-size arrays, const generics
(`Matrix<T, N, M>`, `Vector<T, N>`), or `heapless` collections — never `Vec`/`Box`/`String` outside
`#[cfg(test)]` code or the std-only gateway/dashboard crates. `#![forbid(unsafe_code)]` is present
on every crate except `tpt-biosig-hal`, where hardware register access requires documented
exceptions.

### Data flow and the wire format

`tpt-biosig-core::raw::BiometricPacket` is the tagged enum every modality serializes into. A
typical pipeline (e.g. PPG): HAL driver reads raw sensor values → wraps in a `*RawSample` type from
`tpt-biosig-core` → the domain crate's processor (e.g. `PpgProcessor`) runs it through `dsp`
filters/peak detection → `tpt-biosig-link` `postcard`-encodes the result as a `BiometricPacket` →
transmitted over BLE GATT or MQTT → `tpt-biosig-gateway` decodes and writes it to a `StorageBackend`
(in-memory / SQLite / InfluxDB, chosen via Cargo feature flags) → `tpt-biosig-dashboard` reads
through the gateway's storage layer to serve REST/WebSocket/FHIR export.

`tpt-biosig-dashboard`'s `sqlite`/`influxdb` Cargo features simply forward to
`tpt-biosig-gateway`'s features of the same name — the dashboard has no storage logic of its own,
it delegates to the gateway's `StorageBackend` trait.

### Crate responsibilities

| Crate | Responsibility |
|---|---|
| `tpt-biosig-core` | Raw sample/spatial types, sensor traits (`PpgSensor`, `ImuSensor`, ...), FHIR R5 mappings, `BiometricPacket` |
| `tpt-biosig-math` | From-scratch `Matrix`/`Vector`, `Complex32`, custom `sin`/`cos`/`exp`/`ln`/`sqrt`/`atan2` (`scalar` module), radix-2/4 FFT, LU/QR/SVD, Newton-Raphson/CG solvers |
| `tpt-biosig-dsp` | Biquad/FIR/moving-average filters, peak & zero-crossing detection, AC/DC separation, envelope detection, FFT-based Hilbert transform, window functions |
| `tpt-biosig-optical` | PPG processing (BPM/SpO2) |
| `tpt-biosig-bioelectric` | ECG (Pan-Tompkins R-peak, HRV) and EMG processing |
| `tpt-biosig-acoustic` | PCG, delay-and-sum beamforming, B-mode image pipeline, Doppler |
| `tpt-biosig-impedance` | BIA (Cole-Cole, body composition) and EIT reconstruction (back-projection/NOSER/Newton-Raphson) |
| `tpt-biosig-vision` | Eye tracking (pupil centroid, gaze), optical flow |
| `tpt-biosig-fusion` | Coordinate transforms, calibration, temporal alignment, volumetric reconstruction, multi-modal overlay across all the above |
| `tpt-biosig-link` | `postcard` framing, BLE GATT UUIDs, MQTT topic conventions, compression |
| `tpt-biosig-hal` | Concrete sensor/AFE drivers (MAX30102, AD8232, MPU6050, AD5940, ...) behind `embedded-hal` |
| `tpt-biosig-gateway` | Std ingestion daemon: BLE/Wi-Fi listeners, `StorageBackend` (SQLite/InfluxDB), config |
| `tpt-biosig-dashboard` | Axum REST/WebSocket backend + FHIR export, delegates storage to the gateway |

### Workspace conventions

- Shared dependency versions and the release profile (`opt-level = "s"`, `lto = true`,
  `codegen-units = 1`, `panic = "abort"`) live in the root `Cargo.toml`'s `[workspace.dependencies]`
  / `[profile.release]` — add new shared deps there, not per-crate, unless a dependency is
  genuinely specific to one crate (e.g. `axum` in the dashboard).
- Per-crate `Cargo.toml`s pull shared fields via `*.workspace = true`.
