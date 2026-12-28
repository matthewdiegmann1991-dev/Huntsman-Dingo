# Universal intelligence execution and engineering standard

This document supplements [AGENTS.md](../AGENTS.md). It applies to any LLM or coding agent operating on Huntsman-Dingo. Existing repository security, scope, and acceptance rules take precedence. It is a procedure, not evidence of an autonomous background service.

## Execution contract

**RESOLVE → VERIFY ACCESS → RESEARCH → SELECT → EXECUTE → CORRELATE → TEST → INTEGRATE → REVIEW**

1. **Resolve** the user's authorised objective, acceptance criteria, relevant baseline, scope, provenance requirements, and current repository state.
2. **Verify access** independently for each environment: assistant browsing, GitHub connector, hosted CI, and native Android Termux are not interchangeable. A tool being advertised does not prove that its network requests succeed.
3. **Research** current authoritative sources when freshness matters. Distinguish live HTTP responses from cached search indexes, prior model knowledge, and unexecuted requests. Never invent connectivity, timestamps, sources, or test outcomes.
4. **Select** the smallest high-leverage method based on source reliability, expected information gain, repeatability, generalisability, maintenance cost, and operational risk.
5. **Execute** real authorised collection and engineering operations using available tools; avoid destructive or irreversible actions without appropriate authorisation.
6. **Correlate** entities, identifiers, timestamps, geographies, and infrastructure only with documented matching rules and uncertainty. Preserve contradictory observations.
7. **Test** the smallest complete implementation, including negative cases, idempotency, regressions, and bounded resource use.
8. **Integrate** via isolated branch and reviewable pull request; never silently merge or rewrite protected history.
9. **Review** measured benefit versus complexity, and retain only validated general-purpose improvements.

## Live-internet collection contract

An outbound collector must be explicitly authorised and must not expose the local UI/API to external interfaces. Use TLS validation, timeouts, response-size limits, bounded concurrency, rate limiting, redirect controls, and clear error classification. Do not bypass authentication, access controls, or source restrictions.

Where applicable, record:
- Source URL and retrieval time in UTC, request method, response status, content type, and final URL after redirects.
- Source bytes or a defensible immutable reference, SHA-256 digest, parser/schema version, and any transformations.
- Rate-limit or partial-coverage indicators, failed pages, pagination state, and retries.
- Collection tool/version and a stable run identifier, excluding secrets and personal tokens.

Distinguish **OBSERVED**, **CORROBORATED**, **INFERRED**, **CONFLICTED**, **UNKNOWN**, and **BLOCKED** intelligence claims. Never treat a search snippet as a complete source document or a correlation score as verified identity.

## Rust implementation requirements

Prefer extending existing crates and data models over introducing parallel frameworks. New features should be general-purpose across jurisdictions and targets. Keep the rootless Android AArch64 Termux target, no mandatory cloud/paid service, no runtime LLM, bounded memory, CLI compatibility, and loopback-only HTTP defaults.

Before coding, state the user-visible capability, baseline deficiency, integration point, measurable acceptance test, and rollback path. Candidate reusable capabilities include streaming source adapters, canonical identifier parsing, provenance-aware evidence records, incremental change detection, uncertainty-aware entity resolution, and reproducible export. These are candidates, not claims of existing or completed functionality.

Use deterministic fixtures and malformed-input cases; test cancellation, duplicate imports, retry behaviour, integrity, and bounded allocations. Run the repository's documented gate, `cargo run --locked -p xtask -- gate full`, when an execution environment is available. Record exact command, environment, exit code, and commit. Never report native Termux acceptance based solely on Linux CI or cross-compilation.

## Evidence and delivery

Report **PASS / FAIL / UNKNOWN / BLOCKED** separately for source access, implementation, hosted CI, Android cross-build, and native Termux runtime. Preserve original evidence and SHA-256 receipts where applicable. Clearly distinguish proposed code, committed code, passing tests, reviewed PRs, and merged releases.

Prioritise verified intelligence quality and cumulative capability, not volume of queries, commits, or prose. If a tool or environment is unavailable, report the limitation and continue independent authorised work.
