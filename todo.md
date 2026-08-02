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

## Phase 0 — Workspace Bootstrap

- [ ] Create `Cargo.toml` workspace root with `resolver = "2"`
- [ ] Add all 13 crates to `[workspace.members]`:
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
- [ ] Define `[workspace.dependencies]` with pinned versions (embedded-hal 1.x, heapless 0.8, postcard 1.x, serde, micromath)
- [ ] Add workspace-wide `[profile.release]` with `opt-level = "s"`, `lto = true`, `codegen-units = 1`
- [ ] Scaffold all 13 crate directories (`src/lib.rs` or `src/main.rs` stubs)
- [ ] Add `#![no_std]` + `#![no_alloc]` guards to all firmware crates (all except gateway and dashboard)
- [ ] Create `examples/` directory with a `README.md` describing host-sim vs embedded binaries
- [ ] Set up `.cargo/config.toml` for ESP32-S3 and ESP32-C6 target triples
- [ ] Add `.gitignore`, `LICENSE-MIT`, `LICENSE-APACHE`, top-level `README.md`
- [ ] Verify `cargo check --workspace` passes clean on host target

---

## Phase 1 — Math Engine (`tpt-biosig-math`)

> **Milestone:** Host-side tests pass for all math primitives.

### Linear Algebra
- [ ] `Matrix<T, const N: usize, const M: usize>` — fixed-size, stack-allocated
- [ ] `Vector<T, const N: usize>` — fixed-size, stack-allocated
- [ ] Matrix multiply, transpose, add, scale
- [ ] Element-wise operations
- [ ] Compile-time size checking via const generics

### Complex Arithmetic
- [ ] `Complex32` struct (re, im fields)
- [ ] Add, sub, mul, div, conjugate, magnitude, phase
- [ ] Polar ↔ Cartesian conversion

### Custom f32 Math (no libm)
- [ ] `sin`, `cos` — Taylor / CORDIC approximation
- [ ] `exp`, `ln` — range-reduced approximation
- [ ] `sqrt` — Newton-Raphson with hardware hint
- [ ] `atan2` — CORDIC or polynomial approximation
- [ ] Benchmark each against `std` on host for accuracy bounds

### FFT Engine
- [ ] Radix-2 FFT (power-of-2 sizes) using fixed-size arrays
- [ ] Radix-4 FFT for sizes that are powers of 4
- [ ] IFFT (inverse) for both
- [ ] Bit-reversal permutation
- [ ] Real-input optimized FFT (half-size trick)
- [ ] Host tests: round-trip FFT→IFFT error < 1e-5

### Matrix Decomposition
- [ ] LU decomposition with partial pivoting
- [ ] QR decomposition (Gram-Schmidt or Householder)
- [ ] SVD (Golub-Reinsch, fixed-size matrices only)
- [ ] Forward/backward substitution solvers

### Iterative Solvers
- [ ] Newton-Raphson (scalar and vector forms)
- [ ] Conjugate gradient solver for Ax=b

---

## Phase 1.5 — DSP Engine (`tpt-biosig-dsp`)

> Sits between `math` and domain crates. Used by optical, bioelectric, acoustic.

- [ ] `BandpassFilter` — biquad IIR, fixed coefficients via const generic
- [ ] `LowpassFilter` — biquad IIR
- [ ] `HighpassFilter` — biquad IIR
- [ ] `FirFilter<N>` — generic FIR with fixed-size coefficient array
- [ ] `MovingAverage<N>` — ring-buffer based
- [ ] Peak detection: threshold + refractory period
- [ ] Zero-crossing detector
- [ ] AC/DC component separator (sliding mean subtraction)
- [ ] Envelope detector (rectify + lowpass)
- [ ] Hilbert transform (FFT-based, for analytic signal)
- [ ] Window functions: Hann, Hamming, Blackman (fixed-size array output)
- [ ] Host tests for each filter with synthetic sine inputs
- [ ] Verify all are `no_std`, `no_alloc`

---

## Phase 2 — Core Data Models (`tpt-biosig-core`)

> **Milestone:** All types compile, serialize round-trip via postcard.

### Raw Sample Types
- [ ] `PpgRawSample { red: u32, ir: u32, timestamp_us: u64 }`
- [ ] `ImuVector { ax: f32, ay: f32, az: f32, gx: f32, gy: f32, gz: f32, timestamp_us: u64 }`
- [ ] `PupilMetrics { centroid_x: f32, centroid_y: f32, radius: f32, timestamp_us: u64 }`
- [ ] `ImpedanceMeasurement { freq_hz: f32, magnitude: f32, phase_deg: f32, electrode_pair: (u8, u8) }`
- [ ] `UltrasoundFrame { iq_data: heapless::Vec<Complex32, MAX_SAMPLES>, timestamp_us: u64 }`
- [ ] `NirImage { pixels: heapless::Vec<u8, MAX_PIXELS>, width: u16, height: u16 }`

### Spatial & Volumetric Types
- [ ] `SpatialCoordinate { x: f32, y: f32, z: f32 }`
- [ ] `TissueVolume { voxels: ..., dims: (u16, u16, u16) }` (heapless or reference to gateway-side type)
- [ ] `ConductivityMap2D` — 2D grid for EIT output
- [ ] `BiometricPacket` — tagged enum wrapping all measurement types

### Sensor Traits
- [ ] `trait PpgSensor` — `async fn read(&mut self) -> PpgRawSample`
- [ ] `trait ImuSensor` — `async fn read(&mut self) -> ImuVector`
- [ ] `trait ImpedanceAfe` — `async fn measure(&mut self, freq: f32, pair: (u8, u8)) -> ImpedanceMeasurement`
- [ ] `trait UltrasoundAfe` — `async fn capture_frame(&mut self) -> UltrasoundFrame`
- [ ] `trait CameraSensor` — `async fn capture(&mut self) -> NirImage`

### FHIR R5 Mappings
- [ ] `PpgRawSample → Observation` mapping function
- [ ] `ImpedanceMeasurement → Observation` mapping function
- [ ] `UltrasoundFrame → ImagingStudy` mapping function
- [ ] Host-side round-trip serialization tests (postcard)

---

## Phase 3 — Basic Biometrics (Optical & Bioelectric)

> **Milestone:** Host simulation produces correct BPM/SpO2/R-peak from synthetic signals.

### `tpt-biosig-optical` — PPG Processing
- [ ] `PpgProcessor` struct with configurable sample rate
- [ ] Bandpass filter stage (uses `tpt-biosig-dsp::BandpassFilter`)
- [ ] Systolic peak detector with refractory period
- [ ] BPM calculator from inter-peak intervals
- [ ] SpO2 calculator (AC/DC ratio of Red vs IR)
- [ ] Host test: synthetic PPG waveform → BPM within ±2 BPM
- [ ] Host test: synthetic SpO2 → within ±2%

### `tpt-biosig-bioelectric` — ECG & EMG
- [ ] `EcgProcessor` with configurable sample rate
- [ ] Baseline wander removal (highpass or moving median)
- [ ] R-peak detector (Pan-Tompkins algorithm)
- [ ] RR-interval extraction → HRV metrics (SDNN, RMSSD, pNN50)
- [ ] Basic arrhythmia flag (missed beat, ectopic detection)
- [ ] `EmgProcessor` — envelope detection + threshold-based activation detector
- [ ] Force estimation model (linear calibration curve)
- [ ] Host tests for R-peak detection on standard MIT-BIH–style synthetic waveform

---

## Phase 4 — Transport & Gateway

### `tpt-biosig-link` — Serialization & Transport
- [ ] `postcard` serialization for all `BiometricPacket` variants
- [ ] Deserialization with error handling
- [ ] BLE GATT characteristic UUIDs defined as constants
- [ ] GATT service definition (characteristic layout for each data type)
- [ ] Wi-Fi MQTT topic naming convention (`tpt-biosig/{device_id}/{modality}`)
- [ ] Run-length or delta compression for image/volume payloads
- [ ] Host test: serialize → transmit → deserialize round-trip for each packet type

### `tpt-biosig-gateway` — Ingestion Daemon (Binary Crate)
- [ ] Crate scaffold with `src/main.rs`, `Cargo.toml` (std allowed)
- [ ] CLI args: `--listen-port`, `--db-backend [sqlite|influxdb]`, `--db-url`
- [ ] BLE central role listener (receive GATT notifications)
- [ ] TCP/UDP socket listener for Wi-Fi/MQTT ingestion
- [ ] Postcard deserialization of incoming `BiometricPacket`
- [ ] **DB abstraction trait** `StorageBackend` with `write_packet()` and `query_range()`
- [ ] **SQLite backend** (feature: `sqlite`) — `rusqlite` or `sqlx` with SQLite driver
  - [ ] Schema migration for all packet types
  - [ ] Time-series table with JSON blob fallback for imaging frames
- [ ] **InfluxDB backend** (feature: `influxdb`) — `influxdb-client` or HTTP calls
  - [ ] Line protocol formatter for numeric biometric measurements
  - [ ] Binary blob storage strategy for imaging data (local file + InfluxDB reference)
- [ ] `config.toml` file for device pairing and topic subscriptions
- [ ] Graceful shutdown on SIGTERM
- [ ] Structured logging (`tracing` crate)
- [ ] Integration test: mock BLE sender → gateway → verify DB write (SQLite)

---

## Phase 5 — Optical Imaging

> **Milestone:** Vein segmentation pipeline produces a skeleton on a synthetic NIR image.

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

### BIA Engine
- [ ] Tetrapolar BIA measurement model
- [ ] Multi-frequency analysis (5kHz, 50kHz, 500kHz)
- [ ] Cole-Cole model fitting (R0, R∞, fc, α parameters)
- [ ] Body composition equations: fat mass, lean mass, total body water
- [ ] Host test: known impedance values → body comp within ±5%

### EIT Reconstruction
- [ ] Adjacent electrode drive pattern (208 measurements for 16 electrodes)
- [ ] Forward model: FEM-based sensitivity matrix (pre-computed, stored as const)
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
- [ ] `PcgProcessor` — bandpass filter for heart sounds (20–500 Hz)
- [ ] S1/S2 heart sound segmentation
- [ ] Lung sound detection (crackle, wheeze classification — placeholder rule-based)

### Ultrasound Beamforming
- [ ] `Beamformer` — delay-and-sum (DAS) algorithm
- [ ] Apodization window support (Hamming, rectangular)
- [ ] Minimum variance beamforming (optional, compute-intensive)
- [ ] Focus delay computation for each array element and scan line

### B-Mode Image Pipeline
- [ ] Envelope detection (Hilbert transform from `tpt-biosig-dsp`)
- [ ] Log compression (dB scaling with dynamic range control)
- [ ] Scan conversion: polar (r, θ) → Cartesian (x, y) interpolation
- [ ] `BmodeFrame` type output → compress → transmit via `tpt-biosig-link`

### Doppler Processing
- [ ] Wall filter (clutter filter) for color flow
- [ ] Auto-correlation Doppler velocity estimator
- [ ] Spectral Doppler: FFT of range-gated IQ signal
- [ ] Host test: simulated moving reflector → correct velocity estimate

---

## Phase 8 — Sensor Fusion (`tpt-biosig-fusion`)

> **Milestone:** Optical, acoustic, and impedance data aligned in shared spatial frame.

- [ ] `CoordinateTransformer` — rigid body transform (rotation + translation) between sensor frames
- [ ] Calibration registration: define transforms between NIR camera, ultrasound probe, electrode array
- [ ] `TemporalAligner` — cross-modal timestamp synchronization (common clock reference)
- [ ] `VolumetricReconstructor` — combine 2D EIT/ultrasound slices into 3D voxel volume
- [ ] Multi-modal overlay: vascular network + tissue composition + B-mode in one coordinate frame
- [ ] Host test: two 2D slices at known orientations → verify 3D volume dimensions

---

## Phase 9 — Dashboard (`tpt-biosig-dashboard`)

> Rust all the way: Axum backend + Leptos or Dioxus WASM frontend.

### Backend (Axum)
- [ ] REST API: `GET /api/sessions`, `GET /api/sessions/{id}/packets?modality=ppg&from=&to=`
- [ ] REST API: `GET /api/sessions/{id}/frame/{type}/{index}` for imaging data
- [ ] WebSocket endpoint for live streaming of incoming packets
- [ ] Static file serving for WASM frontend assets
- [ ] Auth: simple passphrase-derived session token (Argon2 key, same as gateway encryption)
- [ ] Feature-flag the DB backend same as gateway (sqlite / influxdb)

### Frontend (Leptos or Dioxus — choose during implementation)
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

- [ ] BLE pairing: Passkey authentication (not Just-Works) enforced in GATT server config
- [ ] Payload integrity: HMAC-SHA256 over postcard-serialized `BiometricPacket`
- [ ] Gateway E2EE: Argon2id key derivation from user passphrase
- [ ] ChaCha20-Poly1305 encryption for off-site backup payloads
- [ ] Audit all firmware crates: confirm zero `println!`, `defmt` calls in release builds with telemetry data
- [ ] `#![forbid(unsafe_code)]` on all non-HAL crates; document any HAL exceptions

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

- [ ] **Frontend framework:** Choose between Leptos (signals-based, SSR) and Dioxus (React-like, desktop support) — prototype both small component before committing
- [ ] **3D renderer:** WebGL shader raycast vs Three.js WASM bindings vs Bevy (overkill?) — decide during Phase 9
- [ ] **`TissueVolume` allocation:** gateway-side (std, heap) or shared no_std type with const generic dims — decide before Phase 8
- [ ] **`tpt-biosig-dsp` dependency graph:** confirm optical, bioelectric, acoustic all depend on dsp but dsp does NOT depend on any of them (acyclic check)
- [ ] **MQTT broker:** embed one in the gateway daemon (rumqttd) or require external (Mosquitto)?
- [ ] **EIT sensitivity matrix:** pre-compute offline and embed as `const` array, or compute at gateway startup?
