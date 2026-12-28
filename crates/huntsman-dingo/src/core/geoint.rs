#![forbid(unsafe_code)]

//! Curated discovery catalogue for authoritative Australian geospatial sources.
//!
//! This module describes discovery entry points, not a mirror of source data.
//! Individual dataset metadata, licence, observation date, CRS and positional
//! accuracy must be captured at ingestion time; catalogue inclusion is not
//! evidence that a particular layer is current or fit for a specific purpose.

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Jurisdiction {
    Australia,
    Queensland,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DataTheme {
    Foundation,
    StatisticalBoundaries,
    Elevation,
    EarthObservation,
    Cadastre,
    Addressing,
    HistoricalImagery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct DatasetSource {
    pub id: &'static str,
    pub name: &'static str,
    pub jurisdiction: Jurisdiction,
    pub theme: DataTheme,
    pub custodian: &'static str,
    pub discovery_url: &'static str,
    pub coverage: &'static str,
    pub access_notes: &'static str,
    pub currency_notes: &'static str,
}

pub const CATALOGUE_AS_OF: &str = "2026-12-26";

pub const DATASET_SOURCES: &[DatasetSource] = &[
    DatasetSource {
        id: "au-ga-digital-atlas",
        name: "Digital Atlas of Australia",
        jurisdiction: Jurisdiction::Australia,
        theme: DataTheme::Foundation,
        custodian: "Geoscience Australia",
        discovery_url: "https://www.ga.gov.au/scientific-topics/national-location-information/digital-atlas-of-australia",
        coverage: "Australia",
        access_notes: "Public discovery and analysis platform; follow each dataset's source-custodian link for authoritative downloads and service terms.",
        currency_notes: "Platform page checked 2026-12-26; currency is dataset-specific.",
    },
    DatasetSource {
        id: "au-gnaf",
        name: "Geocoded National Address File (G-NAF)",
        jurisdiction: Jurisdiction::Australia,
        theme: DataTheme::Addressing,
        custodian: "Geoscape Australia; funded and published by the Australian Government",
        discovery_url: "https://www.industry.gov.au/publications/geocoded-national-address-file-g-naf-and-administrative-boundaries-ab-data",
        coverage: "Australia; physical-address coverage",
        access_notes: "Government-distributed address reference data. Use only under the licence attached to the downloaded release. An address point does not identify an occupant, owner or current resident.",
        currency_notes: "Government source describes quarterly updates; record the exact release date and version used.",
    },
    DatasetSource {
        id: "au-ga-composite-gazetteer",
        name: "Composite Gazetteer of Australia",
        jurisdiction: Jurisdiction::Australia,
        theme: DataTheme::Foundation,
        custodian: "Geoscience Australia and jurisdictional naming authorities",
        discovery_url: "https://services.ga.gov.au/gis/rest/services/Composite_Gazetteer_of_Australia/MapServer",
        coverage: "Australia and external territories; feature accuracy varies by jurisdiction",
        access_notes: "National place-name service with JSON and GeoJSON query formats. Place-name point accuracy is not suitable for precise positioning or safety-of-life navigation.",
        currency_notes: "Updated as needed; retain the service metadata and source-authority fields for each feature.",
    },
    DatasetSource {
        id: "qld-place-names",
        name: "Queensland Place Names Gazetteer",
        jurisdiction: Jurisdiction::Queensland,
        theme: DataTheme::Foundation,
        custodian: "Queensland Government place-naming authority",
        discovery_url: "https://www.qld.gov.au/environment/land/title/place-names/search",
        coverage: "Queensland",
        access_notes: "Official gazetted place names, gazettal dates, name origins, locations and alternative names. Download and service formats are described by the Queensland source.",
        currency_notes: "Use the gazetteer release and gazettal date; retain alternative names and authority status.",
    },
    DatasetSource {
        id: "au-ga-elvis",
        name: "ELVIS Elevation Information System",
        jurisdiction: Jurisdiction::Australia,
        theme: DataTheme::Elevation,
        custodian: "Geoscience Australia / ICSM data custodians",
        discovery_url: "https://www.ga.gov.au/scientific-topics/national-location-information/elvis-elevation-information-system",
        coverage: "Australia; coverage and resolution vary by dataset",
        access_notes: "Search by area, inspect metadata and order/download available elevation rasters or point clouds. Check each item licence and capture date.",
        currency_notes: "Platform page updated 2026-11-04; individual surveys have different acquisition dates.",
    },
    DatasetSource {
        id: "au-ga-historical-aerial",
        name: "Historical Aerial Photography Explorer",
        jurisdiction: Jurisdiction::Australia,
        theme: DataTheme::HistoricalImagery,
        custodian: "Geoscience Australia",
        discovery_url: "https://www.ga.gov.au/scientific-topics/national-location-information/historical-aerial-photography",
        coverage: "Australia; archive imagery coverage varies",
        access_notes: "Geoscience Australia reports more than 1.3 million vertical and oblique photographs, searchable and downloadable through the Digital Atlas. Preserve frame identifiers, acquisition dates and scan metadata.",
        currency_notes: "Collection dates 1928–1996; preserve the image/frame acquisition date as observation time.",
    },
    DatasetSource {
        id: "au-ga-digital-earth",
        name: "Digital Earth Australia Knowledge Hub",
        jurisdiction: Jurisdiction::Australia,
        theme: DataTheme::EarthObservation,
        custodian: "Geoscience Australia",
        discovery_url: "https://knowledge.dea.ga.gov.au/",
        coverage: "Australia; product-specific coverage",
        access_notes: "Analysis-ready Earth observation products and documented cloud access methods. Prefer documented COG/cloud access where offered; avoid indiscriminate bulk downloads.",
        currency_notes: "Product-specific; inspect the product currency and version history before analysis.",
    },
    DatasetSource {
        id: "au-abs-asgs-ed4",
        name: "Australian Statistical Geography Standard Edition 4",
        jurisdiction: Jurisdiction::Australia,
        theme: DataTheme::StatisticalBoundaries,
        custodian: "Australian Bureau of Statistics",
        discovery_url: "https://www.abs.gov.au/statistics/standards/australian-statistical-geography-standard-asgs/latest-release",
        coverage: "Australia",
        access_notes: "Digital boundaries are published in GDA2020; GeoPackage and Shapefile are available. ASGS geospatial web services convert boundaries to WGS84 for basemap alignment.",
        currency_notes: "Edition 4 spans July 2026-June 2031 and is progressively released. The 2026 CED release was published 2026-12-16. Do not assume all ABS statistics have transitioned from Edition 3.",
    },
    DatasetSource {
        id: "au-abs-asgs-services",
        name: "ABS ASGS Geospatial Web Services",
        jurisdiction: Jurisdiction::Australia,
        theme: DataTheme::StatisticalBoundaries,
        custodian: "Australian Bureau of Statistics",
        discovery_url: "https://www.abs.gov.au/statistics/standards/australian-statistical-geography-standard-asgs/edition-4-july-2026-june-2031/access-and-downloads/geospatial-web-services",
        coverage: "Australia; services available as structures are published",
        access_notes: "Use the service documentation for current endpoints, layers and supported operations. Preserve the service CRS separately from source-file CRS.",
        currency_notes: "ABS reported a service republication on 2026-12-09; check service metadata at retrieval.",
    },
    DatasetSource {
        id: "qld-qspatial",
        name: "Queensland Spatial Catalogue (QSpatial)",
        jurisdiction: Jurisdiction::Queensland,
        theme: DataTheme::Foundation,
        custodian: "Queensland Government spatial data custodians",
        discovery_url: "https://qldspatial.information.qld.gov.au/catalogue/custom/index.page",
        coverage: "Queensland",
        access_notes: "Discover downloadable datasets and live map services. Formats, access methods and licence conditions vary by individual catalogue record.",
        currency_notes: "Dataset-specific; record each catalogue item's metadata and last-updated value.",
    },
    DatasetSource {
        id: "qld-qscf",
        name: "Queensland Spatial Cadastral Fabric",
        jurisdiction: Jurisdiction::Queensland,
        theme: DataTheme::Cadastre,
        custodian: "Queensland Department of Natural Resources and Mines, Manufacturing and Regional and Rural Development",
        discovery_url: "https://www.nrmmrrd.qld.gov.au/data-mapping/initiatives/cadastral-address-modernisation-project",
        coverage: "Queensland; parcel coverage and attributes vary by release",
        access_notes: "Available as downloads and web services through Queensland Globe, QSpatial and Spatial Portal. This is cadastral geometry, not proof of ownership, occupation or identity.",
        currency_notes: "Check the specific service or download metadata for its update date and effective date.",
    },
    DatasetSource {
        id: "qld-cadastre-access",
        name: "Queensland digital cadastral data access",
        jurisdiction: Jurisdiction::Queensland,
        theme: DataTheme::Cadastre,
        custodian: "Queensland Government",
        discovery_url: "https://www.business.qld.gov.au/running-business/support-services/mapping-data-imagery/data/digital-cadastral/access",
        coverage: "Queensland",
        access_notes: "Describes whole-of-state and area-of-interest cadastral downloads plus web map services. Confirm datum, product lineage and licence for each extract.",
        currency_notes: "Some cadastral products are updated on different schedules; consult the product record.",
    },
    DatasetSource {
        id: "qld-globe",
        name: "Queensland Globe",
        jurisdiction: Jurisdiction::Queensland,
        theme: DataTheme::Foundation,
        custodian: "Queensland Government",
        discovery_url: "https://qldglobe.information.qld.gov.au/",
        coverage: "Queensland",
        access_notes: "Interactive map viewer. Its help documentation lists WMS, WMTS and ESRI REST support and states WFS is not supported in the viewer; use QSpatial/service metadata for other workflows.",
        currency_notes: "Layer-specific; inspect layer metadata and service timestamps.",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    LiveVerified,
    Recent,
    Historical,
    Stale,
    Unknown,
}

/// Classifies source-observation age. Retrieval time is not observation time.
pub fn classify_observation_age(
    observed_utc: Option<u64>,
    now_utc: u64,
    recent_days: u64,
    stale_after_days: u64,
) -> Freshness {
    let Some(observed) = observed_utc else {
        return Freshness::Unknown;
    };
    if observed > now_utc || stale_after_days < recent_days {
        return Freshness::Unknown;
    }
    let age = now_utc - observed;
    let recent_seconds = recent_days.saturating_mul(86_400);
    let stale_seconds = stale_after_days.saturating_mul(86_400);
    if age <= recent_seconds {
        Freshness::Recent
    } else if age <= stale_seconds {
        Freshness::Historical
    } else {
        Freshness::Stale
    }
}

/// Basic longitude/latitude range validation; does not establish datum or accuracy.
pub fn validate_lon_lat(longitude: f64, latitude: f64) -> Result<(), &'static str> {
    if !longitude.is_finite() || !(-180.0..=180.0).contains(&longitude) {
        return Err("longitude must be finite and within -180..=180");
    }
    if !latitude.is_finite() || !(-90.0..=90.0).contains(&latitude) {
        return Err("latitude must be finite and within -90..=90");
    }
    Ok(())
}

/// Serialises the curated discovery catalogue for local read-only interfaces.
pub fn catalogue_json() -> Result<String, serde_json::Error> {
    serde_json::to_string(DATASET_SOURCES)
}

/// Embedded public endpoint configuration. The manifest is read-only at runtime.
const ENDPOINTS_JSON: &str = include_str!("../../../../config/geoint/endpoints.json");

pub fn endpoints_json() -> &'static str {
    ENDPOINTS_JSON
}

const ALLOWED_ENDPOINT_HOSTS: &[&str] = &[
    "data.gov.au",
    "data.gnss.ga.gov.au",
    "metadata.gnss.ga.gov.au",
    "ecat.ga.gov.au",
    "explorer.dea.ga.gov.au",
    "linkeddata.pid.geoscience.gov.au",
    "elevation.fsdf.org.au",
    "geo.abs.gov.au",
    "geology.information.qld.gov.au",
    "ows.dea.ga.gov.au",
    "qldglobe.information.qld.gov.au",
    "qldspatial.information.qld.gov.au",
    "services.ga.gov.au",
    "spatial-gis.information.qld.gov.au",
    "spatial-img.information.qld.gov.au",
    "www.ga.gov.au",
];

fn endpoint_https_host(url: &str) -> Option<&str> {
    if url.chars().any(char::is_whitespace) {
        return None;
    }
    let authority = url
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    if authority.is_empty()
        || authority.len() > 253
        || authority
            .chars()
            .any(|character| matches!(character, '@' | ':' | '%' | '\\'))
        || !authority
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
    {
        return None;
    }
    Some(authority)
}

fn validate_endpoint_registry_json(raw: &str) -> Result<usize, &'static str> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|_| "invalid endpoint registry JSON")?;
    if value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        != Some(1)
    {
        return Err("unsupported endpoint registry schema");
    }
    let policy = value
        .get("policy")
        .and_then(serde_json::Value::as_object)
        .ok_or("endpoint registry has no safety policy")?;
    for (key, expected) in [
        ("public_only", true),
        ("allow_private_network_targets", false),
        ("allow_credentials", false),
        ("allow_person_tracking", false),
        ("automatic_downloads", false),
        ("verify_tls", true),
    ] {
        if policy.get(key).and_then(serde_json::Value::as_bool) != Some(expected) {
            return Err("endpoint registry violates required safety policy");
        }
    }
    let concurrency = value
        .get("max_concurrent_probes")
        .and_then(serde_json::Value::as_u64)
        .ok_or("endpoint concurrency is missing")?;
    if !(1..=8).contains(&concurrency) {
        return Err("endpoint concurrency is outside 1..=8");
    }
    let endpoints = value
        .get("endpoints")
        .and_then(serde_json::Value::as_array)
        .ok_or("endpoint registry has no endpoint array")?;
    if endpoints.is_empty() || endpoints.len() > 128 {
        return Err("endpoint registry size is outside 1..=128");
    }
    for (index, endpoint) in endpoints.iter().enumerate() {
        let id = endpoint
            .get("id")
            .and_then(serde_json::Value::as_str)
            .ok_or("endpoint id is missing")?;
        let url = endpoint
            .get("url")
            .and_then(serde_json::Value::as_str)
            .ok_or("endpoint URL is missing")?;
        let enabled = endpoint
            .get("enabled")
            .and_then(serde_json::Value::as_bool)
            .ok_or("endpoint enabled flag is missing")?;
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            || endpoint.get("auth").and_then(serde_json::Value::as_str) != Some("none")
        {
            return Err("endpoint identifier or authentication policy is invalid");
        }
        let host = endpoint_https_host(url).ok_or("endpoint URL is not a valid HTTPS authority")?;
        if !ALLOWED_ENDPOINT_HOSTS.contains(&host) {
            return Err("endpoint host is not allowlisted");
        }
        let probe = endpoint
            .get("healthcheck_url")
            .and_then(serde_json::Value::as_str);
        if enabled && probe.is_none() {
            return Err("enabled endpoint must have a health-check URL");
        }
        if let Some(probe_url) = probe {
            let probe_host = endpoint_https_host(probe_url)
                .ok_or("health-check URL is not a valid HTTPS authority")?;
            if probe_host != host || !ALLOWED_ENDPOINT_HOSTS.contains(&probe_host) {
                return Err("health-check URL must use the same allowlisted HTTPS host");
            }
            let kind = endpoint
                .get("healthcheck_kind")
                .and_then(serde_json::Value::as_str)
                .ok_or("health-check kind is missing")?;
            if !matches!(
                kind,
                "arcgis-json"
                    | "arcgis-directory-json"
                    | "ogc-xml"
                    | "ckan-json"
                    | "stac-json"
                    | "ogc-api-json"
                    | "geonetwork-json"
                    | "gnss-json"
            ) {
                return Err("health-check kind is not supported");
            }
        }
        if endpoints[..index]
            .iter()
            .any(|prior| prior.get("id").and_then(serde_json::Value::as_str) == Some(id))
        {
            return Err("duplicate endpoint id");
        }
    }
    Ok(endpoints.len())
}

/// Validates endpoint identifiers, HTTPS authorities, public-host policy and health-check declarations.
pub fn validate_endpoint_registry() -> Result<usize, &'static str> {
    validate_endpoint_registry_json(ENDPOINTS_JSON)
}

pub fn find_source(id: &str) -> Option<&'static DatasetSource> {
    DATASET_SOURCES.iter().find(|source| source.id == id)
}

pub fn validate_catalogue() -> Result<(), &'static str> {
    for (index, source) in DATASET_SOURCES.iter().enumerate() {
        if source.id.is_empty()
            || source.name.is_empty()
            || source.custodian.is_empty()
            || source.coverage.is_empty()
            || !source.discovery_url.starts_with("https://")
        {
            return Err("catalogue contains an incomplete or non-HTTPS source");
        }
        if DATASET_SOURCES[..index]
            .iter()
            .any(|previous| previous.id == source.id)
        {
            return Err("catalogue contains a duplicate source id");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_complete_and_ids_are_unique() {
        assert!(validate_catalogue().is_ok());
        assert!(DATASET_SOURCES.len() >= 10);
        assert!(find_source("au-abs-asgs-ed4").is_some());
        assert!(find_source("qld-qscf").is_some());
        assert!(find_source("not-a-source").is_none());
    }

    #[test]
    fn endpoint_registry_is_valid_and_has_expected_coverage() {
        let count = validate_endpoint_registry();
        assert!(count.is_ok());
        assert!(count.unwrap_or_default() >= 60);
        assert!(endpoints_json().contains("abs-asgs-2026-sa1"));
        assert!(endpoints_json().contains("qld-qscf-feature"));
        assert!(endpoints_json().contains("dea-ows-wcs"));
    }

    #[test]
    fn endpoint_registry_rejects_private_network_policy() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut value: serde_json::Value = serde_json::from_str(ENDPOINTS_JSON)?;
        value["policy"]["allow_private_network_targets"] = serde_json::json!(true);
        assert!(validate_endpoint_registry_json(&value.to_string()).is_err());
        Ok(())
    }

    #[test]
    fn endpoint_registry_rejects_unapproved_hosts() -> Result<(), Box<dyn std::error::Error>> {
        let mut value: serde_json::Value = serde_json::from_str(ENDPOINTS_JSON)?;
        value["endpoints"][0]["url"] = serde_json::json!("https://127.0.0.1/service");
        assert!(validate_endpoint_registry_json(&value.to_string()).is_err());
        Ok(())
    }

    #[test]
    fn observation_age_classification_is_explicit() {
        let now = 2_000_000_000;
        assert_eq!(
            classify_observation_age(None, now, 30, 365),
            Freshness::Unknown
        );
        assert_eq!(
            classify_observation_age(Some(now + 1), now, 30, 365),
            Freshness::Unknown
        );
        assert_eq!(
            classify_observation_age(Some(now - 10), now, 30, 365),
            Freshness::Recent
        );
        assert_eq!(
            classify_observation_age(Some(now - 60 * 86_400), now, 30, 365),
            Freshness::Historical
        );
        assert_eq!(
            classify_observation_age(Some(now - 400 * 86_400), now, 30, 365),
            Freshness::Stale
        );
        assert_eq!(
            classify_observation_age(Some(now - 10), now, 365, 30),
            Freshness::Unknown
        );
    }

    #[test]
    fn geographic_coordinates_are_range_checked() {
        assert!(validate_lon_lat(153.0, -27.0).is_ok());
        assert!(validate_lon_lat(f64::NAN, -27.0).is_err());
        assert!(validate_lon_lat(181.0, -27.0).is_err());
        assert!(validate_lon_lat(153.0, 91.0).is_err());
        assert!(validate_lon_lat(153.0, f64::INFINITY).is_err());
    }
}
