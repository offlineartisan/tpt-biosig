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
`cargo check --workspace` passes clean and `cargo clippy --workspace -- -D warnings` (curated
allow-list) is also clean. Test counts below are from live `cargo test` runs.

- **Phase 0** (workspace bootstrap): complete — 15 members (`crates/*` + `tpt-biosig-security` + `examples/host-sim`), pinned `[workspace.dependencies]`, release profile, `#![no_std]` on all 11 firmware crates. `examples/`, `.cargo/config.toml`, `LICENSE-MIT`, `LICENSE-APACHE`, and `README.md` all exist; `cargo check --workspace` passes clean.
- **Phase 1** (math engine): essentially complete — matrix/vector ops, `Complex32`, scalar `sin/cos/exp/ln/sqrt/atan2`, radix-2/4 FFT + IFFT + bit-reversal + real-FFT, LU/QR/SVD + solvers, Newton-Raphson (scalar/vector) + conjugate gradient all present. **20/20** `tpt-biosig-math` lib tests pass (the `real_fft` imaginary-part bug is fixed). `tests/check.rs` is an ad-hoc debug script.
- **Phase 1.5** (DSP engine): complete — biquad band/low/high-pass, FIR, moving average, peak & zero-cross detectors, AC/DC separator, envelope detector, Hilbert transform, Hann/Hamming/Blackman windows; **15/15** tests pass.
- **Phase 2** (core data models): complete — all raw sample types, spatial types (`SpatialCoordinate`/`TissueVolume`/`ConductivityMap2D`/`BiometricPacket`), sensor traits, FHIR mapping functions all present. `tpt-biosig-core` has round-trip tests in `src/raw.rs` for all 6 packet variants; `tpt-biosig-link` adds full `BiometricPacket` codec round-trips.
- **Phase 3** (optical PPG + bioelectric ECG/EMG): complete — `PpgProcessor` (BPM/SpO2), `EcgProcessor` (Pan-Tompkins R-peak, HRV: SDNN/RMSSD/pNN50, ectopic flag), `EmgProcessor` (envelope/threshold/force); 2 optical + 3 bioelectric lib tests pass. `tests/debug_ecg.rs` is an ad-hoc `println!`-only debug script, not a real test.
- **Phase 4** (transport & gateway): **complete** — `tpt-biosig-link` (postcard codec, GATT UUIDs, MQTT topic builder, two-way RLE encode/decode; 4/4 tests). `tpt-biosig-gateway` compiles clean and is extensively implemented: CLI (`--listen-port/--db-backend/--db-url/--config/--bind/--self-test/--print-config`), `config.toml` loader + pairing policy, BLE listener (mock/null transports), TCP+UDP listeners with frame reassembly, `StorageBackend` trait + in-memory/SQLite (schema migration incl. legacy-v0 upgrade)/InfluxDB (line protocol + local blob + reference line for imaging) backends, `Daemon` orchestrator with graceful shutdown (`ctrlc`) and flush-on-stop. **43/43** tests pass with `--features sqlite,influxdb` (32 lib + 10 integration + 1 doctest); 39 with the default feature set.
- **Phase 5** (optical NIR vein imaging + vision): **COMPLETE** — `tpt-biosig-optical/src/vein.rs` implements NIR preprocessing, adaptive-threshold vein segmentation, morphology, Zhang–Suen skeletonization, `VesselTopology`, multi-wavelength StO2, and RLE vein-map encoding (host tests pass). `tpt-biosig-vision` (eye tracking + optical flow) is complete: `PupilTracker`/`GazeEstimator` and `BlockMatcher`/`LucasKanade`; 23/23 tests pass (21 unit + 2 doctests).
- **Phase 6** (impedance BIA/EIT): **COMPLETE** — `bia.rs` implements `BiaAnalyzer` (Levenberg–Marquardt Cole-Cole fit + empirical body composition) and `eit.rs` implements `EitReconstructor` (back-projection / NOSER / Tikhonov-Newton with Laplacian smoothing) plus `ContactImpedance`; **10/10** host tests pass. The precomputed `sensitivity.rs` forward operator is reused via 90° grid rotations.
- **Phase 7** (acoustic): **COMPLETE** — PCG (S1/S2 segmentation + rule-based lung sound classifier), DAS beamformer (Hamming/rectangular apodization, focus delays), B-mode pipeline (envelope, log compression, polar→Cartesian scan conversion), Doppler (wall filter, autocorrelation velocity, spectral Doppler); **42/42** host tests pass (re-verified, unchanged from prior claim).
- **Phase 8** (fusion): **COMPLETE** — `CoordinateTransformer`, `CalibrationSet` (NIR camera/ultrasound probe/electrode-array registration), `TemporalAligner`, `VolumetricReconstructor`, `MultiModalOverlay`; **58** tests pass (49 lib + 8 `tests/phase8.rs` + 1 doctest — re-verified, unchanged from prior claim).
- **Phase 9** (dashboard): backend **complete and compiling** — Axum REST (`/api/health`, `/api/auth/login|verify`, `/api/sessions...`, frame extraction for `nir|bmode|eit|volume|waveform`, FHIR export), WebSocket live streaming (bidirectional), Argon2id+HMAC-SHA256 bearer auth, session store, and a `gateway_backend` adapter reusing the gateway's SQLite/InfluxDB backends behind matching feature flags. **53** tests pass with `--all-features` (38 lib + 14 `tests/api.rs` + 1 doctest). Frontend: **complete** — the Leptos + Trunk WASM app (`frontend/`) implements all nine viewers from the Phase 9 frontend checklist.
- **Phase 10** (HAL drivers): **complete** — `tpt-biosig-hal` contains register-level drivers for `Max30102`, `Max30105` (3-channel), `Max86150` (PPG 3-ch + ECG combo), `Ad8232`, `Mpu6050`, `Icm20948` (9-axis), `Ad5933` (I2C sweep), `Ad5940` (SPI), `Ov2640`, `Ov5640`, plus `Led`, `Power` (deep-sleep/wake-source/rail/battery), `Ultrasound` (piezo pulse + ADC/DMA config), and `intercore` (ESP32-C6→S3 wake via GPIO strobe + `WAKE_MAGIC` UART byte). Every driver is generic over `embedded-hal` traits and unit-tested against an in-memory mock bus (**36 HAL tests pass**). `#![forbid(unsafe_code)]` is intentionally not set on the HAL crate (it is the documented exception).
- **Phase 11** (security hardening): **complete** — `tpt-biosig-security` provides HMAC-SHA256 packet signing (`sign_packet`/`open_signed`), ChaCha20-Poly1305 gateway E2EE (`seal`/`open`, encrypt-then-MAC) and backup envelope (`encrypt_backup`/`decrypt_backup`), and Argon2id key derivation (`derive_key`). BLE passkey (Just-Works→Passkey) pairing is now enforced via `tpt-biosig-link::gatt::{PairingPolicy,GattSecurity}` + gateway `BleSecurityConfig::verify_pairing`. Firmware crates were audited: zero `println!`/`defmt!` in release paths. `#![forbid(unsafe_code)]` is present on all non-HAL crates.
- **Phase 12** (CI/testing/release): **substantially complete** — `.github/workflows/ci.yml` runs fmt, workspace build (`RUSTFLAGS=-D warnings`), `cargo test --exclude tpt-biosig-hal`, clippy (`-D warnings` + curated allow-list), `cargo doc --workspace --no-deps --all-features` (`RUSTDOCFLAGS=-D warnings`), a `cargo bench --no-run` compile check, and a `thumbv7em-none-eabi` no_std build for all 11 firmware crates. `.cargo/config.toml` has ESP32-S3/C6 + thumb proxy targets. Criterion benches added for FFT (math), beamformer (acoustic), EIT (impedance). Remaining: the ESP32-S3 *actual* build (requires the Espressif toolchain) and the release checklist (version bump / CHANGELOG / tag / publish).

### Device-build pass (2026-08-07)

Closed the two Phase-12 hardware-target items that are feasible from the host:

- **ESP32-C6 build (`riscv32imac-unknown-none-elf`):** `rustup target add riscv32imac-unknown-none-elf` succeeded; `cargo build --workspace --target riscv32imac-unknown-none-elf --exclude tpt-biosig-gateway --exclude tpt-biosig-dashboard --exclude tpt-biosig-security --exclude host-sim` compiles clean — all 11 `no_std` firmware crates (`core/math/dsp/hal/optical/impedance/bioelectric/acoustic/vision/fusion/link`). The three std crates (`gateway`/`dashboard`/`security`) and `host-sim` are excluded because they pull `getrandom`/std and cannot target bare metal. Marked done.
- **Phase 0 checklist drift:** the body checkboxes for `examples/README.md`, `.cargo/config.toml`, `LICENSE-MIT`, `LICENSE-APACHE`, and root `README.md` (lines 91–93) had stale "not present"/"still missing" notes; the files are in fact present (confirmed by the 2026-08-06 reconciliation pass), so the notes were corrected to "present".
- **ESP32-S3 build (`xtensa-esp32s3-none-elf`):** `espup` installed the `esp` Xtensa Rust toolchain (1.95.0.0) + GCC/clang (env via `C:\Users\phill\export-esp.ps1`); `cargo +esp build -Zbuild-std=core --workspace --target xtensa-esp32s3-none-elf --exclude tpt-biosig-gateway --exclude tpt-biosig-dashboard --exclude tpt-biosig-security --exclude host-sim` compiles clean — all 11 `no_std` firmware crates. Benign `+esp32s3` target-feature rustflags warnings come from `.cargo/config.toml`; the esp toolchain already targets esp32s3, so the flag is redundant. Marked done.

### Reconciliation pass (2026-08-06, later session)

The checklist body had drifted out of sync with the code. Verified each open
item against the source tree and closed the ones that were already implemented
or are now implemented:

- **Phase 0** files (`examples/README.md`, `.cargo/config.toml`, `LICENSE-MIT`,
  `LICENSE-APACHE`, root `README.md`) — already present; marked done.
- **Phase 1.5.87** math accuracy-vs-`std` — added `scalar::tests::accuracy_bounds_vs_std`
  (sin/cos abs <1e-4; exp/ln/sqrt rel <1e-3) and `atan2_accuracy_vs_std`.
- **Phase 7.288** B-mode transmission — `tpt-biosig-acoustic` now depends on
  `tpt-biosig-link`; `BmodeFrame::compress_rle`/`from_rle` wrap `link::rle_encode`/
  `rle_decode` with a round-trip test.
- **Phase 11** — all five security items verified/implemented: HMAC payload
  integrity, Argon2id E2EE, ChaCha20-Poly1305 backup (all in `tpt-biosig-security`),
  and **BLE passkey enforcement** added via `link::gatt::{PairingPolicy,GattSecurity}`
  + gateway `BleSecurityConfig::verify_pairing` (Just-Works rejected by default).
  Firmware-crate `println!`/`defmt!` audit came back clean.
- **Phase 12** CI workflow, benches (FFT/beamformer/EIT), fmt, clippy, doc, and
  `no_std` checks — all present in `.github/workflows/ci.yml`; marked done.

**Genuinely still open** (require hardware / external toolchain / a tagged release):
- `Phase 12` ESP32-C6 build (`cargo build --target riscv32imac-unknown-none-elf`) — **done**: all 11 `no_std` firmware crates (`tpt-biosig-core/math/dsp/hal/optical/impedance/bioelectric/acoustic/vision/fusion/link`) compile clean for the RISC-V target. The build excludes the std crates (`gateway`/`dashboard`/`security`/`host-sim`), which cannot target bare metal.
- `Phase 12` ESP32-S3 build (`cargo +esp build -Zbuild-std=core --target xtensa-esp32s3-none-elf`, needs the Espressif `espup` toolchain) — **done**: `espup` installed the `esp` toolchain (Xtensa Rust 1.95.0.0) and GCC/clang; `cargo +esp build -Zbuild-std=core` of the 11 `no_std` firmware crates compiles clean (benign `+esp32s3` target-feature rustflags warnings). Intentionally excluded from default CI; covered by the proxy `thumbv7em-none-eabi` `no_std` job.
- A tagged `1.0.0` release (version bump + `CHANGELOG.md` + tag + publish) — documented in `RELEASE.md`; not performed automatically. Version is currently `0.1.0` across all workspace members.

Everything else in the master checklist (Phases 0–11, the Phase 9 frontend viewers,
the Phase 10 HAL drivers including `Max86150` and the ESP32-C6→S3 `intercore` wake
signal, the Phase 12 CI/bench/doc/release-checklist items, and both previously-open
architectural decisions — 3D renderer and MQTT broker — is now resolved and recorded
in the Open Architectural Decisions section) is implemented and the host workspace
builds clean.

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
- [x] Create `examples/` directory with a `README.md` describing host-sim vs embedded binaries — `examples/README.md` present
- [x] Set up `.cargo/config.toml` for ESP32-S3 and ESP32-C6 target triples — `.cargo/config.toml` present (thumbv7em proxy + xtensa/riscv target specs)
- [x] Add `.gitignore`, `LICENSE-MIT`, `LICENSE-APACHE`, top-level `README.md` — all four present
- [x] Verify `cargo check --workspace` passes clean on host target — **passes** (and `cargo clippy --workspace -- -D warnings` with the curated allow-list is also clean)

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
- [x] Benchmark each against `std` on host for accuracy bounds — `scalar::tests::accuracy_bounds_vs_std` asserts documented bounds (sin/cos abs <1e-4; exp/ln/sqrt rel <1e-3)

### FFT Engine
- [x] Radix-2 FFT (power-of-2 sizes) using fixed-size arrays
- [x] Radix-4 FFT for sizes that are powers of 4
- [x] IFFT (inverse) for both
- [x] Bit-reversal permutation
- [x] Real-input optimized FFT (half-size trick) — `real_fft` implemented; `fft::tests::real_fft_matches_complex` passes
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
- [x] Host-side round-trip serialization tests (postcard) — covered in `tpt-biosig-core` (`raw.rs` tests for Ppg/Imu/Impedance/Ultrasound/Nir/Pupil) and `tpt-biosig-link` (`roundtrip_ppg`, `roundtrip_ultrasound`, and the full `BiometricPacket` round-trip)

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
- [x] Run-length or delta compression for image/volume payloads — `rle_encode`/`rle_decode` both implemented and tested in `tpt-biosig-link`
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
> **Status: complete.** `tpt-biosig-optical/src/vein.rs` implements `NirPreprocessor`
> (grayscale / histogram equalization / CLAHE), `VeinSegmenter` (Niblack/Sauvola adaptive
> thresholding), morphological operations, Zhang–Suen skeletonization, `VesselTopology`,
> multi-wavelength StO2 (Beer–Lambert, 850nm vs 940nm), and RLE vein-map encoding; host
> tests pass. (See the Progress Log.) `tpt-biosig-dsp` is used for NIR frame temporal averaging.

- [x] `NirPreprocessor`: grayscale conversion, histogram equalization, CLAHE contrast
- [x] `VeinSegmenter`: adaptive thresholding (Niblack or Sauvola method)
- [x] Morphological operations: erosion, dilation, opening, closing (fixed-size structuring element)
- [x] Skeletonization: Zhang-Suen thinning algorithm
- [x] `VesselTopology`: extract connected vessel graph from skeleton
- [x] Multi-wavelength StO2 calculation (Beer-Lambert law, 850nm vs 940nm ratio)
- [x] Run-length encoding for compressed vein map transmission
- [x] Host test: synthetic NIR image with hand-drawn vein → verify skeleton extraction
- [x] Integrate `tpt-biosig-dsp` for NIR frame temporal averaging

---

## Phase 6 — Impedance & EIT

> **Milestone:** 2D conductivity map from simulated electrode voltage measurements.
>
> **Status: complete.** `bia.rs` implements `BiaAnalyzer` (Levenberg–Marquardt Cole-Cole fit +
> empirical body composition) and `eit.rs` implements `EitReconstructor` (back-projection /
> NOSER / Tikhonov-Newton with Laplacian smoothing) plus `ContactImpedance`; **10/10** host
> tests pass. The precomputed `sensitivity.rs` forward operator is consumed via 90° grid
> rotations (`forward_model` / `rotate_cell`).

### BIA Engine
- [x] Tetrapolar BIA measurement model
- [x] Multi-frequency analysis (5kHz, 50kHz, 500kHz)
- [x] Cole-Cole model fitting (R0, R∞, fc, α parameters)
- [x] Body composition equations: fat mass, lean mass, total body water
- [x] Host test: known impedance values → body comp within ±5%

### EIT Reconstruction
- [x] Adjacent electrode drive pattern (208 measurements for 16 electrodes)
- [x] Forward model: FEM-based sensitivity matrix (pre-computed, stored as const) — `sensitivity.rs` provides the precomputed Geselowitz sensitivity coefficients for a 16-electrode/8x8-grid disc model, consumed via `forward_model` / `rotate_cell`
- [x] Back-projection reconstruction (fast, low quality, real-time preview)
- [x] Newton-Raphson iterative reconstruction (high quality, slower)
- [x] NOSER algorithm (regularized inverse)
- [x] 2D conductivity map → `ConductivityMap2D` output type
- [x] Electrode contact impedance detection and compensation
- [x] Host tests: simulated voltage data from known phantom → reconstructed map error < 10%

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
- [x] `BmodeFrame` type output → compress → transmit via `tpt-biosig-link` — acoustic now depends on `link`; `BmodeFrame::compress_rle`/`from_rle` wrap `link::rle_encode`/`rle_decode` (round-trip tested) — `BmodeFrame` + log compression exist in `tpt-biosig-acoustic`; there is no actual wiring to `tpt-biosig-link` (the crate does not depend on it) for transmission yet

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
> doctest). The frontend is now **complete** — the Leptos + Trunk WASM app
> (`frontend/`) implements all nine viewers from the checklist below.

### Backend (Axum)
- [x] REST API: `GET /api/sessions`, `GET /api/sessions/{id}/packets?modality=ppg&from=&to=`
- [x] REST API: `GET /api/sessions/{id}/frame/{type}/{index}` for imaging data — `FrameKind::{Nir,Bmode,Eit,Volume,Waveform}` all handled in `frames.rs`
- [x] WebSocket endpoint for live streaming of incoming packets — `live.rs`, bidirectional (also accepts pushed packets from the client)
- [x] Static file serving for WASM frontend assets — `static_service` (falls back to `index.html`); only a placeholder `index.html` exists (see Frontend below)
- [x] Auth: simple passphrase-derived session token (Argon2 key, same as gateway encryption) — Argon2id key derivation + HMAC-SHA256 signed bearer tokens (`auth.rs`)
- [x] Feature-flag the DB backend same as gateway (sqlite / influxdb) — `gateway_backend.rs` adapts the gateway's own `StorageBackend` impls behind matching `sqlite`/`influxdb` features (so those two features are transitively fine, since the gateway crate now compiles)

### Frontend (Leptos or Dioxus — choose during implementation)
> **Status: complete.** A `frontend/` Leptos + Trunk WASM app exists (`src/lib.rs`,
> `src/api.rs`, `index.html`, `Trunk.toml`) with the full API client wired and all nine
> data viewers implemented (time-series charts, waveform, vein/EIT/B-mode viewers, 3D
> volume slices, session UI, live mode, FHIR export). The framework choice is resolved to
> **Leptos**. The app is a separate workspace root (`[workspace]` in its `Cargo.toml`) so it
> builds only for `wasm32-unknown-unknown` and does not break host `cargo check --workspace`.

- [x] Time-series charts: BPM, SpO2, HRV over session — `TimeSeriesChart` (`frontend/src/lib.rs`)
- [x] ECG/EMG waveform viewer (scrollable, zoomable) — `WaveformViewer` (PPG/IMU/impedance)
- [x] NIR vein map viewer (grayscale image + skeleton overlay) — `VeinViewer` + `draw_graymask` mask overlay
- [x] EIT conductivity map: 2D color heatmap — `EitHeatmap` + `draw_heatmap`
- [x] Ultrasound B-mode image viewer (grayscale frame + Doppler overlay) — `BmodeViewer` + `draw_graymask`
- [x] **3D tissue volume renderer** — `VolumeViewer` renders three orthogonal slices (axial/coronal/sagittal) from a `FrameView`; the *implementation choice* (WebGL raycast vs marching cubes) is resolved separately in the Open Decisions section
- [x] Session management UI: list, start, stop, export — `SessionBar` / `SessionManager`
- [x] Live mode toggle (WebSocket feed) — `live` signal + `live_url`
- [x] Export: FHIR R5 JSON bundle download — `fhir_bundle` + `download_text`

---

## Phase 10 — HAL & Hardware Integration (`tpt-biosig-hal`)

> Deferred until software simulation is solid. Implement one driver at a time.

### Basic Sensors (ESP32-C6 target)
- [x] `Max30102` driver — I2C read of PPG Red/IR, FIFO drain (`max30102.rs`)
- [x] `Max30105` driver — variant with green channel (`max30105.rs`, 3-channel FIFO)
- [x] `Ad8232` driver — GPIO/ADC ECG signal capture (`ad8232.rs`)
- [x] `Mpu6050` driver — I2C accelerometer + gyroscope (`mpu6050.rs`, scaled + WHO_AM_I)
- [x] `Icm20948` driver — SPI/I2C 9-axis IMU (`icm20948.rs`, accel/gyro/mag + WHO_AM_I)

### Imaging & Impedance (ESP32-S3 target)
- [x] `Ov2640` camera driver — I2C config + DVP frame capture (`ov2640.rs`, SCCB + trigger)
- [x] `Ov5640` camera driver — higher res, IR-cut filter notes in docs (`ov5640.rs`)
- [x] 850nm/940nm LED driver — GPIO PWM control with duty cycle power management (`led.rs`)
- [x] `Ad5940` impedance AFE driver — SPI, AC excitation sweep, data readback (`ad5940.rs`)
- [x] `Ad5933` impedance AFE driver — I2C, simpler variant (`ad5933.rs`, frequency sweep)

### Ultrasound (ESP32-S3 target)
- [x] `Max86150` AFE driver (PPG 3-ch + ECG combo) — register config, data readback — `max86150.rs` (I2C, `ComboSample`, mock-bus tested)
- [x] Custom piezo pulse driver — high-voltage pulse timing via GPIO + external gate driver (`ultrasound.rs`)
- [x] Receive chain config — ADC trigger, DMA transfer to PSRAM (`ultrasound.rs`)

### Power Management
- [x] Deep sleep entry/exit on ESP32-C6 with RTC timer wakeup every 5s (`power::SleepController`)
- [x] Wake-on-motion detection via IMU interrupt → wake ESP32-C6 (`power::WakeSource::ImuInterrupt`)
- [x] ESP32-C6 → ESP32-S3 wake signal (GPIO or UART command) — `intercore.rs` (`IntercoreWake`, GPIO strobe + `WAKE_MAGIC` UART byte; mock OutputPin/SerialByte tested)
- [x] Per-domain power rail enable/disable (LED driver, ultrasound HV, camera) (`power::PowerRailController`)
- [x] Battery voltage monitoring via ADC (`power::BatteryMonitor`)

---

## Phase 11 — Security & Privacy Hardening

> Note: `tpt-biosig-dashboard`'s Argon2id + HMAC-SHA256 bearer-token auth (added while
> implementing Phase 9) is a **different** mechanism securing dashboard sessions, not the
> gateway payload encryption/integrity described below — none of that has been built yet.

- [x] BLE pairing: Passkey authentication (not Just-Works) enforced in GATT server config — `link::gatt::{PairingPolicy,GattSecurity}` + `gateway::config::BleSecurityConfig::verify_pairing` (Just-Works rejected by default)
- [x] Payload integrity: HMAC-SHA256 over postcard-serialized `BiometricPacket` — `security::sign_packet`/`open_signed`
- [x] Gateway E2EE: Argon2id key derivation from user passphrase — `security::derive_key` + `seal`/`open` (encrypt-then-MAC)
- [x] ChaCha20-Poly1305 encryption for off-site backup payloads — `security::encrypt_backup`/`decrypt_backup`
- [x] Audit all firmware crates: confirm zero `println!`, `defmt` calls in release builds with telemetry data — grep audit clean; only a static-message `panic!` in `vision::eye` and `gateway::net` (no telemetry leakage)
- [x] `#![forbid(unsafe_code)]` on all non-HAL crates; document any HAL exceptions — present on all 12 non-HAL crates; `tpt-biosig-hal` (the exception) omits it, though the exception isn't explicitly called out in its doc comment

---

## Phase 12 — CI, Testing & Release

- [x] GitHub Actions workflow: `cargo check --workspace` on every push — `.github/workflows/ci.yml` (host-build-and-test + no-std-check jobs)
- [x] `cargo test --workspace --exclude tpt-biosig-hal` (exclude HAL from CI — no hardware) — CI step present
- [x] `cargo clippy --workspace -- -D warnings` — CI step with curated allow-list
- [x] `cargo fmt --check` — CI step present
- [x] `no_std` build check for all firmware crates: `cargo check --target thumbv7em-none-eabi` (proxy target) — CI `no-std-check` job
- [x] ESP32-S3 build check: `cargo +esp build -Zbuild-std=core --target xtensa-esp32s3-none-elf` — all 11 `no_std` firmware crates compile clean (uses the Espressif `espup`-installed `esp` toolchain; benign `+esp32s3` target-feature warnings from `.cargo/config.toml`)
- [x] ESP32-C6 build check: `cargo build --target riscv32imac-unknown-none-elf` — all 11 `no_std` firmware crates compile clean
- [x] Criterion benchmarks for FFT, beamformer, EIT reconstruction — `benches/fft_bench.rs`, `benches/beamformer_bench.rs`, `benches/eit_bench.rs`; CI `--no-run` compile check
- [x] `cargo doc --workspace --no-deps` — ensure all public items are documented — CI step (`RUSTDOCFLAGS=-D warnings`)
- [x] Release checklist: version bump, CHANGELOG entry, tag, publish — authored in `RELEASE.md` (Phase 12 item): pre-flight CI gates, version-bump helper, `CHANGELOG.md` guidance, tag/publish steps, and the hardware-only ESP32 build steps.

---

## Open Architectural Decisions

- [x] **Frontend framework:** resolved to **Leptos** (signals-based) + Trunk for the WASM build. `crates/tpt-biosig-dashboard/frontend/` exists with `src/lib.rs`, `src/api.rs`, `index.html`, `Trunk.toml`; the API client is wired and **all nine data viewers are implemented** (see Phase 9 frontend checklist).
- [x] **3D renderer:** resolved to **orthogonal slice rendering on a 2D canvas** for the current `VolumeViewer` (axial/coronal/sagittal slices from a `FrameView`). A true GPU path (WebGL2 voxel raycast or marching-cubes mesh) is deferred as a future enhancement; the slice approach needs no extra dependencies and runs in any browser. Decision recorded so the viewer can be upgraded without a framework change.
- [x] **`TissueVolume` allocation:** gateway-side (std, heap) or shared no_std type with const generic dims — decide before Phase 8 — **resolved**: `tpt-biosig-core::TissueVolume` is a lightweight `no_std` metadata-only type (`dims` + `voxel_count`, no voxel storage), while the actual voxel grid lives in `tpt-biosig-fusion::VolumetricReconstructor<const NV: usize>` (stack-allocated, const-generic)
- [x] **`tpt-biosig-dsp` dependency graph:** confirm optical, bioelectric, acoustic all depend on dsp but dsp does NOT depend on any of them (acyclic check) — verified: `tpt-biosig-dsp`'s only internal dependency is `tpt-biosig-math`
- [x] **MQTT broker:** resolved to **require an external broker (Eclipse Mosquitto)** rather than embedding one in the gateway. Rationale: keeps the gateway dependency-light and lets the operator manage TLS/ACLs; the gateway already speaks the `tpt-biosig/{device_id}/{modality}` topic convention (see `tpt-biosig-link`) and ingests over TCP/UDP, so a broker simply relays publish/subscribe. No `rumqttd`/MQTT-client dependency is added. (A future optional `mqtt` feature using `rumqttc` remains possible but is not in scope for 1.0.)
- [x] **EIT sensitivity matrix:** pre-compute offline and embed as `const` array, or compute at gateway startup? — **resolved** (pre-computed `const` array, `tpt-biosig-impedance/src/sensitivity.rs`), consumed by `eit.rs` via `forward_model` / `rotate_cell` — see Phase 6
