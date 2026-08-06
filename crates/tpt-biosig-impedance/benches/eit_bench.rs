//! Criterion micro-benchmarks for EIT reconstruction.
//!
//! Run with `cargo bench -p tpt-biosig-impedance`. Host-only: Criterion needs
//! `std`, while the crate stays `no_std`.

use criterion::{criterion_group, criterion_main, Criterion};
use tpt_biosig_impedance::eit::{EitReconstructor, N_CELLS, N_MEASUREMENTS};

fn bench_eit(c: &mut Criterion) {
    let rec = EitReconstructor::new();
    let meas = [0.0f32; N_MEASUREMENTS];
    let mut out = [0.0f32; N_CELLS];

    c.bench_function("back_projection", |b| {
        b.iter(|| {
            rec.back_projection(&meas, &mut out);
        })
    });
}

criterion_group!(benches, bench_eit);
criterion_main!(benches);
