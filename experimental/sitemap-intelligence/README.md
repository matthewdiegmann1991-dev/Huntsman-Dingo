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
