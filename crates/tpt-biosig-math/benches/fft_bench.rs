//! Criterion micro-benchmarks for the FFT engine.
//!
//! Run with `cargo bench -p tpt-biosig-math`. These benchmarks are host-only
//! (Criterion requires `std`); the crate itself remains `no_std`.

use criterion::{criterion_group, criterion_main, Criterion};
use tpt_biosig_math::complex::Complex32;
use tpt_biosig_math::fft::{fft, ifft};

fn make_signal(n: usize) -> Vec<Complex32> {
    (0..n)
        .map(|i| Complex32::new((i as f32 * 0.01).sin(), (i as f32 * 0.017).cos()))
        .collect()
}

fn bench_fft(c: &mut Criterion) {
    let n = 1024;
    let buf = make_signal(n);

    c.bench_function("fft_1024", |b| {
        b.iter(|| {
            let mut s = buf.clone();
            fft(&mut s);
        })
    });

    c.bench_function("ifft_1024", |b| {
        b.iter(|| {
            let mut s = buf.clone();
            ifft(&mut s);
        })
    });

    c.bench_function("fft_4096", |b| {
        let big = make_signal(4096);
        b.iter(|| {
            let mut s = big.clone();
            fft(&mut s);
        })
    });
}

criterion_group!(benches, bench_fft);
criterion_main!(benches);
