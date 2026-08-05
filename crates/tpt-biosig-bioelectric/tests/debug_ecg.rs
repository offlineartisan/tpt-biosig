use tpt_biosig_dsp::HighpassFilter;
use tpt_biosig_dsp::LowpassFilter;

#[test]
fn impulse_test() {
    // Feed a single-unit impulse and watch the highpass output.
    let mut hp = HighpassFilter::new(250.0, 2.0, 0.7);
    let mut out = Vec::new();
    for i in 0..20 {
        let x = if i == 5 { 1.0 } else { 0.0 };
        out.push(hp.process(x));
    }
    println!("HP impulse resp: {:?}", out);

    let mut lp = LowpassFilter::new(250.0, 15.0, 0.7);
    let mut out2 = Vec::new();
    for i in 0..20 {
        let x = if i == 5 { 1.0 } else { 0.0 };
        out2.push(lp.process(x));
    }
    println!("LP impulse resp: {:?}", out2);

    // Sine at 10 Hz through the 2 Hz HP; print the tail samples.
    let mut hp3 = HighpassFilter::new(250.0, 2.0, 0.7);
    let mut tail = Vec::new();
    for i in 0..620 {
        let t = i as f32 / 250.0;
        let y = hp3.process((2.0 * 3.14159 * 10.0 * t).sin());
        if i >= 610 {
            tail.push(y);
        }
    }
    println!("HP 10Hz sine tail (last 10): {:?}", tail);

    // 10 Hz sine through the 15 Hz LP; print the tail samples.
    let mut lp3 = LowpassFilter::new(250.0, 15.0, 0.7);
    let mut tail2 = Vec::new();
    for i in 0..620 {
        let t = i as f32 / 250.0;
        let y = lp3.process((2.0 * 3.14159 * 10.0 * t).sin());
        if i >= 610 {
            tail2.push(y);
        }
    }
    println!("LP 10Hz sine tail (last 10): {:?}", tail2);
}
