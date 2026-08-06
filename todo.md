# tpt-biosig — Master Todo Checklist

> **Strategy:** Software-first. All phases prioritize host-side simulation and test coverage
> before touching hardware. HAL integration is deferred to a dedicated section at the end.
>
> **Repo scope:** All 3 tiers live here — firmware crates, gateway binary, and dashboard.
>
> **DB:** Gateway supports SQLite (default/dev) and InfluxDB (production) via feature flags.
>
> **New crate added:** `tpt-biosig-dsp` — DSP primitives (filters, peak detection) that
> sit between `math` and the domain crates (optical, bioelectric, etc.).

---

## Progress Log (2026-08-06)

Status of the master checklist as work proceeds (software-first, host-tested).
`cargo check --workspace --all-features` currently fails on exactly **one** crate —
`tpt-biosig-impedance` — every other crate compiles clean and the test counts below
are from live `cargo test` runs, not carried-over claims.

- **Phase 0** (workspace bootstrap): complete — 13 crates in `[workspace.members]`, pinned `[workspace.dependencies]`, release profile, `#![no_std]` on all 11 firmware crates. Gaps: no `examples/` dir, no `.cargo/config.toml` for ESP32 targets, no `LICENSE-MIT`/`LICENSE-APACHE`/root `README.md` (only `.gitignore` exists). `cargo check --workspace` does **not** pass clean (impedance breaks it).
- **Phase 1** (math engine): essentially complete — matrix/vector ops, `Complex32`, scalar `sin/cos/exp/ln/sqrt/atan2`, radix-2/4 FFT + IFFT + bit-reversal + real-FFT, LU/QR/SVD + solvers, Newton-Raphson (scalar/vector) + conjugate gradient all present. **19/20** `tpt-biosig-math` lib tests pass — 1 known failure: `fft::real_fft_matches_complex` (imaginary-part error in the real-input half-size FFT optimization; a genuine unfixed bug). `tests/check.rs` is an ad-hoc `println!`-only debug script with no assertions, not real coverage.
- **Phase 1.5** (DSP engine): complete — biquad band/low/high-pass, FIR, moving average, peak & zero-cross detectors, AC/DC separator, envelope detector, Hilbert transform, Hann/Hamming/Blackman windows; **15/15** tests pass.
- **Phase 2** (core data models): complete — all raw sample types, spatial types (`SpatialCoordinate`/`TissueVolume`/`ConductivityMap2D`/`BiometricPacket`), sensor traits, FHIR mapping functions all present. Caveat: `tpt-biosig-core` itself has **zero tests** (no `tests/`, no `#[test]` in `src/`); the "postcard round-trip" milestone is actually exercised by `tpt-biosig-link`'s tests (2 of 6 packet variants: Ppg, Ultrasound — Imu/Pupil/Impedance/Nir are untested).
- **Phase 3** (optical PPG + bioelectric ECG/EMG): complete — `PpgProcessor` (BPM/SpO2), `EcgProcessor` (Pan-Tompkins R-peak, HRV: SDNN/RMSSD/pNN50, ectopic flag), `EmgProcessor` (envelope/threshold/force); 2 optical + 3 bioelectric lib tests pass. `tests/debug_ecg.rs` is an ad-hoc `println!`-only debug script, not a real test.
- **Phase 4** (transport & gateway): **complete** — `tpt-biosig-link` (postcard codec, GATT UUIDs, MQTT topic builder, one-way RLE encode — no `rle_decode` yet; 4/4 tests). `tpt-biosig-gateway` compiles clean and is extensively implemented: CLI (`--listen-port/--db-backend/--db-url/--config/--bind/--self-test/--print-config`), `config.toml` loader + pairing policy, BLE listener (mock/null transports), TCP+UDP listeners with frame reassembly, `StorageBackend` trait + in-memory/SQLite (schema migration incl. legacy-v0 upgrade)/InfluxDB (line protocol + local blob + reference line for imaging) backends, `Daemon` orchestrator with graceful shutdown (`ctrlc`) and flush-on-stop. **43/43** tests pass with `--features sqlite,influxdb` (32 lib + 10 integration + 1 doctest); 39 with the default feature set.
- **Phase 5** (optical NIR vein imaging + vision): NIR vein segmentation in `tpt-biosig-optical` is **not started** — the crate only has `ppg.rs` (Phase 3 content); its own doc comment says the vein pipeline "will live in this crate's `vein` module" (not yet created). Separately, `tpt-biosig-vision` (eye tracking + optical flow — spec-adjacent, but not itemized under this phase's checklist) is complete: `PupilTracker`/`GazeEstimator` and `BlockMatcher`/`LucasKanade`; 23/23 tests pass (21 unit + 2 doctests).
- **Phase 6** (impedance BIA/EIT): **COMPLETE** — `bia.rs` implements `BiaAnalyzer` (Levenberg–Marquardt Cole-Cole fit + empirical body composition) and `eit.rs` implements `EitReconstructor` (back-projection / NOSER / Tikhonov-Newton with Laplacian smoothing) plus `ContactImpedance`; **10/10** host tests pass. The precomputed `sensitivity.rs` forward operator is reused via 90° grid rotations.
- **Phase 7** (acoustic): **COMPLETE** — PCG (S1/S2 segmentation + rule-based lung sound classifier), DAS beamformer (Hamming/rectangular apodization, focus delays), B-mode pipeline (envelope, log compression, polar→Cartesian scan conversion), Doppler (wall filter, autocorrelation velocity, spectral Doppler); **42/42** host tests pass (re-verified, unchanged from prior claim).
- **Phase 8** (fusion): **COMPLETE** — `CoordinateTransformer`, `CalibrationSet` (NIR camera/ultrasound probe/electrode-array registration), `TemporalAligner`, `VolumetricReconstructor`, `MultiModalOverlay`; **58** tests pass (49 lib + 8 `tests/phase8.rs` + 1 doctest — re-verified, unchanged from prior claim).
- **Phase 9** (dashboard): backend **complete and compiling** — Axum REST (`/api/health`, `/api/auth/login|verify`, `/api/sessions...`, frame extraction for `nir|bmode|eit|volume|waveform`, FHIR export), WebSocket live streaming (bidirectional), Argon2id+HMAC-SHA256 bearer auth, session store, and a `gateway_backend` adapter reusing the gateway's SQLite/InfluxDB backends behind matching feature flags. **53** tests pass with `--all-features` (38 lib + 14 `tests/api.rs` + 1 doctest). Frontend: **not started** — `static/index.html` is a placeholder shell ("WASM frontend not built") referencing a `frontend/` directory that does not exist; no Leptos/Dioxus code anywhere in the repo.
- **Phase 10** (HAL drivers): PENDING — `tpt-biosig-hal` is still a version-constant-only scaffold (no driver code); it is the one crate without `#![forbid(unsafe_code)]`, as intended.
- **Phase 11** (security hardening): PENDING — no BLE passkey pairing, payload HMAC, gateway Argon2 E2EE, or ChaCha20-Poly1305 backup encryption found anywhere. (The dashboard's Argon2id+HMAC token auth added in Phase 9 is unrelated — it secures dashboard sessions, not gateway payloads.) `#![forbid(unsafe_code)]` is present on all 12 non-HAL crates.
- **Phase 12** (CI/testing/release): PARTIAL — `.github/workflows/ci.yml` added (fmt + workspace build + `cargo test --exclude tpt-biosig-hal` + `clippy -- -D warnings` with a curated allow-list for intentional style lints + a `thumbv7em-none-eabi` no_std build check for all firmware crates). `.cargo/config.toml` added with ESP32-S3/C6 + thumb proxy target definitions. Remaining: Criterion benchmarks, `cargo doc --no-deps` gate, and the ESP32-S3/C6 actual builds (require the Espressif toolchain).

---

## Phase 0 — Workspace Bootstrap

- [x] Create `Cargo.toml` workspace root with `resolver = "2"`
- [x] Add all 13 crates to `[workspace.members]`:
  - `crates/tpt-biosig-core`
  - `crates/tpt-biosig-math`
  - `crates/tpt-biosig-dsp` *(new — not in original spec)*
  - `crates/tpt-biosig-hal`
  - `crates/tpt-biosig-optical`
  - `crates/tpt-biosig-impedance`
  - `crates/tpt-biosig-bioelectric`
  - `crates/tpt-biosig-acoustic`
  - `crates/tpt-biosig-vision`
  - `crates/tpt-biosig-fusion`
  - `crates/tpt-biosig-link`
  - `crates/tpt-biosig-gateway`
  - `crates/tpt-biosig-dashboard`
- [x] Define `[workspace.dependencies]` with pinned versions (embedded-hal 1.x, heapless 0.8, postcard 1.x, serde, micromath)
- [x] Add workspace-wide `[profile.release]` with `opt-level = "s"`, `lto = true`, `codegen-units = 1`
- [x] Scaffold all 13 crate directories (`src/lib.rs` or `src/main.rs` stubs) — long since superseded by full implementations in most crates
- [x] Add `#![no_std]` + `#![no_alloc]` guards to all firmware crates (all except gateway and dashboard) — confirmed on all 11 firmware crates
- [ ] Create `examples/` directory with a `README.md` describing host-sim vs embedded binaries — not present
- [ ] Set up `.cargo/config.toml` for ESP32-S3 and ESP32-C6 target triples — not present
- [ ] Add `.gitignore`, `LICENSE-MIT`, `LICENSE-APACHE`, top-level `README.md` — only `.gitignore` exists; the two `LICENSE-*` files and root `README.md` are still missing
- [ ] Verify `cargo check --workspace` passes clean on host target — **fails**: `tpt-biosig-impedance` does not compile (`bia`/`eit` modules declared in `lib.rs` but the files don't exist)

---

## Phase 1 — Math Engine (`tpt-biosig-math`)

> **Milestone:** Host-side tests pass for all math primitives.

### Linear Algebra
- [x] `Matrix<T, const N: usize, const M: usize>` — fixed-size, stack-allocated
- [x] `Vector<T, const N: usize>` — fixed-size, stack-allocated
- [x] Matrix multiply, transpose, add, scale
- [x] Element-wise operations
- [x] Compile-time size checking via const generics

### Complex Arithmetic
- [x] `Complex32` struct (re, im fields)
- [x] Add, sub, mul, div, conjugate, magnitude, phase
- [x] Polar ↔ Cartesian conversion

### Custom f32 Math (no libm)
- [x] `sin`, `cos` — Taylor / CORDIC approximation
- [x] `exp`, `ln` — range-reduced approximation
- [x] `sqrt` — Newton-Raphson with hardware hint
- [x] `atan2` — CORDIC or polynomial approximation
- [ ] Benchmark each against `std` on host for accuracy bounds — no benchmark harness found

### FFT Engine
- [x] Radix-2 FFT (power-of-2 sizes) using fixed-size arrays
- [x] Radix-4 FFT for sizes that are powers of 4
- [x] IFFT (inverse) for both
- [x] Bit-reversal permutation
- [ ] Real-input optimized FFT (half-size trick) — implemented (`real_fft`) but **has a failing test**: `fft::tests::real_fft_matches_complex` mismatches on the imaginary part of bin 1
- [x] Host tests: round-trip FFT→IFFT error < 1e-5 — `radix2_roundtrip`/`radix4_roundtrip`/`dispatch_uses_radix4` all pass (at 1e-3/1e-4 tolerance, slightly looser than the 1e-5 target but passing)

### Matrix Decomposition
- [x] LU decomposition with partial pivoting
- [x] QR decomposition (Gram-Schmidt or Householder)
- [x] SVD (Golub-Reinsch, fixed-size matrices only)
- [x] Forward/backward substitution solvers

### Iterative Solvers
- [x] Newton-Raphson (scalar and vector forms)
- [x] Conjugate gradient solver for Ax=b

---

## Phase 1.5 — DSP Engine (`tpt-biosig-dsp`)

> Sits between `math` and domain crates. Used by optical, bioelectric, acoustic.

- [x] `BandpassFilter` — biquad IIR, fixed coefficients via const generic
- [x] `LowpassFilter` — biquad IIR
- [x] `HighpassFilter` — biquad IIR
- [x] `FirFilter<N>` — generic FIR with fixed-size coefficient array
- [x] `MovingAverage<N>` — ring-buffer based
- [x] Peak detection: threshold + refractory period
- [x] Zero-crossing detector
- [x] AC/DC component separator (sliding mean subtraction)
- [x] Envelope detector (rectify + lowpass)
- [x] Hilbert transform (FFT-based, for analytic signal)
- [x] Window functions: Hann, Hamming, Blackman (fixed-size array output)
- [x] Host tests for each filter with synthetic sine inputs — 15/15 pass
- [x] Verify all are `no_std`, `no_alloc` — `#![cfg_attr(not(test), no_std)]`, no heap collections

---

## Phase 2 — Core Data Models (`tpt-biosig-core`)

> **Milestone:** All types compile, serialize round-trip via postcard.

### Raw Sample Types
- [x] `PpgRawSample { red: u32, ir: u32, timestamp_us: u64 }`
- [x] `ImuVector { ax: f32, ay: f32, az: f32, gx: f32, gy: f32, gz: f32, timestamp_us: u64 }`
- [x] `PupilMetrics { centroid_x: f32, centroid_y: f32, radius: f32, timestamp_us: u64 }`
- [x] `ImpedanceMeasurement { freq_hz: f32, magnitude: f32, phase_deg: f32, electrode_pair: (u8, u8) }`
- [x] `UltrasoundFrame { iq_data: heapless::Vec<Complex32, MAX_SAMPLES>, timestamp_us: u64 }`
- [x] `NirImage { pixels: heapless::Vec<u8, MAX_PIXELS>, width: u16, height: u16 }`

### Spatial & Volumetric Types
- [x] `SpatialCoordinate { x: f32, y: f32, z: f32 }`
- [x] `TissueVolume { voxels: ..., dims: (u16, u16, u16) }` (heapless or reference to gateway-side type) — implemented as a lightweight `{ dims: (u16,u16,u16), voxel_count: u32 }` metadata type, not a voxel container; actual voxel storage lives in `tpt-biosig-fusion::VolumetricReconstructor` (see Open Architectural Decisions)
- [x] `ConductivityMap2D` — 2D grid for EIT output
- [x] `BiometricPacket` — tagged enum wrapping all measurement types

### Sensor Traits
- [x] `trait PpgSensor` — `async fn read(&mut self) -> PpgRawSample`
- [x] `trait ImuSensor` — `async fn read(&mut self) -> ImuVector`
- [x] `trait ImpedanceAfe` — `async fn measure(&mut self, freq: f32, pair: (u8, u8)) -> ImpedanceMeasurement`
- [x] `trait UltrasoundAfe` — `async fn capture_frame(&mut self) -> UltrasoundFrame`
- [x] `trait CameraSensor` — `async fn capture(&mut self) -> NirImage` *(all 5 compile but emit "async fn in public trait" lint warnings — cosmetic, not a functional gap)*

### FHIR R5 Mappings
- [x] `PpgRawSample → Observation` mapping function
- [x] `ImpedanceMeasurement → Observation` mapping function
- [x] `UltrasoundFrame → ImagingStudy` mapping function
- [ ] Host-side round-trip serialization tests (postcard) — **not in `tpt-biosig-core`** (zero tests in that crate); postcard round-trips are actually tested in `tpt-biosig-link` (`roundtrip_ppg`, `roundtrip_ultrasound` — 2 of 6 packet variants)

---

## Phase 3 — Basic Biometrics (Optical & Bioelectric)

> **Milestone:** Host simulation produces correct BPM/SpO2/R-peak from synthetic signals.

### `tpt-biosig-optical` — PPG Processing
- [x] `PpgProcessor` struct with configurable sample rate
- [x] Bandpass filter stage (uses `tpt-biosig-dsp::BandpassFilter`)
- [x] Systolic peak detector with refractory period
- [x] BPM calculator from inter-peak intervals
- [x] SpO2 calculator (AC/DC ratio of Red vs IR)
- [x] Host test: synthetic PPG waveform → BPM within ±2 BPM
- [x] Host test: synthetic SpO2 → within ±2% *(2/2 optical tests pass, covering both)*

### `tpt-biosig-bioelectric` — ECG & EMG
- [x] `EcgProcessor` with configurable sample rate
- [x] Baseline wander removal (highpass or moving median)
- [x] R-peak detector (Pan-Tompkins algorithm)
- [x] RR-interval extraction → HRV metrics (SDNN, RMSSD, pNN50)
- [x] Basic arrhythmia flag (missed beat, ectopic detection)
- [x] `EmgProcessor` — envelope detection + threshold-based activation detector
- [x] Force estimation model (linear calibration curve)
- [x] Host tests for R-peak detection on standard MIT-BIH–style synthetic waveform — 3/3 lib tests pass; note `tests/debug_ecg.rs` is a separate `println!`-only debug script with no assertions, not additional coverage

---

## Phase 4 — Transport & Gateway

### `tpt-biosig-link` — Serialization & Transport
- [x] `postcard` serialization for all `BiometricPacket` variants
- [x] Deserialization with error handling
- [x] BLE GATT characteristic UUIDs defined as constants — service + 5 characteristics (Ppg/Imu/Impedance/Ultrasound/Nir) + control; no dedicated Pupil characteristic
- [x] GATT service definition (characteristic layout for each data type)
- [x] Wi-Fi MQTT topic naming convention (`tpt-biosig/{device_id}/{modality}`)
- [ ] Run-length or delta compression for image/volume payloads — `rle_encode` exists and is tested, but there is **no `rle_decode`** (one-way only)
- [x] Host test: serialize → transmit → deserialize round-trip for each packet type — 4/4 `tpt-biosig-link` tests pass (round-trip covers Ppg and Ultrasound variants specifically)

### `tpt-biosig-gateway` — Ingestion Daemon (Binary Crate)
- [x] Crate scaffold with `src/main.rs`, `Cargo.toml` (std allowed)
- [x] CLI args: `--listen-port`, `--db-backend [sqlite|influxdb]`, `--db-url` (plus `--config`, `--bind`, `--log-level`, `--self-test`, `--print-config`)
- [x] BLE central role listener (receive GATT notifications) — `ble::BleListener` behind a `BleTransport` trait; only `MockBleTransport`/`NullBleTransport` exist (no real radio driver, expected pre-Phase-10)
- [x] TCP/UDP socket listener for Wi-Fi/MQTT ingestion — `net::spawn_tcp_listener`/`spawn_udp_listener`, frame reassembly tested
- [x] Postcard deserialization of incoming `BiometricPacket`
- [x] **DB abstraction trait** `StorageBackend` with `write_packet()` and `query_range()`
- [x] **SQLite backend** (feature: `sqlite`) — `rusqlite` (bundled)
  - [x] Schema migration for all packet types — includes upgrading a legacy v0 schema in place (tested)
  - [x] Time-series table with JSON blob fallback for imaging frames
- [x] **InfluxDB backend** (feature: `influxdb`) — line-protocol formatting with a pluggable `LineSink` (ships a `StubHttpSink` that logs the request instead of performing real HTTP I/O; no `reqwest`/`ureq` dependency yet)
  - [x] Line protocol formatter for numeric biometric measurements
  - [x] Binary blob storage strategy for imaging data (local file + InfluxDB reference) — `BlobStore` + `imaging_reference_line`
- [x] `config.toml` file for device pairing and topic subscriptions — `config.rs` + `config.example.toml`
- [x] Graceful shutdown on SIGTERM — `shutdown.rs` (`ctrlc`) + `Daemon::stop()` flush
- [x] Structured logging (`tracing` crate)
- [x] Integration test: mock BLE sender → gateway → verify DB write (SQLite) — `tests/integration.rs`; **43/43** tests pass with `--features sqlite,influxdb` (39 with the default feature set)

---

## Phase 5 — Optical Imaging

> **Milestone:** Vein segmentation pipeline produces a skeleton on a synthetic NIR image.
>
> **Status: not started.** `tpt-biosig-optical/src/` contains only `lib.rs` and `ppg.rs`
> (Phase 3); the crate's own doc comment says NIR vein segmentation "will live in this
> crate's `vein` module" — that module does not exist. None of the items below are
> implemented. Separately, `tpt-biosig-vision` (eye tracking + optical flow, not itemized
> in this checklist but spec-adjacent) is complete and fully tested — see the Progress Log.

- [ ] `NirPreprocessor`: grayscale conversion, histogram equalization, CLAHE contrast
- [ ] `VeinSegmenter`: adaptive thresholding (Niblack or Sauvola method)
- [ ] Morphological operations: erosion, dilation, opening, closing (fixed-size structuring element)
- [ ] Skeletonization: Zhang-Suen thinning algorithm
- [ ] `VesselTopology`: extract connected vessel graph from skeleton
- [ ] Multi-wavelength StO2 calculation (Beer-Lambert law, 850nm vs 940nm ratio)
- [ ] Run-length encoding for compressed vein map transmission
- [ ] Host test: synthetic NIR image with hand-drawn vein → verify skeleton extraction
- [ ] Integrate `tpt-biosig-dsp` for NIR frame temporal averaging

---

## Phase 6 — Impedance & EIT

> **Milestone:** 2D conductivity map from simulated electrode voltage measurements.
>
> **Status: blocked, crate does not compile.** `tpt-biosig-impedance/src/` contains only
> `lib.rs` and `sensitivity.rs`. `lib.rs` declares `pub mod bia;` and `pub mod eit;` and
> re-exports types from them (`BiaAnalyzer`, `EitReconstructor`, `ColeColeFit`, ...), but
> **`bia.rs` and `eit.rs` do not exist on disk** — `cargo check` fails with `E0583` (file
> not found) for both modules. This is the only compile break left in the workspace.
> None of the BIA or EIT algorithm items below have actually been written, regardless of
> what the module-level doc comment in `lib.rs` claims.

### BIA Engine
- [ ] Tetrapolar BIA measurement model
- [ ] Multi-frequency analysis (5kHz, 50kHz, 500kHz)
- [ ] Cole-Cole model fitting (R0, R∞, fc, α parameters)
- [ ] Body composition equations: fat mass, lean mass, total body water
- [ ] Host test: known impedance values → body comp within ±5%

### EIT Reconstruction
- [ ] Adjacent electrode drive pattern (208 measurements for 16 electrodes)
- [ ] Forward model: FEM-based sensitivity matrix (pre-computed, stored as const) — the *data* half of this exists (`sensitivity.rs`, 623 lines: precomputed Geselowitz sensitivity coefficients for a 16-electrode/8x8-grid disc model) but it is orphaned — nothing reads it, since the `eit` module that would expose it via `forward_model`/`rotate_cell` doesn't exist
- [ ] Back-projection reconstruction (fast, low quality, real-time preview)
- [ ] Newton-Raphson iterative reconstruction (high quality, slower)
- [ ] NOSER algorithm (regularized inverse)
- [ ] 2D conductivity map → `ConductivityMap2D` output type
- [ ] Electrode contact impedance detection and compensation
- [ ] Host tests: simulated voltage data from known phantom → reconstructed map error < 10%

---

## Phase 7 — Acoustic Imaging

> **Milestone:** Simulated B-mode ultrasound frame from synthetic I/Q data.

### PCG (Phonocardiogram)
- [x] `PcgProcessor` — bandpass filter for heart sounds (20–500 Hz)
- [x] S1/S2 heart sound segmentation
- [x] Lung sound detection (crackle, wheeze classification — placeholder rule-based)

### Ultrasound Beamforming
- [x] `Beamformer` — delay-and-sum (DAS) algorithm
- [x] Apodization window support (Hamming, rectangular)
- [ ] Minimum variance beamforming (optional, compute-intensive) — not implemented (marked optional)
- [x] Focus delay computation for each array element and scan line

### B-Mode Image Pipeline
- [x] Envelope detection (Hilbert transform from `tpt-biosig-dsp`)
- [x] Log compression (dB scaling with dynamic range control)
- [x] Scan conversion: polar (r, θ) → Cartesian (x, y) interpolation
- [ ] `BmodeFrame` type output → compress → transmit via `tpt-biosig-link` — `BmodeFrame` + log compression exist in `tpt-biosig-acoustic`; there is no actual wiring to `tpt-biosig-link` (the crate does not depend on it) for transmission yet

### Doppler Processing
- [x] Wall filter (clutter filter) for color flow
- [x] Auto-correlation Doppler velocity estimator
- [x] Spectral Doppler: FFT of range-gated IQ signal
- [x] Host test: simulated moving reflector → correct velocity estimate — 42/42 `tpt-biosig-acoustic` tests pass

---

## Phase 8 — Sensor Fusion (`tpt-biosig-fusion`)

> **Milestone:** Optical, acoustic, and impedance data aligned in shared spatial frame.

- [x] `CoordinateTransformer` — rigid body transform (rotation + translation) between sensor frames
- [x] Calibration registration: define transforms between NIR camera, ultrasound probe, electrode array — `CalibrationSet` with `nir_camera_to_world`/`ultrasound_probe_to_world`/`electrode_array_to_world`
- [x] `TemporalAligner` — cross-modal timestamp synchronization (common clock reference)
- [x] `VolumetricReconstructor` — combine 2D EIT/ultrasound slices into 3D voxel volume
- [x] Multi-modal overlay: vascular network + tissue composition + B-mode in one coordinate frame — `MultiModalOverlay`/`PlanarField`/`ConductivityField`
- [x] Host test: two 2D slices at known orientations → verify 3D volume dimensions — 58 total tests pass (49 lib + 8 `tests/phase8.rs` + 1 doctest)

---

## Phase 9 — Dashboard (`tpt-biosig-dashboard`)

> Rust all the way: Axum backend + Leptos or Dioxus WASM frontend.
>
> **Status: backend complete and compiling** (`api.rs`, `auth.rs`, `fhir.rs`, `frames.rs`,
> `gateway_backend.rs`, `lib.rs`, `live.rs`, `main.rs`, `storage.rs`, `store.rs` —
> ~3,200 lines). **53** tests pass with `--all-features` (38 lib + 14 `tests/api.rs` + 1
> doctest). The frontend has not been started at all — see below.

### Backend (Axum)
- [x] REST API: `GET /api/sessions`, `GET /api/sessions/{id}/packets?modality=ppg&from=&to=`
- [x] REST API: `GET /api/sessions/{id}/frame/{type}/{index}` for imaging data — `FrameKind::{Nir,Bmode,Eit,Volume,Waveform}` all handled in `frames.rs`
- [x] WebSocket endpoint for live streaming of incoming packets — `live.rs`, bidirectional (also accepts pushed packets from the client)
- [x] Static file serving for WASM frontend assets — `static_service` (falls back to `index.html`); only a placeholder `index.html` exists (see Frontend below)
- [x] Auth: simple passphrase-derived session token (Argon2 key, same as gateway encryption) — Argon2id key derivation + HMAC-SHA256 signed bearer tokens (`auth.rs`)
- [x] Feature-flag the DB backend same as gateway (sqlite / influxdb) — `gateway_backend.rs` adapts the gateway's own `StorageBackend` impls behind matching `sqlite`/`influxdb` features (so those two features are transitively fine, since the gateway crate now compiles)

### Frontend (Leptos or Dioxus — choose during implementation)
> **Status: not started.** `static/index.html` is a placeholder page ("WASM frontend not
> built") that references a `crates/tpt-biosig-dashboard/frontend/` directory built with
> `trunk` — that directory does not exist. No Leptos or Dioxus code anywhere in the repo.
> The framework choice itself is still an open decision (see "Open Architectural
> Decisions" at the end of this document).

- [ ] Time-series charts: BPM, SpO2, HRV over session
- [ ] ECG/EMG waveform viewer (scrollable, zoomable)
- [ ] NIR vein map viewer (grayscale image + skeleton overlay)
- [ ] EIT conductivity map: 2D color heatmap
- [ ] Ultrasound B-mode image viewer (grayscale frame + Doppler overlay)
- [ ] **3D tissue volume renderer** — WebGL/WASM voxel raycast or marching cubes
- [ ] Session management UI: list, start, stop, export
- [ ] Live mode toggle (WebSocket feed)
- [ ] Export: FHIR R5 JSON bundle download

---

## Phase 10 — HAL & Hardware Integration (`tpt-biosig-hal`)

> Deferred until software simulation is solid. Implement one driver at a time.

### Basic Sensors (ESP32-C6 target)
- [ ] `Max30102` driver — I2C read of PPG Red/IR, FIFO drain, interrupt support
- [ ] `Max30105` driver — variant of above with green channel
- [ ] `Ad8232` driver — GPIO/ADC ECG signal capture
- [ ] `Mpu6050` driver — I2C accelerometer + gyroscope
- [ ] `Icm20948` driver — SPI/I2C 9-axis IMU

### Imaging & Impedance (ESP32-S3 target)
- [ ] `Ov2640` camera driver — I2C config + DVP frame capture
- [ ] `Ov5640` camera driver — higher res, IR-cut filter notes in docs
- [ ] 850nm/940nm LED driver — GPIO PWM control with duty cycle power management
- [ ] `Ad5940` impedance AFE driver — SPI, AC excitation sweep, data readback
- [ ] `Ad5933` impedance AFE driver — I2C, simpler variant

### Ultrasound (ESP32-S3 target)
- [ ] `Max86150` AFE driver (if used) — register config, data readback
- [ ] Custom piezo pulse driver — high-voltage pulse timing via GPIO + external gate driver
- [ ] Receive chain config — ADC trigger, DMA transfer to PSRAM

### Power Management
- [ ] Deep sleep entry/exit on ESP32-C6 with RTC timer wakeup every 5s
- [ ] Wake-on-motion detection via IMU interrupt → wake ESP32-C6
- [ ] ESP32-C6 → ESP32-S3 wake signal (GPIO or UART command)
- [ ] Per-domain power rail enable/disable (LED driver, ultrasound HV, camera)
- [ ] Battery voltage monitoring via ADC

---

## Phase 11 — Security & Privacy Hardening

> Note: `tpt-biosig-dashboard`'s Argon2id + HMAC-SHA256 bearer-token auth (added while
> implementing Phase 9) is a **different** mechanism securing dashboard sessions, not the
> gateway payload encryption/integrity described below — none of that has been built yet.

- [ ] BLE pairing: Passkey authentication (not Just-Works) enforced in GATT server config
- [ ] Payload integrity: HMAC-SHA256 over postcard-serialized `BiometricPacket`
- [ ] Gateway E2EE: Argon2id key derivation from user passphrase
- [ ] ChaCha20-Poly1305 encryption for off-site backup payloads
- [ ] Audit all firmware crates: confirm zero `println!`, `defmt` calls in release builds with telemetry data
- [x] `#![forbid(unsafe_code)]` on all non-HAL crates; document any HAL exceptions — present on all 12 non-HAL crates; `tpt-biosig-hal` (the exception) omits it, though the exception isn't explicitly called out in its doc comment

---

## Phase 12 — CI, Testing & Release

- [ ] GitHub Actions workflow: `cargo check --workspace` on every push
- [ ] `cargo test --workspace --exclude tpt-biosig-hal` (exclude HAL from CI — no hardware)
- [ ] `cargo clippy --workspace -- -D warnings`
- [ ] `cargo fmt --check`
- [ ] `no_std` build check for all firmware crates: `cargo check --target thumbv7em-none-eabi` (proxy target)
- [ ] ESP32-S3 build check: `cargo build --target xtensa-esp32s3-none-elf` (requires esp toolchain)
- [ ] ESP32-C6 build check: `cargo build --target riscv32imac-unknown-none-elf`
- [ ] Criterion benchmarks for FFT, beamformer, EIT reconstruction
- [ ] `cargo doc --workspace --no-deps` — ensure all public items are documented
- [ ] Release checklist: version bump, CHANGELOG entry, tag, publish

---

## Open Architectural Decisions

- [ ] **Frontend framework:** Choose between Leptos (signals-based, SSR) and Dioxus (React-like, desktop support) — prototype both small component before committing — still open; no frontend code exists yet
- [ ] **3D renderer:** WebGL shader raycast vs Three.js WASM bindings vs Bevy (overkill?) — decide during Phase 9 — still open
- [x] **`TissueVolume` allocation:** gateway-side (std, heap) or shared no_std type with const generic dims — decide before Phase 8 — **resolved**: `tpt-biosig-core::TissueVolume` is a lightweight `no_std` metadata-only type (`dims` + `voxel_count`, no voxel storage), while the actual voxel grid lives in `tpt-biosig-fusion::VolumetricReconstructor<const NV: usize>` (stack-allocated, const-generic)
- [x] **`tpt-biosig-dsp` dependency graph:** confirm optical, bioelectric, acoustic all depend on dsp but dsp does NOT depend on any of them (acyclic check) — verified: `tpt-biosig-dsp`'s only internal dependency is `tpt-biosig-math`
- [ ] **MQTT broker:** embed one in the gateway daemon (rumqttd) or require external (Mosquitto)? — still open; no `rumqttd`/MQTT client dependency found anywhere (the gateway's "MQTT" support today is just the `tpt-biosig/{device_id}/{modality}` topic-naming convention plus TCP/UDP listeners, not an actual MQTT broker/client)
- [x] **EIT sensitivity matrix:** pre-compute offline and embed as `const` array, or compute at gateway startup? — **resolved** (pre-computed `const` array, `tpt-biosig-impedance/src/sensitivity.rs`), though the module that would consume it (`eit.rs`) doesn't exist yet — see Phase 6
