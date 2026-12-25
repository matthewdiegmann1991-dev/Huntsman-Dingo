# Australian GEOINT foundation catalogue

**Catalogue checked:** 2026-12-26  
**Scope:** authoritative Australian and Queensland geospatial discovery sources.  
**Status:** source discovery registry; not a data mirror and not proof that an individual layer is current.

## Design

Huntsman-Dingo's GEOINT layer begins with a curated, dependency-free Rust registry in src/core/geoint.rs. It deliberately separates discovery sources from actual downloaded datasets. Every ingested dataset must retain its own metadata record, original URL, custodian, licence, retrieval time, observation/effective date, original CRS, transformed CRS, positional accuracy, data digest and transformation history.

## Primary sources

| Source | Custodian | Primary use | Discovery |
|---|---|---|---|
| Digital Atlas of Australia | Geoscience Australia | National place-based data discovery and analysis | https://www.ga.gov.au/scientific-topics/national-location-information/digital-atlas-of-australia |
| G-NAF | Geoscape Australia / Australian Government | Physical-address reference geocoding | https://www.industry.gov.au/publications/geocoded-national-address-file-g-naf-and-administrative-boundaries-ab-data |
| Composite Gazetteer of Australia | Geoscience Australia and jurisdictional naming authorities | National official place-name reference | https://services.ga.gov.au/gis/rest/services/Composite_Gazetteer_of_Australia/MapServer |
| Queensland Place Names Gazetteer | Queensland Government | Official Queensland place names and gazettal metadata | https://www.qld.gov.au/environment/land/title/place-names/search |
| ELVIS | Geoscience Australia / ICSM contributors | LiDAR, DEM, DSM, point clouds and elevation metadata | https://www.ga.gov.au/scientific-topics/national-location-information/elvis-elevation-information-system |
| Historical Aerial Photography Explorer | Geoscience Australia | Historical aerial image discovery | https://www.ga.gov.au/scientific-topics/national-location-information/historical-aerial-photography |
| Digital Earth Australia | Geoscience Australia | Analysis-ready Earth observation products | https://knowledge.dea.ga.gov.au/ |
| ASGS Edition 4 | Australian Bureau of Statistics | Current statistical geography | https://www.abs.gov.au/statistics/standards/australian-statistical-geography-standard-asgs/latest-release |
| ASGS geospatial services | Australian Bureau of Statistics | Service-based access to published boundaries | https://www.abs.gov.au/statistics/standards/australian-statistical-geography-standard-asgs/edition-4-july-2026-june-2031/access-and-downloads/geospatial-web-services |
| QSpatial | Queensland Government | Queensland spatial dataset and service catalogue | https://qldspatial.information.qld.gov.au/catalogue/custom/index.page |
| Queensland Spatial Cadastral Fabric | Queensland Government | Cadastral fabric and parcel geometry | https://www.nrmmrrd.qld.gov.au/data-mapping/initiatives/cadastral-address-modernisation-project |
| Queensland cadastral access | Queensland Government | Cadastral downloads and map services | https://www.business.qld.gov.au/running-business/support-services/mapping-data-imagery/data/digital-cadastral/access |
| Queensland Globe | Queensland Government | Interactive Queensland spatial layer discovery | https://qldglobe.information.qld.gov.au/ |

## Important temporal and technical qualifications

- ASGS Edition 4 covers July 2026-June 2031 and is being progressively released. ABS published its 2026 Commonwealth Electoral Divisions on 16 December 2026. Some statistical products will continue to use Edition 3 during transition; preserve the edition used by every source record.
- ASGS Edition 4 boundary files use GDA2020. ABS geospatial services convert them to WGS84 for basemap alignment. Preserve source CRS and service CRS separately.
- The ABS Web Linked Data API was decommissioned; do not build new Edition 4 ingestion around it.
- Queensland QSCF is available through Queensland Globe, QSpatial and Spatial Portal. Parcel geometry is not evidence of ownership, occupation, tenancy or personal identity.
- G-NAF is a physical-address reference dataset and is described by the Australian Government as updated quarterly. An address record is not evidence of current occupancy, ownership or identity.
- The Composite Gazetteer aggregates jurisdictionally maintained place names. Geoscience Australia warns that point accuracy varies and is not suitable for precise positioning or safety-of-life navigation.
- QSpatial metadata controls the licence and permitted use of each item. Do not assume every layer is open or redistributable.
- Queensland Globe documentation lists WMS, WMTS and ESRI REST support and says WFS is not supported in the viewer. This is a viewer limitation, not a claim that Queensland has no WFS services elsewhere.
- ELVIS availability, resolution and acquisition date vary by area and dataset. Capture metadata at the item level.
- Satellite imagery and aerial photographs describe observations at acquisition time; they do not establish who was present or who owns a site.

## Coordinate handling

- Preserve original coordinates and the source CRS.
- Use GDA2020 for Australian authoritative source data when that is the supplied datum.
- Use the appropriate MGA2020 zone for local metric calculations.
- Record transformations and software versions; never silently relabel GDA94 as GDA2020.
- Geographic longitude/latitude range validation is not positional-accuracy validation.
- Do not treat a geocoder result as survey-grade positioning.

## Required dataset-ingestion metadata

dataset_id, source_id, custodian, source_url, retrieved_utc, published_utc, observed_from_utc, observed_to_utc, effective_from_utc, effective_to_utc, original_crs, processing_crs, resolution_or_scale, positional_accuracy, licence, format, sha256, lineage, limitations, retrieval_status.

Keep source observations immutable. Store normalised values and transformations as derived records with links to their originals. Duplicate mirrors are not independent corroboration.

## Acceptance boundaries

The Rust module tests catalogue completeness, unique identifiers, HTTPS discovery URLs, coordinate range checks and explicit age classification. These tests do not download or validate external datasets. A source is not LIVE-VERIFIED until its actual endpoint and item metadata have been checked during that run.

## Evidence references

- ABS Edition 4 latest release: https://www.abs.gov.au/statistics/standards/australian-statistical-geography-standard-asgs/latest-release
- ABS digital boundary files: https://www.abs.gov.au/statistics/standards/australian-statistical-geography-standard-asgs/edition-4-july-2026-june-2031/access-and-downloads/digital-boundary-files
- ABS geospatial web services: https://www.abs.gov.au/statistics/standards/australian-statistical-geography-standard-asgs/edition-4-july-2026-june-2031/access-and-downloads/geospatial-web-services
- Geoscience Australia Digital Atlas: https://www.ga.gov.au/scientific-topics/national-location-information/digital-atlas-of-australia
- Geoscience Australia ELVIS: https://www.ga.gov.au/scientific-topics/national-location-information/elvis-elevation-information-system
- QSpatial: https://qldspatial.information.qld.gov.au/catalogue/custom/index.page
- Queensland Spatial Cadastral Fabric: https://www.nrmmrrd.qld.gov.au/data-mapping/initiatives/cadastral-address-modernisation-project
- Queensland Globe help: https://qldglobe.information.qld.gov.au/help-info/import-data.html

## Configured service endpoints

The machine-readable endpoint registry is `config/geoint/endpoints.json`. It contains 80 entries (73 public service endpoints enabled for metadata health checks and 6 catalogue-only or access-restricted entries):
- 17 ASGS Edition 4 (2026) ArcGIS MapServer endpoints listed by ABS.
- 16 ASGS Edition 3 (2021) historical ArcGIS MapServer endpoints.
- Queensland QSCF LPPF FeatureServer and MapServer, QSCF Foundation FeatureServer and MapServer, current QSCF time-aware MapServer, legacy DCDB time-aware FeatureServer, current mining permits MapServer/WMS, mineral tenement MapServer/FeatureServer, state and detailed geology MapServer/FeatureServer, and Geological Survey WMS/WFS.
- National Composite Gazetteer ArcGIS REST, WMS and WFS services.
- Digital Earth Australia WMS, WMTS and WCS services.
- Geoscience Australia basemap, topographic index, surface geology, critical minerals, SRTM DEM, 5 m LiDAR-derived DEM, geophysical grid services, eCat metadata API/CSW, and OGC API feature collections.
- Digital Earth Australia STAC search API, the Australian Government data.gov.au CKAN dataset-search API, and Geoscience Australia GNSS RINEX query API.
- National, Queensland and ABS ArcGIS REST service-directory endpoints for service discovery.
- Catalogue-only records for G-NAF, ELVIS, historical aerial imagery, QSpatial and Queensland Globe; these are deliberately not represented as live APIs.
- Queensland SISP imagery is disabled pending access/terms confirmation.
- Queensland's current QSCF time-aware MapServer reports a time extent beginning 1997-07-01 and `hasLiveData: false`; the future end bound in metadata is not proof of future observations.
- The legacy DCDB time-aware FeatureServer contains parcel history from August 1997 to the current state. Its dates describe editing activity, not legal registration dates. Treat it as a distinct legacy source, not a substitute for QSCF.
- QSCF is authoritative for graphical parcel representation, not legal boundary evidence; cadastral survey plans and title records remain the relevant legal references.

The API route `GET /api/geoint/endpoints` and CLI command `geoint-endpoints` expose the same embedded registry. Endpoint probes are opt-in and are run with `scripts/verify-geoint-endpoints.sh`; they use HTTPS GET requests, TLS verification, bounded timeouts and no credentials. A successful HTTP response is not sufficient by itself: ArcGIS JSON and OGC XML response content is also checked.

### Endpoint verification

Run from the repository root:

```bash
bash scripts/verify-geoint-endpoints.sh
```

Requirements: `curl`, `jq`, Bash. The script does not download datasets or query personal records. It checks public service metadata/capabilities only. Run it on the intended Termux device to establish mobile-network reachability; a hosted CI runner cannot prove the phone's DNS, carrier or TLS path.


### Key verified service URLs

- Queensland QSCF LPPF FeatureServer: https://spatial-gis.information.qld.gov.au/arcgis/rest/services/PlanningCadastre/QSCF_LandParcelPropertyFramework/FeatureServer
- Queensland QSCF LPPF MapServer: https://spatial-gis.information.qld.gov.au/arcgis/rest/services/PlanningCadastre/QSCF_LandParcelPropertyFramework/MapServer
- Queensland QSCF LPPF Time-Aware MapServer: https://spatial-gis.information.qld.gov.au/arcgis/rest/services/PlanningCadastre/QSCF_LandParcelPropertyFramework_TimeAware/MapServer
- Queensland legacy DCDB Time-Aware FeatureServer: https://spatial-gis.information.qld.gov.au/arcgis/rest/services/PlanningCadastre/LandParcelPropertyFramework_TimeAware/FeatureServer
- Queensland QSCF Foundation FeatureServer: https://spatial-gis.information.qld.gov.au/arcgis/rest/services/Basemaps/QSCF_FoundationData/FeatureServer
- Queensland QSCF Foundation MapServer: https://spatial-gis.information.qld.gov.au/arcgis/rest/services/Basemaps/QSCF_FoundationData/MapServer
- Geoscience Australia 5 m LiDAR-derived DEM service: https://services.ga.gov.au/gis/rest/services/DEM_LiDAR_5m_2025/MapServer

The 5 m DEM is derived from 236 LiDAR surveys acquired between 2001 and 2015, covering more than 245,000 km². The service suffix 2025 is not a claim that all source observations were acquired in 2025.

### Additional machine-readable discovery APIs

- DEA STAC: https://explorer.dea.ga.gov.au/stac
- data.gov.au CKAN Action API: https://data.gov.au/data/api/3/action/package_search
- Geoscience Australia Linked Data Register: https://linkeddata.pid.geoscience.gov.au/collections
- Geoscience Australia eCat records API: https://ecat.ga.gov.au/geonetwork/srv/api/records
- Geoscience Australia eCat CSW: https://ecat.ga.gov.au/geonetwork/srv/eng/csw
- GA ArcGIS REST directory: https://services.ga.gov.au/gis/rest/services?f=pjson
- Queensland ArcGIS REST directory: https://spatial-gis.information.qld.gov.au/arcgis/rest/services?f=pjson
- ABS ASGS Edition 4 directory: https://geo.abs.gov.au/arcgis/rest/services/ASGS2026?f=pjson


- Queensland detailed and state geology services and mineral-tenement FeatureServer/MapServer were added after checking the live public ArcGIS service metadata.

### GNSS positioning and reference-station data

- GNSS RINEX query API: https://data.gnss.ga.gov.au/api/rinexFiles
- GNSS CORS site-log metadata API (configured, probe disabled pending response-contract validation): https://metadata.gnss.ga.gov.au/api/siteLogs/
- Public RINEX observation/navigation files are available via HTTPS, S3 and SFTP; hourly and high-rate availability varies by station. Real-time NTRIP correction streams require a free account and are not enabled in this public endpoint probe set.
- GNSS RINEX is observation data; station metadata, equipment changes, reference frame, antenna calibrations, sampling interval, epoch timestamps and quality flags must be preserved. Do not treat a station coordinate as a phone/user location.
