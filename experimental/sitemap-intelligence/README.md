# Sitemap intelligence — isolated integration candidate

## Purpose and justification
This crate converts offline sitemap XML into source-hashed observations and provenance-linked URL pivots. It preserves duplicate advertisements and conflicting lastmod metadata rather than treating duplicates as independent proof or silently dropping them.

## Evidence-to-capability mapping
| Evidence / problem | Derived capability | Observable acceptance |
|---|---|---|
| XML sitemap urlset and sitemapindex | Namespace-aware bounded parser | Reject foreign roots and malformed XML |
| Duplicate URL advertisements | Observation receipts, duplicate counter | Preserve distinct lastmod observations |
| URL path and query metadata | Typed host/origin/path/extension/query-key pivots | Do not expose query values in pivots |
| Untrusted source bytes | SHA-256 document and record identities | Deterministic receipts for identical input |
| Sitemap publication changes | Advertised-URL set difference | Never equate sitemap absence with deletion |
| Potentially hostile XML | DTD/entity rejection and size/entry limits | Fail closed on exceeded limits |

## Security and limitations
No network fetches, crawling, financial attribution or claims of website ownership. The parser uses roxmltree and loads a complete bounded XML document; it is **not streaming**. XML entity declaration checks are defence in depth; XML parser behaviour remains an independent dependency concern. Host and origin pivots are *not* collection authorisation. Do not fetch discovered targets without a separate scope policy.

## Verification status
- GitHub main publication and readback: PASS.
- Rust compilation, unit tests, clippy, workspace integration, native Android AArch64 acceptance: UNKNOWN.
- Historical V1–V7 full archive migration: NOT COMPLETED.
- Original sitemap bytes: NOT IDENTIFIED in earlier top-level archive inspection.

## Next gates
1. Run `cargo fmt --check`, `cargo test --manifest-path experimental/sitemap-intelligence/Cargo.toml`, and `cargo clippy --manifest-path experimental/sitemap-intelligence/Cargo.toml --all-targets -- -D warnings`.
2. Implement streaming XML and compare bounded peak RSS on Android.
3. Map receipts to the existing Huntsman-Dingo evidence vault without duplicating storage.
4. Register the crate in the workspace only after compiling and reviewing dependency compatibility.
5. Execute native Termux acceptance; record exact commit, device, hashes, exit codes and resource measurements.

## Evidence correlation module (2026-12-28)

**Significance:** The live DNS/TLS observations in `evidence/online-dns-tls-2026-12-28.md` reveal that sitemap URLs, host resolution, mail routes, certificates and OpenPGP identifiers need a common provenance-preserving correlation model. Shared infrastructure is not proof of common ownership or financial settlement.

**Application:** `src/correlation.rs` provides `Graph`, `Subject`, `Relation`, `EvidenceRef` and `Edge`. It preserves independently timestamped observations, deduplicates identical evidence, rejects invalid edge types and caps the number of retained edges. It does not perform network collection.

**Design trade-off:** The module uses ordered in-memory collections for deterministic output and simplicity; its `max_edges` cap is a count bound, not a strict RSS limit. Source hashes and timestamps are supplied by upstream acquisition and are validated only syntactically here. No source ownership or signature verification is inferred.

**Acceptance:** Five unit tests cover idempotency, independent observations, relation typing, capacity limits and fingerprint relation rejection. Tests have been authored but not executed. Workspace integration, memory profiling, CI and Android Termux verification remain pending.

## 2026-12-28 provenance and infrastructure improvements

**Originating evidence:** The live DNS/TLS register at `evidence/online-dns-tls-2026-12-28.md` contains separate A, MX and certificate observations, while the sitemap parser yields document-hashed URL advertisements.

**Failure mode addressed:** An inventory whose per-observation source hashes disagree with its parent inventory hash must not be ingested as if provenance were coherent. `ingest_sitemap` now returns `InconsistentSourceHash` before mutating the graph.

**Reusable application:** `infrastructure::ingest` atomically adds typed address, mail-exchanger and certificate-fingerprint observations using upstream-supplied `EvidenceRef`. Invalid subjects and graph-capacity overflow fail without partial updates.

**Operational limits:** Neither adapter performs live collection or authenticates upstream hashes; the caller must capture and verify original evidence bytes. Graph cloning provides transactional behaviour but can temporarily duplicate memory and is not yet suitable for the project's 128 MiB RSS target at high edge counts. Domain syntax validation is deliberately minimal. The source URL parser still uses a bounded XML DOM, not a streaming XML parser.

**Acceptance:** Four additional tests cover inconsistent source hashes, typed infrastructure observations, malformed IP rollback and capacity rollback. Tests are authored, not executed. No application workspace membership or runtime interface was modified.

## 2026-12-28 batch-ingestion memory improvement

**Source evidence:** Both `ingest.rs` and `infrastructure.rs` previously cloned the complete graph to achieve atomicity. This scales temporary memory with all historical evidence, rather than with the incoming batch.

**Significance:** On memory-constrained Android AArch64 devices, full-graph cloning creates avoidable transient allocations. Atomicity remains necessary so malformed evidence never partially modifies the graph.

**Implementation:** `Graph::insert_batch_atomic` validates all incoming edges and stages only distinct, not-yet-present edges in a `BTreeSet`; capacity is checked before committing. Both ingestion adapters now use this API. Existing single-edge insertion remains available. Two additional regression tests cover atomic rollback and deduplication/capacity.

**Verification boundaries:** Source publication and readback can be verified through GitHub. Cargo compilation, tests, RSS profiling and native Android acceptance have not been executed. The staging set can still be as large as the incoming batch, so this is an asymptotic improvement over full-graph cloning, not a demonstrated 128 MiB acceptance result.

## Forensic receipt preservation fix — 2026-12-28

**Source evidence:** `parse` assigns distinct `receipt_sha256` values to repeated URL advertisements, including those with contradictory `lastmod`. Previously `ingest_sitemap` created graph evidence keyed only by document hash, acquisition time and source kind, silently collapsing these separate observations.

**Significance and application:** A graph must retain conflicting evidence without confusing repeated acquisition of identical evidence with distinct occurrences in a single source document.

**Implementation:** `EvidenceRef.observation_sha256: Option<String>` preserves per-observation identity. Sitemap ingestion sets it to the parser's receipt. Infrastructure ingestion uses `None` until its collectors supply individual record receipts. Receipt values are checked for 64 hexadecimal characters. The ordered graph's exact-edge idempotency remains intact.

**Acceptance:** New regression tests cover two distinct receipts for the same advertised URL, repeat-ingestion idempotency and malformed receipt rejection. The tests are committed but **not executed**. The receipt is only as trustworthy as the upstream parser and original evidence bytes. The graph still does not authenticate external sources or establish ownership.

## Independent CI gate

The repository includes `.github/workflows/sitemap-intelligence.yml` for the isolated crate. It runs `cargo fmt --all -- --check`, `cargo check --all-targets`, `cargo clippy --all-targets -- -D warnings` and `cargo test --all-targets` on GitHub-hosted Linux for relevant pushes and pull requests. The workflow is not a substitute for Android AArch64 native acceptance. At creation time no completed run was verified; source publication is not a test PASS. The experimental crate has no committed lockfile, so the workflow resolves dependencies at run time.

## Sitemap index traversal planning

**Evidence and significance:** The sitemap parser supports both `urlset` and `sitemapindex`, but an index can advertise further sitemap documents, including cycles, duplicates and out-of-scope hosts. A single-document parser cannot report hierarchy coverage.

**Application:** `traversal::Planner` queues advertised child-sitemap URLs in deterministic order, deduplicates URLs, tracks completed documents and enforces cumulative document and queued-URL caps. It does not fetch URLs or silently claim exhaustive discovery. Three unit tests cover cycles, deterministic ordering, atomic capacity rejection and repeated completion.

**Security boundary:** Callers must separately enforce host allowlists, robots policy, network timeouts, response size limits, redirect policy and the legitimacy of each collection. Advertisements are untrusted and do not imply ownership. The planner does not authenticate document bytes or prove coverage of unadvertised resources. Its `next` and `complete` API assumes sequential, correctly paired calls; concurrent collectors need a separate lease/retry model.

**Acceptance:** Source committed and readback pending. CI execution, Android native tests and real-site hierarchy coverage are not established.

## Isolated build acceptance

The nested crate owns a standalone Cargo workspace and committed lockfile.
It is not a member of the application workspace; the application's manifest,
lockfile and Rust sources are unchanged. This fixes the Cargo workspace error
that previously prevented the isolated workflow from reaching compilation.
The workflow uses locked dependency resolution.

Hosted verification from base `11562e617b3e83d6f49b96b388a11517421f3d73`
with Rust/Cargo 1.101.0: formatting, all-target compilation, strict Clippy,
26 synthetic unit tests (zero failures), doc-test invocation (zero examples),
and release build passed. `cargo check --locked --target aarch64-linux-android
--all-targets` also passed; this is a target compile check, not Android device
execution or a peak-memory measurement. No network collection was performed.
