//! Cross-modal temporal alignment.
//!
//! Each sensor timestamps its samples with its own free-running microsecond
//! counter. Fusion needs those samples expressed on a single *common clock*.
//! A [`ClockModel`] describes one sensor's counter as an affine function of the
//! common clock (a constant offset plus a linear drift), and
//! [`TemporalAligner`] holds one model per [`Modality`] and provides
//! nearest-neighbour pairing and linear resampling across modalities.
//!
//! All timestamps are microseconds. Sensor-local timestamps are `u64` (raw
//! counters); common-clock timestamps are `i64` so that a sensor which started
//! before the common epoch can still be represented.

use crate::calibration::Modality;
use math::scalar::round;

/// Affine model of one sensor's clock relative to the common clock.
///
/// The forward mapping is
///
/// ```text
/// common_us = local_us + offset_us + (local_us - epoch_us) * drift_ppm * 1e-6
/// ```
///
/// so `offset_us` is the correction at `epoch_us` and `drift_ppm` captures the
/// relative frequency error of the sensor oscillator in parts per million.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockModel {
    /// Sensor-local timestamp at which `offset_us` was measured.
    pub epoch_us: u64,
    /// Constant correction added to sensor-local time, in microseconds.
    pub offset_us: i64,
    /// Relative frequency error of the sensor clock, in parts per million.
    pub drift_ppm: f32,
}

impl ClockModel {
    /// A model with no offset and no drift: the sensor already runs on the
    /// common clock.
    pub const IDEAL: Self = Self {
        epoch_us: 0,
        offset_us: 0,
        drift_ppm: 0.0,
    };

    /// Build a full model.
    pub const fn new(epoch_us: u64, offset_us: i64, drift_ppm: f32) -> Self {
        Self {
            epoch_us,
            offset_us,
            drift_ppm,
        }
    }

    /// A pure constant offset, with no drift.
    pub const fn with_offset(offset_us: i64) -> Self {
        Self::new(0, offset_us, 0.0)
    }

    /// A constant offset plus a drift term, referenced to sensor time zero.
    pub const fn with_offset_and_drift(offset_us: i64, drift_ppm: f32) -> Self {
        Self::new(0, offset_us, drift_ppm)
    }

    /// Drift correction (microseconds) accumulated at `local_us`.
    #[inline]
    fn drift_correction_us(&self, local_us: i64) -> i64 {
        if self.drift_ppm == 0.0 {
            return 0;
        }
        let elapsed = local_us - self.epoch_us as i64;
        round(elapsed as f32 * self.drift_ppm * 1e-6) as i64
    }

    /// Convert a sensor-local timestamp to the common clock.
    pub fn to_common(&self, local_us: u64) -> i64 {
        let local = local_us as i64;
        local + self.offset_us + self.drift_correction_us(local)
    }

    /// Convert a common-clock timestamp back to this sensor's local counter.
    ///
    /// The drift term is inverted by fixed-point iteration, which converges in
    /// a couple of steps for realistic (sub-1000 ppm) drifts and keeps the
    /// arithmetic in `i64` so large counters do not lose precision.
    pub fn to_local(&self, common_us: i64) -> i64 {
        let base = common_us - self.offset_us;
        let mut local = base;
        let mut i = 0;
        while i < 4 {
            let next = base - self.drift_correction_us(local);
            if next == local {
                break;
            }
            local = next;
            i += 1;
        }
        local
    }
}

impl Default for ClockModel {
    fn default() -> Self {
        Self::IDEAL
    }
}

/// A sample in one modality matched to the nearest sample of another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearestMatch {
    /// Index into the candidate timestamp slice.
    pub index: usize,
    /// Common-clock timestamp of the matched candidate, in microseconds.
    pub common_ts_us: i64,
    /// Signed residual `query_common - candidate_common`, in microseconds.
    pub skew_us: i64,
}

impl NearestMatch {
    /// Magnitude of [`Self::skew_us`].
    #[inline]
    pub fn abs_skew_us(&self) -> u64 {
        self.skew_us.unsigned_abs()
    }
}

/// A pair of samples from two modalities, matched on the common clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplePair {
    /// Index into the first modality's timestamp slice.
    pub a_index: usize,
    /// Index into the second modality's timestamp slice.
    pub b_index: usize,
    /// Common-clock timestamp of the first modality's sample, in microseconds.
    pub common_ts_us: i64,
    /// Signed residual `a_common - b_common`, in microseconds.
    pub skew_us: i64,
}

impl SamplePair {
    /// Magnitude of [`Self::skew_us`].
    #[inline]
    pub fn abs_skew_us(&self) -> u64 {
        self.skew_us.unsigned_abs()
    }
}

/// Synchronises timestamps from every [`Modality`] onto one common clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TemporalAligner {
    clocks: [ClockModel; Modality::COUNT],
}

impl TemporalAligner {
    /// Build from explicit per-modality clock models, in [`Modality::ALL`] order.
    pub const fn new(clocks: [ClockModel; Modality::COUNT]) -> Self {
        Self { clocks }
    }

    /// An aligner in which every sensor already runs on the common clock.
    pub const fn ideal() -> Self {
        Self::new([ClockModel::IDEAL; Modality::COUNT])
    }

    /// The clock model currently registered for `modality`.
    #[inline]
    pub fn clock(&self, modality: Modality) -> ClockModel {
        self.clocks[modality.index()]
    }

    /// Register a clock model for `modality` (e.g. after a sync beacon).
    #[inline]
    pub fn set_clock(&mut self, modality: Modality, clock: ClockModel) {
        self.clocks[modality.index()] = clock;
    }

    /// Builder-style variant of [`Self::set_clock`].
    pub fn with_clock(mut self, modality: Modality, clock: ClockModel) -> Self {
        self.set_clock(modality, clock);
        self
    }

    /// Map a sensor-local timestamp onto the common clock.
    #[inline]
    pub fn align(&self, modality_ts_us: u64, modality: Modality) -> i64 {
        self.clocks[modality.index()].to_common(modality_ts_us)
    }

    /// Map a common-clock timestamp back onto a sensor's local counter.
    #[inline]
    pub fn to_modality(&self, common_ts_us: i64, modality: Modality) -> i64 {
        self.clocks[modality.index()].to_local(common_ts_us)
    }

    /// Signed common-clock skew between one sample of `a` and one of `b`.
    pub fn skew_us(&self, a_ts_us: u64, a: Modality, b_ts_us: u64, b: Modality) -> i64 {
        self.align(a_ts_us, a) - self.align(b_ts_us, b)
    }

    /// Find the sample of `candidate` whose aligned timestamp is closest to the
    /// aligned `query_ts_us` of `query`.
    ///
    /// `candidate_ts_us` need not be sorted. Returns `None` for an empty
    /// candidate slice.
    pub fn nearest(
        &self,
        query_ts_us: u64,
        query: Modality,
        candidate_ts_us: &[u64],
        candidate: Modality,
    ) -> Option<NearestMatch> {
        let q = self.align(query_ts_us, query);
        let mut best: Option<NearestMatch> = None;
        for (index, &ts) in candidate_ts_us.iter().enumerate() {
            let c = self.align(ts, candidate);
            let skew_us = q - c;
            let magnitude = skew_us.unsigned_abs();
            let better = match &best {
                None => true,
                Some(b) => magnitude < b.abs_skew_us(),
            };
            if better {
                best = Some(NearestMatch {
                    index,
                    common_ts_us: c,
                    skew_us,
                });
            }
        }
        best
    }

    /// Pair every sample of modality `a` with its nearest aligned sample of
    /// modality `b`.
    ///
    /// Pairs whose absolute skew exceeds `max_skew_us` are dropped; pass
    /// [`u64::MAX`] to accept every pair. Output is written into a
    /// stack-allocated [`heapless::Vec`]; once it is full, remaining pairs are
    /// silently skipped, so size `N` to the expected sample count.
    pub fn pair_nearest<const N: usize>(
        &self,
        a_ts_us: &[u64],
        a: Modality,
        b_ts_us: &[u64],
        b: Modality,
        max_skew_us: u64,
    ) -> heapless::Vec<SamplePair, N> {
        let mut out: heapless::Vec<SamplePair, N> = heapless::Vec::new();
        for (a_index, &ts) in a_ts_us.iter().enumerate() {
            let Some(m) = self.nearest(ts, a, b_ts_us, b) else {
                break;
            };
            if m.abs_skew_us() > max_skew_us {
                continue;
            }
            let pair = SamplePair {
                a_index,
                b_index: m.index,
                common_ts_us: self.align(ts, a),
                skew_us: m.skew_us,
            };
            if out.push(pair).is_err() {
                break;
            }
        }
        out
    }

    /// Linearly resample a modality's value series at a common-clock instant.
    ///
    /// `src_ts_us` must be sorted ascending and the same length as
    /// `src_values`. Returns `None` when the inputs are inconsistent or when
    /// `target_common_us` lies outside the covered interval (no extrapolation).
    pub fn resample_linear(
        &self,
        target_common_us: i64,
        src_ts_us: &[u64],
        src_values: &[f32],
        src: Modality,
    ) -> Option<f32> {
        if src_ts_us.is_empty() || src_ts_us.len() != src_values.len() {
            return None;
        }
        if src_ts_us.len() == 1 {
            return if self.align(src_ts_us[0], src) == target_common_us {
                Some(src_values[0])
            } else {
                None
            };
        }
        let first = self.align(src_ts_us[0], src);
        let last = self.align(src_ts_us[src_ts_us.len() - 1], src);
        if target_common_us < first || target_common_us > last {
            return None;
        }
        for i in 1..src_ts_us.len() {
            let t0 = self.align(src_ts_us[i - 1], src);
            let t1 = self.align(src_ts_us[i], src);
            if target_common_us >= t0 && target_common_us <= t1 {
                let span = t1 - t0;
                if span <= 0 {
                    return Some(src_values[i - 1]);
                }
                let w = (target_common_us - t0) as f32 / span as f32;
                return Some(src_values[i - 1] + w * (src_values[i] - src_values[i - 1]));
            }
        }
        None
    }
}

impl Default for TemporalAligner {
    fn default() -> Self {
        Self::ideal()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use math::scalar::abs;

    const NIR: Modality = Modality::NirCamera;
    const US: Modality = Modality::UltrasoundProbe;

    /// NIR is the reference clock; the ultrasound counter reads 5 ms behind it.
    fn aligner() -> TemporalAligner {
        TemporalAligner::ideal()
            .with_clock(NIR, ClockModel::IDEAL)
            .with_clock(US, ClockModel::with_offset(5_000))
    }

    #[test]
    fn offset_is_applied_on_alignment() {
        let a = aligner();
        assert_eq!(a.align(0, NIR), 0);
        assert_eq!(a.align(10_000, NIR), 10_000);
        assert_eq!(a.align(3_000, US), 8_000);
        assert_eq!(a.align(13_000, US), 18_000);
    }

    #[test]
    fn alignment_round_trips_to_local() {
        let a = aligner();
        assert_eq!(a.to_modality(a.align(3_000, US), US), 3_000);
        let drifty = TemporalAligner::ideal()
            .with_clock(US, ClockModel::with_offset_and_drift(-250, 120.0));
        for ts in [0u64, 1_000, 250_000, 4_000_000] {
            let common = drifty.align(ts, US);
            assert_eq!(drifty.to_modality(common, US), ts as i64, "ts {}", ts);
        }
    }

    #[test]
    fn drift_accumulates_linearly() {
        let m = ClockModel::with_offset_and_drift(0, 100.0); // 100 ppm
        assert_eq!(m.to_common(0), 0);
        // 1 s of local time accrues 100 us of drift.
        assert_eq!(m.to_common(1_000_000), 1_000_100);
    }

    #[test]
    fn nearest_picks_the_closest_aligned_sample() {
        let a = aligner();
        // Ultrasound local stamps align to common 8_000 / 18_000 / 28_000.
        let us_ts = [3_000u64, 13_000, 23_000];

        let m = a.nearest(10_000, NIR, &us_ts, US).unwrap();
        assert_eq!(m.index, 0);
        assert_eq!(m.common_ts_us, 8_000);
        assert_eq!(m.skew_us, 2_000);

        let m = a.nearest(20_000, NIR, &us_ts, US).unwrap();
        assert_eq!(m.index, 1);
        assert_eq!(m.common_ts_us, 18_000);
        assert_eq!(m.skew_us, 2_000);

        let m = a.nearest(30_000, NIR, &us_ts, US).unwrap();
        assert_eq!(m.index, 2);
        assert_eq!(m.skew_us, 2_000);
    }

    #[test]
    fn nearest_without_offset_correction_would_mismatch() {
        // Sanity check that the offset actually changes the pairing decision.
        let naive = TemporalAligner::ideal();
        let us_ts = [3_000u64, 13_000, 23_000];
        let naive_match = naive.nearest(10_000, NIR, &us_ts, US).unwrap();
        assert_eq!(naive_match.index, 1); // 13_000 is nearest 10_000 unaligned
        let corrected = aligner().nearest(10_000, NIR, &us_ts, US).unwrap();
        assert_eq!(corrected.index, 0);
    }

    #[test]
    fn nearest_returns_none_for_empty_candidates() {
        assert!(aligner().nearest(1_000, NIR, &[], US).is_none());
    }

    #[test]
    fn pairing_respects_the_skew_budget() {
        let a = aligner();
        let nir_ts = [0u64, 10_000, 20_000, 30_000];
        let us_ts = [3_000u64, 13_000, 23_000];

        let all = a.pair_nearest::<8>(&nir_ts, NIR, &us_ts, US, u64::MAX);
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].b_index, 0);
        assert_eq!(all[0].skew_us, -8_000); // 0 vs 8_000
        assert_eq!(all[1].b_index, 0);
        assert_eq!(all[2].b_index, 1);
        assert_eq!(all[3].b_index, 2);

        // A 3 ms budget rejects the first sample (8 ms skew) only.
        let tight = a.pair_nearest::<8>(&nir_ts, NIR, &us_ts, US, 3_000);
        assert_eq!(tight.len(), 3);
        assert_eq!(tight[0].a_index, 1);
        assert_eq!(tight[0].b_index, 0);
    }

    #[test]
    fn pairing_stops_when_output_is_full() {
        let a = aligner();
        let nir_ts = [0u64, 10_000, 20_000, 30_000];
        let us_ts = [3_000u64, 13_000, 23_000];
        let capped = a.pair_nearest::<2>(&nir_ts, NIR, &us_ts, US, u64::MAX);
        assert_eq!(capped.len(), 2);
    }

    #[test]
    fn linear_resampling_interpolates_between_aligned_samples() {
        let a = aligner();
        let us_ts = [3_000u64, 13_000]; // common 8_000 .. 18_000
        let values = [10.0f32, 20.0];
        let v = a.resample_linear(13_000, &us_ts, &values, US).unwrap();
        assert!(abs(v - 15.0) < 1e-4, "v = {}", v);
        assert!(abs(a.resample_linear(8_000, &us_ts, &values, US).unwrap() - 10.0) < 1e-4);
        assert!(abs(a.resample_linear(18_000, &us_ts, &values, US).unwrap() - 20.0) < 1e-4);
    }

    #[test]
    fn linear_resampling_refuses_to_extrapolate() {
        let a = aligner();
        let us_ts = [3_000u64, 13_000];
        let values = [10.0f32, 20.0];
        assert!(a.resample_linear(7_999, &us_ts, &values, US).is_none());
        assert!(a.resample_linear(18_001, &us_ts, &values, US).is_none());
        assert!(a.resample_linear(0, &[], &[], US).is_none());
        assert!(a.resample_linear(0, &us_ts, &values[..1], US).is_none());
    }
}
