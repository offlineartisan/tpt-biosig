# Release Checklist — tpt-biosig

This checklist is the Phase 12 "release checklist" item. It runs against the
monorepo and is intended to be followed (and extended) by a maintainer before
each tagged release. Nothing here is executed automatically.

## Pre-flight (CI must be green)

- [ ] `cargo fmt --check` passes on the host workspace.
- [ ] `cargo clippy --workspace -- -D warnings` is clean (curated allow-list).
- [ ] `cargo test --workspace --exclude tpt-biosig-hal` passes.
- [ ] `cargo doc --workspace --no-deps --all-features` builds with
      `RUSTDOCFLAGS=-D warnings`.
- [ ] `cargo check --target thumbv7em-none-eabi` (proxy `no_std` job) passes for
      all 11 firmware crates.
- [ ] The Leptos frontend builds via `trunk build` under
      `crates/tpt-biosig-dashboard/frontend` (wasm32 target).

## Versioning

The workspace uses a single version per crate but they are tracked together.
Decide the new version (semver) and apply it consistently:

- [ ] Bump `version` in each `crates/*/Cargo.toml` that changed.
- [ ] Bump the `version` / `HAL_VERSION` / dashboard frontend `version` where
      applicable (e.g. `crates/tpt-biosig-hal/src/lib.rs::HAL_VERSION`).
- [ ] Update inter-crate dependency pins in the root `[workspace.dependencies]`
      if a released crate is consumed by another with a path/version pin.

> Quick bump helper (manual review still required after):
> `Get-ChildItem crates -Recurse Cargo.toml | ForEach-Object { ... }`
> Prefer `cargo set-version` (from `cargo-edit`) when available:
> `cargo set-version --workspace <new-version>`.

## Changelog

- [ ] Add a new section to `CHANGELOG.md` (create it if missing) under the new
      version with: date, summary, added/changed/fixed bullets, and any breaking
      changes / migration notes.
- [ ] Reference the milestone set in `todo.md` (all Phases 0–12 should be
      checked by the time of a 1.0.0 tag).

## Tagging & publishing

- [ ] Commit the version bumps + changelog (`chore: release vX.Y.Z`).
- [ ] Tag: `git tag -s vX.Y.Z -m "tpt-biosig vX.Y.Z"`.
- [ ] Push tag: `git push origin vX.Y.Z`.
- [ ] (Optional) `cargo publish -p <crate>` for each publishable crate, in
      dependency order. Note `tpt-biosig-dashboard-fe` has `publish = false`
      (it is a WASM frontend, distributed as static assets, not a crate).

## Hardware-only items (not blocking a host release)

- [ ] ESP32-S3 build: `cargo build --target xtensa-esp32s3-none-elf` (requires
      the Espressif `espup` toolchain).
- [ ] ESP32-C6 build: `cargo build --target riscv32imac-unknown-none-elf`.
  These require the Espressif / RISC-V toolchains and are intentionally
  excluded from CI's default matrix; the `.github/workflows/ci.yml` `no-std-check`
  job asserts `no_std` correctness via the proxy `thumbv7em-none-eabi` target.

## Post-release

- [ ] Update the top-level `README.md` "Status" badge / table if present.
- [ ] Announce / open a GitHub release referencing the tag and changelog.
