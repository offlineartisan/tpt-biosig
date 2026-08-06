//! Criterion micro-benchmarks for the delay-and-sum beamformer.
//!
//! Run with `cargo bench -p tpt-biosig-acoustic`. Host-only: Criterion needs
//! `std`, while the crate stays `no_std`.

use criterion::{criterion_group, criterion_main, Criterion};
use tpt_biosig_acoustic::beamformer::{
    Apodization, Beamformer, BeamformerConfig, ScanLineGeometry,
};

const N: usize = 64;

fn build_bench() -> (Beamformer<N>, Vec<Vec<f32>>, ScanLineGeometry) {
    let bf = Beamformer::<N>::new(BeamformerConfig::new(
        40_000_000.0,
        0.0003,
        Apodization::Hamming,
    ));
    let channel = vec![0.0f32; 8192];
    let channels: Vec<Vec<f32>> = (0..N).map(|_| channel.clone()).collect();
    let geom = ScanLineGeometry::new(0.005, 0.0005, 0.0);
    (bf, channels, geom)
}

fn bench_beamformer(c: &mut Criterion) {
    let (bf, channels, geom) = build_bench();
    let refs: Vec<&[f32]> = channels.iter().map(|c| c.as_slice()).collect();
    let mut out = [0.0f32; 256];

    c.bench_function("beamform_line", |b| {
        b.iter(|| {
            bf.beamform_line(&refs, &geom, &mut out);
        })
    });
}

criterion_group!(benches, bench_beamformer);
criterion_main!(benches);
