//! FHIR R5 export.
//!
//! Builds a `Bundle` of `Observation` / `ImagingStudy` resources from a
//! session's packets, reusing the `no_std` mapping helpers in
//! [`tpt_biosig_core::fhir`] and expanding them into full JSON resources.

use serde_json::{json, Value};
use tpt_biosig_core::fhir::{
    impedance_to_observation, ppg_to_observation, ultrasound_to_imaging_study, ImagingStudy,
    Observation,
};
use tpt_biosig_core::raw::BiometricPacket;

use crate::store::{PacketQuery, SessionMeta, SessionStore, StoreError};

/// UCUM system URI used for `valueQuantity.system`.
pub const UCUM_SYSTEM: &str = "http://unitsofmeasure.org";
/// LOINC system URI used for `code.coding.system`.
pub const LOINC_SYSTEM: &str = "http://loinc.org";
/// Default cap on the number of `Observation` resources per export.
pub const DEFAULT_MAX_OBSERVATIONS: usize = 2_000;

/// Render a core [`Observation`] as a FHIR R5 JSON resource.
#[must_use]
pub fn observation_to_json(o: &Observation, subject: &str) -> Value {
    json!({
        "resourceType": "Observation",
        "id": o.id.as_str(),
        "status": "final",
        "subject": { "identifier": { "value": subject } },
        "code": {
            "coding": [{ "system": LOINC_SYSTEM, "code": o.code.as_str() }]
        },
        "valueQuantity": {
            "value": o.value,
            "unit": o.unit.as_str(),
            "system": UCUM_SYSTEM,
            "code": o.unit.as_str()
        },
        "issued": o.issued_us
    })
}

/// Render a core [`ImagingStudy`] as a FHIR R5 JSON resource.
#[must_use]
pub fn imaging_study_to_json(s: &ImagingStudy, subject: &str) -> Value {
    json!({
        "resourceType": "ImagingStudy",
        "id": s.id.as_str(),
        "status": "available",
        "subject": { "identifier": { "value": subject } },
        "numberOfSeries": 1,
        "numberOfInstances": s.number_of_frames,
        "series": [{
            "uid": s.id.as_str(),
            "modality": { "code": s.modality.as_str() },
            "numberOfInstances": s.number_of_frames,
            "started": s.started_us
        }]
    })
}

/// Convert a single packet into zero or more FHIR resources.
#[must_use]
pub fn packet_to_resources(p: &BiometricPacket, subject: &str) -> Vec<Value> {
    match p {
        BiometricPacket::Ppg(s) => vec![observation_to_json(&ppg_to_observation(s), subject)],
        BiometricPacket::Impedance(m) => {
            vec![observation_to_json(&impedance_to_observation(m), subject)]
        }
        BiometricPacket::Ultrasound(f) => {
            vec![imaging_study_to_json(
                &ultrasound_to_imaging_study(f),
                subject,
            )]
        }
        // IMU / pupil / NIR are not mapped to FHIR resources yet; they are
        // exported through the raw packet endpoints instead.
        BiometricPacket::Imu(_) | BiometricPacket::Pupil(_) | BiometricPacket::Nir(_) => Vec::new(),
    }
}

/// Build a FHIR R5 `Bundle` (type `collection`) for one session.
///
/// At most `max_observations` packets are mapped; older packets are dropped
/// first so the export always ends at the session's most recent data.
///
/// # Errors
/// Propagates [`StoreError`] when the session is unknown or unreadable.
pub fn export_session_bundle(
    store: &dyn SessionStore,
    session_id: &str,
    max_observations: usize,
) -> Result<Value, StoreError> {
    let meta: SessionMeta = store.get_session(session_id)?;
    let mut query = PacketQuery::all();
    query.limit = Some(max_observations);
    let packets = store.query_packets(session_id, &query)?;

    let entries: Vec<Value> = packets
        .iter()
        .flat_map(|p| packet_to_resources(p, &meta.subject))
        .map(|resource| json!({ "resource": resource }))
        .collect();

    tracing::debug!(
        session = session_id,
        resources = entries.len(),
        "built FHIR bundle"
    );

    Ok(json!({
        "resourceType": "Bundle",
        "id": format!("bundle-{}", meta.id),
        "type": "collection",
        "timestamp": meta.created_us,
        "meta": {
            "source": format!("tpt-biosig-dashboard/{}", meta.id),
            "tag": [{ "code": "de-identified" }]
        },
        "total": entries.len(),
        "entry": entries
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{seed_demo_session, BackendSessionStore};

    #[test]
    fn bundle_contains_observations() {
        let store = BackendSessionStore::in_memory();
        seed_demo_session(&store, "s1", 4).expect("seed");
        let bundle = export_session_bundle(&store, "s1", 100).expect("export");
        assert_eq!(bundle["resourceType"], "Bundle");
        let entries = bundle["entry"].as_array().expect("entries");
        // 4 PPG + 4 impedance observations + 1 ultrasound imaging study.
        assert_eq!(entries.len(), 9);
        assert_eq!(entries[0]["resource"]["resourceType"], "Observation");
        assert_eq!(
            entries[0]["resource"]["subject"]["identifier"]["value"],
            "subject-0001"
        );
    }

    #[test]
    fn unmapped_modalities_are_skipped() {
        let nir = BiometricPacket::Nir(tpt_biosig_core::raw::NirImage {
            pixels: heapless::Vec::new(),
            width: 0,
            height: 0,
        });
        assert!(packet_to_resources(&nir, "s").is_empty());
    }
}
