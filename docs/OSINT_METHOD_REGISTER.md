# OSINT method register

Revision: 2026-12-29. Baseline: `f914679bf55de1f91fac71c72c1d466e04456d7b`.

Historical conversation inventory: 410 proposed identifiers, consolidated below into ten work packages. This is not a claim of 410 distinct or implemented features. Individual ID reconciliation and source-code audit remain pending. All packages are DISCOVERED; existing implementation coverage is UNKNOWN until inspected.

| Historical IDs | Work package | Requirements | Acceptance evidence |
|---|---|---|---|
| 001–040 | Discovery, query generation, acquisition and formats | Bounded public-source retrieval; deterministic BFS/DFS; CSV, JSON, XML, SQLite, PDF, XLSX, DOCX, KML, GPX and archives | Fixture coverage, byte limits, cycle suppression |
| 041–080 | Metadata, semantic catalogues, evidence and quality | DCAT, PROV, canonical schemas, hashes, lineage, duplicates, freshness and completeness | Mutation tests, schema checks, deterministic output |
| 081–120 | Entity, graph, temporal and spatial analysis | Corporate identifiers, ambiguity, typed graphs, bitemporal records and authorised spatial data | False-match fixtures, graph and coordinate invariants |
| 121–160 | Finance, statistics, anomalies and fusion | Procurement reconciliation, denominators, effect sizes, multiple comparisons, missing records and source dependence | Synthetic ledgers, known statistical reference results |
| 161–190 | Hypotheses, forecasts and information optimisation | Alternative explanations, sensitivity, calibration, held-out validation and marginal information gain | Held-out evaluation, uncertainty reporting |
| 191–250 | Orchestration, presentation, engineering, testing and governance | Checkpoints, bounded concurrency, local UI, native Rust, rootless Termux, fuzzing, acceptance and fault trees | Rollback, native RSS, reproducibility and non-regression |
| 251–290 | Corporate assurance and procurement audits | Declarations vs attestations, certificate validity, questionnaire revisions, reporting populations and audit reconciliation | Expired certificates, duplicate records and denominator fixtures |
| 291–330 | Cross-register BFS and exception-driven discovery | Bulk public company records, LEI mapping, patents, trademarks, rejected records and pipeline comparison | Stable ID joins, exception retention and frontier coverage |
| 331–370 | Adversarial and orthogonal evidence | Claim falsification, funding vs payment, source independence, corporate event dates and statistical exclusions | Negative controls, shared-source suppression and alternative explanations |
| 371–410 | Corporate governance and conditional finance | Voting rights, related-party disclosures, grant obligations, royalties, milestones, direct vs indirect revenue and cohort reconciliation | Lifecycle and currency fixtures; no unsupported liability inference |

## Provenance leads (not freshly verified)

- https://www.w3.org/TR/vocab-dcat-3/ — catalogue interoperability.
- https://www.w3.org/TR/prov-o/ — provenance.
- https://www.gov.il/en/service/company_extract/ — public corporate records.
- https://data.gov.il/dataset/ica_companies — bulk registry lead.
- https://next.obudget.org/ — public expenditure aggregation.
- https://library.mevaker.gov.il/sites/DigitalLibrary/Pages/Reports/7628-9.aspx — procurement audit lead.

## Update and acceptance protocol

For each technique record stable ID, source URL, retrieval date, evidence hash where available, implementation path, dependencies, test command and result, native acceptance and commit. Distinguish DISCOVERED, SPECIFIED, IMPLEMENTED, TESTED, NATIVE_VERIFIED and MERGED. Never infer implementation from a proposal. Deduplicate against existing code before adding requirements. Preserve original evidence, uncertainty and negative results. Public or authorised data only; no restricted access or operational targeting. Native Rust, rootless Android AArch64, local-first, no mandatory spend or runtime LLM; target peak RSS 128 MiB. Merge only after applicable acceptance gates.

## Next implementation candidate

Deterministic bounded traversal of supplied public-document references with cycle suppression, stable ordering and explicit truncation reporting. Inspect existing graph functionality first; test synthetic cycles, duplicate edges, depth and node limits. No network probing required.
