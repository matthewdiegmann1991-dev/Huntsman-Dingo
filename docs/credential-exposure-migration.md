# Credential exposure notice normalization (defensive migration)

This draft implements an offline, **notice-metadata-only** boundary. It is not a credential-testing engine. No account lookups, breach dumps, authentication attempts, network adapters, credential collection, or password/token processing are included.

## Rust contract

`huntsman_dingo::credential_exposure` distinguishes caller-reported status from evidence assurance. Only fixed scope/source/kind/status enums, a canonical UTC timestamp and a SHA-256 digest of an approved notice are accepted. There are no free-text descriptions, source URLs, subject/account identifiers or secret fields. The bounded `normalize_json` entry point accepts at most 1,024 bytes, rejects unknown fields, and returns only redacted error classes. The normalizer rejects affirmative authentication claims and does not treat negative observations as proof. All normalized receipts retain `reported_unverified` assurance.

The supplied digest is format-checked and canonicalised only. It must refer to approved notice/report bytes, never a password, token, leaked record, account identifier or credential dump. Source authority, consent, timestamp authenticity and digest-to-document verification are not established by this API. The correlation key contains only the typed source and notice digest, not an account or identity.

This is an intentionally narrowed schema in an unmerged draft: the earlier free-text record shape is not accepted. It is not a migration of existing production data.

## Verification

Run formatting, locked workspace check, strict Clippy, workspace tests and release build; verify exact CI evidence. Test-only fixtures are synthetic. Native Android acceptance remains a distinct gate and must not be inferred from hosted or cross-compiled checks.

## Exclusions

Do not implement credential testing, third-party account authentication, scraped breach dumps, account-level password exposure checks, or remote collection in this module. Any future defensive metadata interoperability must use separately reviewed, personally nonidentifying and authorised inputs, with independent receipt provenance and bounded local behavior.
