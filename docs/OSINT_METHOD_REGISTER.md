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

## Research increment 2026-12-29 — corporate relationship semantics

Search queries (web search, 2026-12-29; exact retrieval time and original document hashes unavailable):
- site:oecd.org Israel innovation policy evaluation grants patents additionality research development
- site:gleif.org level 2 relationship reporting exceptions accounting consolidation beneficial ownership
- site:wipo.int patent assignment ownership inventorship licensing patent register limitations

Evidence and refinement of existing packages (not additional counted capabilities):
- IDs 081–120, 291–330: https://www.gleif.org/en/lei-data/access-and-use-lei-data/level-2-data-reporting-exceptions-2-1-format — retain explicit non-consolidating, non-public and no-LEI exceptions. Accounting consolidation is not beneficial ownership. Test missing vs explicit exception semantics.
- IDs 081–120, 331–370: https://www.gleif.org/media/pages/lei-data/access-and-use-lei-data/level-2-data-reporting-exceptions-2-1-format/027c900a85-1796633445/2026-09-30_state-transition-validation-rules_2.8.6-final.pdf — version 2.8.6 parentage validation; detect inconsistent ultimate parents, incompatible exceptions and invalid identifier states. Test synthetic cycles and contradictory chains.
- IDs 121–160: https://www.gleif.org/en/newsroom/blog/transforming-data-into-opportunities-metric-of-the-month-level-2-understanding — October 2025 complete parent information 2,892,126 (93.13%); qualifying parent relationship records 135,451. Distinct metrics; do not equate reporting completeness with ownership coverage.
- IDs 291–330: https://www.gleif.org/en/lei-data/gleif-golden-copy/download-the-golden-copy/ — snapshot/delta ingestion lead; bulk files not acquired.
- IDs 371–410: https://www.wipo.int/en/web/business/assignment-licensing — assignment transfers title, licensing grants usage rights; distinguish inventorship, ownership and contractual rights. Test typed edges without inferred ownership.
- IDs 371–410: https://www.oecd.org/en/publications/restoring-public-finances_fbcf9161-en/full-report/research-and-development_5936512a.html — corroborates general commercialisation-linked repayment mechanism, not individual liabilities.

Status: source excerpts retrieved; original bytes, record-level validation, code audit and implementation pending. No new unique capability count claimed. Next query: compare public corporate reporting exception distributions by jurisdiction and legal form using matched snapshot dates and explicit denominators; validate against synthetic fixtures before any bulk ingestion.

## Implementation increment — bounded documentary BFS

Status: IMPLEMENTED (candidate, not accepted). Historical packages 001–040 and 081–120. `crates/huntsman-dingo/src/evidence_traversal.rs` introduced in `077ba9fbd686a80dd1f8911fe863c7805cf3a56a`; library export in `9f2d73312b66581c9d3d71887193ec697f3205ce`. Standard library only; deterministic sorted adjacency, visited-node suppression, depth and node caps, conservative truncation indicator. Caller owns input graph; input graph memory and edge-processing time are not bounded by this API. Unit test covers cycles, shared references, ordering and limits. Test command: `cargo test -p huntsman-dingo evidence_traversal`. Execution UNKNOWN; native acceptance UNKNOWN; merge pending. Full existing graph overlap audit and DFS remain pending.

## Implementation increment — edge inspection budget

Candidate commit `711356b96d702885c3e7b6842aec2ea8d847f6fd`, source blob `8f27a4a46c0c40aa8d923acdda7f356a7b4d9613`. `breadth_first_budgeted` adds explicit edge inspection cap and measured count, including duplicate/cycle edges. Existing BFS delegates with usize::MAX for compatibility. Tests cover zero, partial and exact budgets. Input graph memory remains caller-owned; node and edge caps are not wall-clock or RSS guarantees. Exact source read-back PASS; compilation, tests, native acceptance UNKNOWN. No additional historical IDs claimed. DFS and typed provenance remain pending.

## Implementation increment — iterative budgeted DFS

Candidate commit `59af0e5a1fe1bffbd1f1a81912cb2c67d05e785b`, source blob `6aa23da870a2034f6d0426190ffef13d4a7b22a3`. `depth_first_budgeted` uses an explicit stack of borrowed sorted adjacency iterators, first-visit deduplication, node/depth/edge caps and edge counts. Tests specify DFS order, cycle handling, exact and partial edge budgets, zero nodes. First-visit depth semantics can omit descendants reachable through a later shorter path; use BFS for shortest-depth coverage. Caller owns graph storage. Exact source read-back PASS; compiler/test/native acceptance UNKNOWN. Common strategy interface and provenance-aware graph semantics pending. No new historical IDs claimed.

## 2026-12-29 — Sabra and Obela public accounting fixtures

These are acceptance cases within existing groups. No new historical IDs or runtime support claimed. Direct inspection of the candidate traversal module confirmed budgeted BFS and DFS. Repository search returned zero hits even for the evidence control, so broader implementation coverage remains unknown.

- **081–120 and 121–160.** Model one project with multiple instruments. Index by jurisdiction, programme, project ID, effective date and report vintage. For Virginia 2013-70181, COF reports USD 350,000 and 250 jobs, VIP reports USD 500,000 and 140 jobs. Both target 140 jobs and USD 86m. Preserve both observations and flag their difference. Reject a 390-job sum, a last-write overwrite and a duplicate VIP payout on reimport. A FY2016 milestone row lacks a stable ID in the extracted table. Keep that match provisional.
- **121–160 and 331–370.** Store exclusions with each denominator. Block an all-approvals success rate from VIP alone. Some failed, unpaid approvals are omitted. Store verification rules by programme and date. Repeated VEDP reports share a source family.
- **331–370 and 371–410.** Compare amounts by party, component, currency, scale, tax basis and event date using checked integer units. Seller USD 240.8m including loan assignment plus USD 3m equals USD 243.8m. Buyer Sabra-only USD 241m is rounding-compatible. Keep buyer USD 122m remeasurement separate from seller NIS 406m less NIS 50m. Reject adding the loan again.
- **081–120.** A reported 2014 end to a chickpea partnership coexists with processing research described in a 2015 publication. Preserve the conflict by topic and observation date. A later grant cannot prove a renewed commercial relationship. FDA 615938 links a warning and close-out, with neither establishing current status.

Local acceptance pending. Stream records into bounded batches with disk-backed keys, retain original row locators, test shuffled imports and rollback, then measure RSS on rootless AArch64 Termux. No mandatory network or paid service.

Evidence anchors

- https://www.vedp.org/sites/default/files/2019-02/COF%20Post%20Performance%20Period%20Report%2012-31-18%20for%20Website%201-31-19.pdf
- https://www.vedp.org/sites/default/files/2025-10/VIP%20Performance%20Report%2006-30-2025%20for%20Website.pdf
- https://rga.lis.virginia.gov/Published/2016/RD475/PDF
- https://ir.strauss-group.com/wp-content/uploads/2024/08/Reporting-Package-FY-2024-ENG.pdf
- https://www.sec.gov/Archives/edgar/data/77476/000007747625000007/pep-20241228.htm
- https://rga.lis.virginia.gov/Published/2017/RD347/PDF
- https://www.vsu.edu/files/docs/agriculture/agricultural-research-station/vsu-ag-research-impact-statements-2015.pdf
- https://www.fda.gov/inspections-compliance-enforcement-and-criminal-investigations/warning-letters/sabra-dipping-company-llc-615938-09192022

## 2026-12-29 — public API reconciliation cases

Acceptance fixtures for existing groups only. Freeze inputs by retrieval date. Live data can change. Runtime support and device acceptance remain unverified.

- **001–040, 121–160.** Page by stable snapshot and check total, duplicate IDs and missing pages before aggregation. For [openFDA](https://api.fda.gov/food/enforcement.json?search=recalling_firm:%22Sabra%20Dipping%22&limit=100) on this run, 26 distinct recall numbers grouped into events 70934 (5), 75765 (20) and 87614 (1). Cross-check row counts against event buckets. Keep warning letters in a separate namespace. Never map a failed lookup to an empty population.
- **081–120.** [GLEIF](https://api.gleif.org/api/v1/lei-records/FJSUNZKFNQ5YPJ5OT455/direct-children) snapshot 2026-12-28 16:00 UTC returned 39 direct children. [Exhibit 21](https://www.sec.gov/Archives/edgar/data/77476/000007747626000007/pepsico202510-kexhibit21.htm) has 585 rows as of 2025-12-27. Unicode NFKD, case folding and alphanumeric retention give 31 candidate names. Registry transliterations add two Israeli SodaStream candidates. Preserve original scripts, jurisdiction, date and entity form. Never collapse Ltd and B.V. or infer absence from a different population.
- **331–370, 371–410.** [Publisher disclosure](https://www.mdpi.com/2072-6643/12/12/3678) identifies Sabra support. [Crossref](https://api.crossref.org/works/10.3390/nu12123678) omitted funder and [OpenAlex](https://api.openalex.org/works/W3110437527) returned an empty funders array. Keep missing, empty, explicit negative and disclosed support distinct. Bind PMID 33260594, PMC7760696 and the DOI to one work. Record citation counts by index and observation time. Never sum cross-index counts.

Test offline using bounded Rust readers, checked counters, disk-backed keys and interrupted page replay. Reject snapshot changes within a run. No mandatory third-party accounts or paid dependencies.

## Offline recall audit command — implementation candidate

Run `cargo run --locked -p huntsman-dingo --bin recall_audit < pages.json` from the workspace root. Supply complete openFDA enforcement JSON response objects for one query in skip order, separated by whitespace. Use local files only. The program does not contact a service or change source records. Its stdout is one JSON summary with pages, last_updated, recall_numbers, events and input_sha256. The digest covers the entire byte stream including separators. Record query, ordering and retrieval time separately.

- Accept at most 4 MiB and 10,000 records. Reject gaps, overlapping offsets, duplicate recall numbers, changed dates or totals, invalid IDs, malformed input and incomplete results. A single valid zero-total page is distinct from an API error.
- Count unique event_id strings separately from recall_number strings. Identifiers remain case-sensitive. Use the same query and sort order for every page. Metadata checks cannot detect mixed queries or changes with the same date and total. The digest is a local integrity receipt only.
- Focused test command is `cargo test --locked -p huntsman-dingo --bin recall_audit`. Regression fixtures are synthetic. The independent offline reference grouped 26 records into three events with frequencies 20, 5 and 1. Tests include page drift, repeated rows, truncated data, invalid fields and the exact byte boundary.
- Candidate path is `crates/huntsman-dingo/src/bin/recall_audit.rs`. No new dependency, database migration or change to the default binary. Remove the standalone binary to roll back. Native Termux execution and RSS measurement remain pending. See PR #150 for revision-specific CI evidence. No additional historical IDs claimed.

## Offline corporate identifier checks

Candidate command in `crates/huntsman-dingo/src/bin/corporate_registry.rs`. From the workspace root run `cargo run --locked -p huntsman-dingo --bin corporate_registry -- cik CIK77476`. Expect canonical CIK `0000077476`. Use `cargo test --locked -p huntsman-dingo --bin corporate_registry` for isolated regression tests.

- Provide one scheme and one identifier. Quote grouped numbers. Inputs are capped at 128 bytes per argument. Output contains the canonical value, scheme and validation method. Invalid input exits unsuccessfully without echoing it.
- LEI, ISIN, CUSIP and ABN use checksums. ICA accepts the restricted 51–58 prefix range and checks the nine digits. BIC, CIK and UK company numbers receive structural checks only. UK support covers numeric, two-letter and R plus seven-digit forms. Prefix allocation and national registration remain unverified.
- A valid identifier cannot establish current status, ownership, a payment or a corporate relationship. Preserve raw evidence alongside normalised keys. This command performs no network requests, reads no credential files and has no persistent side effects.
- This is a standalone Cargo binary. No root-level source copy, shell installer or default CLI change is required. Roll back by reverting this addition. Hosted checks and physical Termux acceptance are recorded separately on PR #150.

## Corporate relationship evidence audit

Run `cargo run --locked -p huntsman-dingo --bin corporate_intel < claims.tsv` from the workspace root. The standalone Rust source also supports direct rustc testing. No remote calls or credentials are used.

Supply UTF-8 tab-separated observations without a header. Each row has six fields in order.

1. Subject ID and then counterparty ID, both local, case-sensitive ASCII keys of 1–128 bytes using letters, digits, colon, underscore, full stop or hyphen. Resolve aliases before import.
2. Relation. Use `equity` from holder to investee, `parent` from child to reporting parent, `subsidiary` from filing issuer to listed subsidiary, or `bottler` from bottler to brand company.
3. Effective date in YYYY-MM-DD.
4. Stake in whole basis points (0–10000) for equity only. Use a dash for unknown or inapplicable. Never infer a percentage from a parent or subsidiary listing.
5. Source document SHA-256 in hexadecimal. Keep original documents and locators locally. Only digest syntax is checked.

The JSON summary groups by ordered IDs, relation and date. Within a group, each distinct stake and digest pair is one observation. Repetition is counted separately. Two or more distinct known stakes flag the group for review. Unknown and zero differ. Multiple documents do not establish independent corroboration. No relationship is certified. Process a single consistent share class and accounting basis per input.

Limits are 4 MiB and 10,000 rows. Empty or malformed inputs fail without printing source data. Run `cargo test --locked -p huntsman-dingo --bin corporate_intel` for synthetic regressions. No database changes. Native Termux testing and RSS measurement remain pending.
