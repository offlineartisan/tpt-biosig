//! InfluxDB line-protocol formatting for numeric biometric measurements.

use tpt_biosig_core::raw::BiometricPacket;

/// Render a packet as an InfluxDB line-protocol line, e.g.
/// `ppg,device=dev01 red=123,ir=456 <timestamp_ns>`. Returns `None` for imaging
/// frames (binary; handled separately).
pub fn to_line_protocol(p: &BiometricPacket, device: &str, timestamp_ns: i64) -> Option<String> {
    match p {
        BiometricPacket::Ppg(s) => Some(format!(
            "ppg,device={} red={},ir={} {}", device, s.red, s.ir, timestamp_ns
        )),
        BiometricPacket::Imu(s) => Some(format!(
            "imu,device={} ax={},ay={},az={},gx={},gy={},gz={} {}",
            device, s.ax, s.ay, s.az, s.gx, s.gy, s.gz, timestamp_ns
        )),
        BiometricPacket::Impedance(s) => Some(format!(
            "impedance,device={},pair={}-{} magnitude={},phase_deg={} {}",
            device, s.electrode_pair.0, s.electrode_pair.1, s.magnitude, s.phase_deg, timestamp_ns
        )),
        BiometricPacket::Pupil(s) => Some(format!(
            "pupil,device={} centroid_x={},centroid_y={},radius={} {}",
            device, s.centroid_x, s.centroid_y, s.radius, timestamp_ns
        )),
        // Imaging frames are stored as binary blobs, not line protocol.
        BiometricPacket::Ultrasound(_) | BiometricPacket::Nir(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_biosig_core::raw::PpgRawSample;

    #[test]
    fn formats_ppg() {
        let p = BiometricPacket::Ppg(PpgRawSample::new(1, 2, 0));
        let line = to_line_protocol(&p, "dev01", 123456).unwrap();
        assert!(line.starts_with("ppg,device=dev01 red=1,ir=2 123456"));
    }
}
