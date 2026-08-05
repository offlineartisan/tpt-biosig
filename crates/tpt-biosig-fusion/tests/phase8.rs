//! Phase 8 acceptance tests.
//!
//! These exercise the fusion crate through its public API only, which also
//! forces the library to be compiled in its `no_std` configuration (the
//! `#[cfg(test)]` escape hatch does not apply to integration tests).

use tpt_biosig_fusion::temporal::ClockModel;
use tpt_biosig_fusion::transform::{rotation_x, rotation_z};
use tpt_biosig_fusion::{
    CalibrationSet, CoordinateTransformer, Modality, SliceGeometry, SpatialCoordinate,
    TemporalAligner, VolumetricReconstructor,
};
use tpt_biosig_math::matrix::Vector;
use tpt_biosig_math::scalar::FRAC_PI_2;

fn assert_close(actual: f32, expected: f32, tol: f32, what: &str) {
    assert!(
        (actual - expected).abs() < tol,
        "{}: expected {}, got {}",
        what,
        expected,
        actual
    );
}

// ---------------------------------------------------------------------------
// 1. CoordinateTransformer
// ---------------------------------------------------------------------------

#[test]
fn transformer_applies_known_rotation_and_translation() {
    // 90 degrees about Z maps +X onto +Y; then translate by (1, 2, 3).
    let tf = CoordinateTransformer::new(rotation_z(FRAC_PI_2), Vector::new([1.0, 2.0, 3.0]));

    let p = SpatialCoordinate::new(1.0, 0.0, 0.0);
    let q = tf.transform_point(&p);
    assert_close(q.x, 1.0, 1e-4, "x");
    assert_close(q.y, 3.0, 1e-4, "y");
    assert_close(q.z, 3.0, 1e-4, "z");

    // A point on +Y goes to -X.
    let r = tf.transform_point(&SpatialCoordinate::new(0.0, 4.0, -1.0));
    assert_close(r.x, -3.0, 1e-4, "x");
    assert_close(r.y, 2.0, 1e-4, "y");
    assert_close(r.z, 2.0, 1e-4, "z");
}

#[test]
fn transformer_inverse_round_trips() {
    let tf = CoordinateTransformer::from_euler_translation(
        0.42,
        -0.91,
        1.37,
        Vector::new([-3.0, 7.5, 2.25]),
    );
    let inv = tf.inverse();

    for p in [
        SpatialCoordinate::new(0.0, 0.0, 0.0),
        SpatialCoordinate::new(1.0, -2.0, 3.0),
        SpatialCoordinate::new(-11.5, 0.75, 6.0),
    ] {
        let back = inv.transform_point(&tf.transform_point(&p));
        assert_close(back.x, p.x, 1e-3, "inverse x");
        assert_close(back.y, p.y, 1e-3, "inverse y");
        assert_close(back.z, p.z, 1e-3, "inverse z");
    }

    // Composition with the inverse is the identity transform.
    assert!(tf
        .then(&inv)
        .approx_eq(&CoordinateTransformer::IDENTITY, 1e-3));
}

#[test]
fn calibration_expresses_every_modality_in_one_world_frame() {
    let cal = CalibrationSet::standard();
    assert!(cal.is_valid(1e-3));

    // Each sensor origin lands at its documented world position.
    let origin = SpatialCoordinate::new(0.0, 0.0, 0.0);
    let nir = cal.to_world(Modality::NirCamera).transform_point(&origin);
    assert_close(nir.z, 40.0, 1e-3, "nir camera height");

    let probe = cal
        .to_world(Modality::UltrasoundProbe)
        .transform_point(&origin);
    assert_close(probe.x, 18.0, 1e-3, "probe x");

    let electrodes = cal
        .to_world(Modality::ElectrodeArray)
        .transform_point(&origin);
    assert_close(electrodes.x, -16.0, 1e-3, "electrode array x");

    // Cross-modality routing goes through the world frame consistently.
    let p = SpatialCoordinate::new(1.5, -2.0, 0.5);
    let direct = cal
        .between(Modality::NirCamera, Modality::UltrasoundProbe)
        .transform_point(&p);
    let staged = cal
        .from_world(Modality::UltrasoundProbe)
        .transform_point(&cal.to_world(Modality::NirCamera).transform_point(&p));
    assert_close(direct.x, staged.x, 1e-3, "routed x");
    assert_close(direct.y, staged.y, 1e-3, "routed y");
    assert_close(direct.z, staged.z, 1e-3, "routed z");
}

// ---------------------------------------------------------------------------
// 2. TemporalAligner
// ---------------------------------------------------------------------------

#[test]
fn temporal_aligner_pairs_across_a_clock_offset() {
    // The NIR camera is the reference clock. The ultrasound counter runs 5 ms
    // behind it, so its samples need +5000 us to reach the common clock.
    let aligner = TemporalAligner::ideal()
        .with_clock(Modality::NirCamera, ClockModel::IDEAL)
        .with_clock(Modality::UltrasoundProbe, ClockModel::with_offset(5_000));

    let nir_ts = [0u64, 10_000, 20_000, 30_000];
    let us_ts = [3_000u64, 13_000, 23_000];

    // Alignment maps the ultrasound counter onto the common clock.
    assert_eq!(aligner.align(3_000, Modality::UltrasoundProbe), 8_000);
    assert_eq!(aligner.align(13_000, Modality::UltrasoundProbe), 18_000);
    assert_eq!(aligner.align(23_000, Modality::UltrasoundProbe), 28_000);
    assert_eq!(aligner.align(10_000, Modality::NirCamera), 10_000);

    // Nearest match on aligned time picks index 0 (common 8000) for the NIR
    // sample at 10000, not index 1 which a naive comparison would choose.
    let m = aligner
        .nearest(
            10_000,
            Modality::NirCamera,
            &us_ts,
            Modality::UltrasoundProbe,
        )
        .expect("a nearest match");
    assert_eq!(m.index, 0);
    assert_eq!(m.common_ts_us, 8_000);
    assert_eq!(m.abs_skew_us(), 2_000);

    let naive = TemporalAligner::ideal()
        .nearest(
            10_000,
            Modality::NirCamera,
            &us_ts,
            Modality::UltrasoundProbe,
        )
        .expect("a nearest match");
    assert_eq!(naive.index, 1, "uncorrected pairing should differ");

    // Batch pairing yields the expected correspondence for every NIR sample.
    let pairs = aligner.pair_nearest::<8>(
        &nir_ts,
        Modality::NirCamera,
        &us_ts,
        Modality::UltrasoundProbe,
        u64::MAX,
    );
    assert_eq!(pairs.len(), 4);
    let matched: [usize; 4] = [
        pairs[0].b_index,
        pairs[1].b_index,
        pairs[2].b_index,
        pairs[3].b_index,
    ];
    assert_eq!(matched, [0, 0, 1, 2]);
    assert_eq!(pairs[2].common_ts_us, 20_000);
    assert_eq!(pairs[2].skew_us, 2_000);

    // A 3 ms budget drops the only pair that exceeds it.
    let tight = aligner.pair_nearest::<8>(
        &nir_ts,
        Modality::NirCamera,
        &us_ts,
        Modality::UltrasoundProbe,
        3_000,
    );
    assert_eq!(tight.len(), 3);
    assert_eq!(tight[0].a_index, 1);
}

#[test]
fn temporal_aligner_resamples_onto_the_common_clock() {
    let aligner = TemporalAligner::ideal()
        .with_clock(Modality::UltrasoundProbe, ClockModel::with_offset(5_000));
    let us_ts = [3_000u64, 13_000]; // common 8_000 .. 18_000
    let values = [10.0f32, 20.0];

    let mid = aligner
        .resample_linear(13_000, &us_ts, &values, Modality::UltrasoundProbe)
        .expect("interpolated value");
    assert_close(mid, 15.0, 1e-4, "resampled midpoint");

    assert!(aligner
        .resample_linear(50_000, &us_ts, &values, Modality::UltrasoundProbe)
        .is_none());
}

// ---------------------------------------------------------------------------
// 3. VolumetricReconstructor
// ---------------------------------------------------------------------------

#[test]
fn reconstructor_bounding_box_matches_slice_world_placement() {
    // Two 4x4 slices at 1 mm pitch span 0..3 mm in their local x and y.
    // Placing them at z = 0 mm and z = 2 mm gives a world bounding box of
    // 4 x 4 x 3 voxels at a 1 mm voxel size.
    let voxel_mm = 1.0;
    let mut recon = VolumetricReconstructor::<512>::new(voxel_mm);

    let base = SliceGeometry::new(4, 4, 1.0, CoordinateTransformer::IDENTITY).unwrap();
    let raised = SliceGeometry::new(
        4,
        4,
        1.0,
        CoordinateTransformer::from_translation_mm(0.0, 0.0, 2.0),
    )
    .unwrap();

    recon.add_slice(&base, &[1.0; 16]).unwrap();
    recon.add_slice(&raised, &[2.0; 16]).unwrap();

    assert_eq!(recon.slice_count(), 2);
    assert_eq!(recon.dims(), (4, 4, 3));

    let volume = recon.volume();
    assert_eq!(volume.dims, (4, 4, 3));
    assert_eq!(volume.voxel_count, 48);

    // Sampling recovers each slice's contribution in the world frame.
    assert_close(
        recon.value_at(&SpatialCoordinate::new(0.0, 0.0, 0.0)),
        1.0,
        1e-6,
        "lower slice",
    );
    assert_close(
        recon.value_at(&SpatialCoordinate::new(3.0, 3.0, 2.0)),
        2.0,
        1e-6,
        "upper slice",
    );
    // The gap between the two planes was never filled.
    assert!(recon
        .value_at_checked(&SpatialCoordinate::new(0.0, 0.0, 1.0))
        .is_none());
}

#[test]
fn reconstructor_handles_orthogonal_slice_orientations() {
    // Slice A lies in the world XY plane; slice B is rotated 90 degrees about
    // X so it stands up in the XZ plane. Bounding box: 4 x 4 x 4 voxels.
    let mut recon = VolumetricReconstructor::<512>::new(1.0);

    let flat = SliceGeometry::new(4, 4, 1.0, CoordinateTransformer::IDENTITY).unwrap();
    let upright = SliceGeometry::new(
        4,
        4,
        1.0,
        CoordinateTransformer::new(rotation_x(FRAC_PI_2), Vector::new([0.0, 0.0, 0.0])),
    )
    .unwrap();

    recon.add_slice(&flat, &[1.0; 16]).unwrap();
    recon.add_slice(&upright, &[9.0; 16]).unwrap();

    assert_eq!(recon.dims(), (4, 4, 4));
    assert_eq!(recon.volume().voxel_count, 64);

    // The upright slice reaches the top of the box at y = 0.
    assert_close(
        recon.value_at(&SpatialCoordinate::new(3.0, 0.0, 3.0)),
        9.0,
        1e-6,
        "upright slice top",
    );
}

#[test]
fn reconstructor_places_a_slice_through_the_calibrated_probe_frame() {
    // A B-mode slice expressed in the probe frame lands under the probe, in
    // negative world z (i.e. inside the tissue).
    let cal = CalibrationSet::standard();
    let mut recon = VolumetricReconstructor::<4096>::new(1.0);

    let bmode = SliceGeometry::new(4, 4, 1.0, cal.to_world(Modality::UltrasoundProbe)).unwrap();
    recon.add_slice(&bmode, &[4.0; 16]).unwrap();

    assert_eq!(recon.dims(), (4, 1, 4));
    let origin = recon.origin_world();
    assert_close(origin.x, 18.0, 1e-3, "origin x");
    assert_close(origin.z, -3.0, 1e-3, "origin z");
    assert_close(
        recon.value_at(&SpatialCoordinate::new(19.0, 0.0, -2.0)),
        4.0,
        1e-6,
        "probe sample",
    );
}
