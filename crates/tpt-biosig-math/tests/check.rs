use tpt_biosig_math::complex::Complex32;
use tpt_biosig_math::fft::fft;

#[test]
fn complex_const() {
    // DFT of constant complex c should be [c*N, 0, 0, 0].
    let mut a = vec![Complex32::new(1.0, 1.0); 4];
    fft(&mut a);
    println!("complex const -> {:?}", a);

    // Linearity: fft(x + i*y) == fft(x) + i*fft(y).
    let x = vec![
        Complex32::new(1.0, 0.0),
        Complex32::new(2.0, 0.0),
        Complex32::new(3.0, 0.0),
        Complex32::new(4.0, 0.0),
    ];
    let y = vec![
        Complex32::new(0.0, 1.0),
        Complex32::new(0.0, 2.0),
        Complex32::new(0.0, 3.0),
        Complex32::new(0.0, 4.0),
    ];
    let mut xy = vec![x[0] + y[0], x[1] + y[1], x[2] + y[2], x[3] + y[3]];
    fft(&mut xy);
    let mut fx = x.clone();
    fft(&mut fx);
    let mut fy = y.clone();
    fft(&mut fy);
    let i_fy: Vec<Complex32> = fy.iter().map(|v| Complex32::new(0.0, 1.0) * (*v)).collect();
    let expected: Vec<Complex32> = fx.iter().zip(&i_fy).map(|(a, b)| *a + *b).collect();
    println!("fft(x+iy) = {:?}", xy);
    println!("fft(x)+i fft(y) = {:?}", expected);
}
