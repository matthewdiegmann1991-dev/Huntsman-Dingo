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
