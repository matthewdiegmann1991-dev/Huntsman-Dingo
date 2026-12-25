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
