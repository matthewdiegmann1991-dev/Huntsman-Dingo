#![forbid(unsafe_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyScope {
    PublicOrAuthorisedAsset,
    PrivateIndividual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationPrecision {
    ExactAsset,
    District,
    City,
    Region,
    Suppressed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeoObservation {
    pub lat: f64,
    pub lon: f64,
    pub accuracy_meters: f64,
    pub precision: LocationPrecision,
}

impl GeoObservation {
    pub fn validated(
        lat: f64,
        lon: f64,
        accuracy_meters: f64,
        scope: PrivacyScope,
    ) -> Result<Self, &'static str> {
        if !lat.is_finite() || !(-90.0..=90.0).contains(&lat) {
            return Err("latitude must be finite and within -90..=90");
        }
        if !lon.is_finite() || !(-180.0..=180.0).contains(&lon) {
            return Err("longitude must be finite and within -180..=180");
        }
        if !accuracy_meters.is_finite() || accuracy_meters < 0.0 {
            return Err("accuracy_meters must be finite and non-negative");
        }
        if matches!(scope, PrivacyScope::PrivateIndividual) {
            let coarse_lat = (lat * 10.0).round() / 10.0;
            let coarse_lon = (lon * 10.0).round() / 10.0;
            return Ok(Self {
                lat: coarse_lat,
                lon: coarse_lon,
                accuracy_meters: accuracy_meters.max(10_000.0),
                precision: LocationPrecision::Suppressed,
            });
        }
        let precision = if accuracy_meters <= 50.0 {
            LocationPrecision::ExactAsset
        } else if accuracy_meters <= 2_000.0 {
            LocationPrecision::District
        } else if accuracy_meters <= 25_000.0 {
            LocationPrecision::City
        } else {
            LocationPrecision::Region
        };
        Ok(Self {
            lat,
            lon,
            accuracy_meters,
            precision,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WirelessObservation {
    pub bssid: String,
    pub ssid: Option<String>,
    pub observed_utc: u64,
    pub source_host: String,
}

impl WirelessObservation {
    pub fn is_valid_bssid(&self) -> bool {
        let parts: Vec<&str> = self.bssid.split(':').collect();
        parts.len() == 6
            && parts
                .iter()
                .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
    }

    pub fn proves_person_identity(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_finite_and_out_of_range_coords() {
        assert!(
            GeoObservation::validated(f64::NAN, 153.0, 10.0, PrivacyScope::PublicOrAuthorisedAsset)
                .is_err()
        );
        assert!(
            GeoObservation::validated(95.0, 153.0, 10.0, PrivacyScope::PublicOrAuthorisedAsset)
                .is_err()
        );
        assert!(
            GeoObservation::validated(-27.4, 200.0, 10.0, PrivacyScope::PublicOrAuthorisedAsset)
                .is_err()
        );
        assert!(
            GeoObservation::validated(-27.4, 153.0, -1.0, PrivacyScope::PublicOrAuthorisedAsset)
                .is_err()
        );
    }

    #[test]
    fn suppresses_precision_for_private_individuals() {
        let obs =
            GeoObservation::validated(-27.4698, 153.0251, 5.0, PrivacyScope::PrivateIndividual)
                .ok();
        assert!(obs.is_some());
        if let Some(o) = obs {
            assert_eq!(o.precision, LocationPrecision::Suppressed);
            assert!(o.accuracy_meters >= 10_000.0);
        }
    }

    #[test]
    fn classifies_authorised_asset_precision_by_radius() {
        let exact = GeoObservation::validated(
            -27.4698,
            153.0251,
            15.0,
            PrivacyScope::PublicOrAuthorisedAsset,
        )
        .ok();
        assert_eq!(
            exact.map(|o| o.precision),
            Some(LocationPrecision::ExactAsset)
        );
        let city = GeoObservation::validated(
            -27.4698,
            153.0251,
            10_000.0,
            PrivacyScope::PublicOrAuthorisedAsset,
        )
        .ok();
        assert_eq!(city.map(|o| o.precision), Some(LocationPrecision::City));
    }

    #[test]
    fn wireless_bssid_validation_and_identity_guard() {
        let w = WirelessObservation {
            bssid: "aa:bb:cc:dd:ee:ff".to_string(),
            ssid: Some("PublicCafe".to_string()),
            observed_utc: 1_797_724_000,
            source_host: "wigle.net".to_string(),
        };
        assert!(w.is_valid_bssid());
        assert!(!w.proves_person_identity());

        let bad = WirelessObservation {
            bssid: "not-a-mac".to_string(),
            ..w
        };
        assert!(!bad.is_valid_bssid());
    }
}
