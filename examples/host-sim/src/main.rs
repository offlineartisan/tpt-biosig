//! Host-side simulation harness — exercises the `no_std` pipelines on synthetic
//! signals so the algorithms can be validated without any hardware.

use tpt_biosig_optical::vein::{NirFrame, VesselTopology};
use tpt_biosig_optical::PpgProcessor;

fn main() {
    println!("=== tpt-biosig host-sim ===\n");

    // --- PPG / SpO2 -------------------------------------------------------
    let fs = 100.0_f32;
    let bpm = 75.0_f32;
    let n = (fs * 12.0) as usize; // 12 seconds
    let mut ppg = PpgProcessor::new(fs, 0.3, 250.0);
    let beat_samples = (60.0 / bpm * fs) as usize;
    let pi = std::f32::consts::PI;

    for k in 0..n {
        let t = k as f32 / fs;
        let phase = (k % beat_samples) as f32 / fs;
        // Systolic Gaussian pulse per beat + slow respiratory baseline wander.
        let sys = (-((phase - 0.2).powi(2)) / (2.0 * 0.04)).exp();
        let wander = 0.1 * (2.0 * pi * 0.25 * t).sin();
        let ir = 2.0 + sys + wander;
        let red = 1.0 + 0.6 * sys + 0.5 * wander;
        let _ = ppg.update(red, ir);
    }
    println!("[PPG] BPM:  {:.1} (target 75.0)", ppg.bpm());
    println!("[PPG] SpO2: {:.1}%", ppg.spo2());

    // --- NIR vein segmentation -------------------------------------------
    let mut frame = NirFrame::<1024>::new(32, 32);
    for p in frame.pixels.iter_mut() {
        *p = 200;
    }
    for y in 4..28 {
        for x in 15..18 {
            frame.pixels[frame.idx(x, y)] = 40; // main vein (3px)
        }
    }
    for x in 15..26 {
        for y in 15..18 {
            frame.pixels[frame.idx(x, y)] = 40; // branch (3px)
        }
    }
    frame.preprocess();
    let (w, h) = (frame.w, frame.h);
    let mut mask = frame.segment(0.3, 128.0, 4);
    let mut cleaned = [0u8; 1024];
    NirFrame::<1024>::opening(&mask, w, h, &mut cleaned);
    NirFrame::<1024>::closing(&cleaned, w, h, &mut mask);
    NirFrame::<1024>::skeletonize(&mut mask, w, h);

    let topo = VesselTopology::from_skeleton::<1024>(&mask, w, h);
    println!(
        "[VEIN] components={} vessel_px={} endpoints={} junctions={}",
        topo.components, topo.total_vessel_pixels, topo.endpoints, topo.junctions
    );

    if topo.total_vessel_pixels > 10 && topo.junctions >= 1 {
        println!("\nhost-sim OK: pipelines produced expected outputs.");
    } else {
        println!("\nhost-sim WARNING: vein topology looks wrong.");
    }
}
