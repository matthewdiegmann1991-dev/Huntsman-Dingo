# OpenPGP forensic inventory (experimental)

**Purpose:** Deterministic offline extraction of primary keys, subkeys, fingerprints, user IDs and epoch validity fields from GnuPG `--with-colons` output.

## Source → insight → significance → implementation → acceptance
| Source evidence | Insight | Significance/application | Rust implementation | Acceptance |
|---|---|---|---|---|
| Historical INCD 119 public-key metadata | Primary and encryption subkey form one key hierarchy | Avoid double-counting identities | `PrimaryKey` with `Subkey` children | Exact primary/subkey fingerprint fixture |
| GnuPG colon records | Machine-readable fields reduce text scraping errors | Reproducible ingestion | `parse_colons` | Malformed and incomplete records rejected |
| 2021–2023 historical expiry | Validity is time-dependent | Avoid treating historical keys as currently valid | Epoch creation/expiry fields | Preserve expiry without interpreting it as current trust |
| Primary and subkey fingerprints | Full fingerprints are stronger joins than short IDs | OSINT correlation | `matching_fingerprints` | Exact full fingerprint match |
| Untrusted evidence | Bounded parsing limits memory exposure | Rootless Android suitability | Byte, record and line caps | Oversize input rejected |

## Acquisition and verification separation
Recommended evidence procedure: acquire original ASCII-armoured public key from the cited publisher, preserve bytes and SHA-256, and run GnuPG on an isolated temporary home directory. To produce a colon-format listing after importing the public key into that isolated home:

```sh
gpg --homedir "$GNUPGHOME" --batch --with-colons --fingerprint --fingerprint --list-keys
```

**Critical:** This Rust crate only parses GnuPG listing output. It does not cryptographically verify signatures, validate source authenticity, verify certification chains, prove current organisational control or authenticate transactions. GnuPG's cryptographic checks and independent source attestation must be recorded as separate evidence.

Historical case reference: INCD 119 <team@cyber.gov.il>; primary `67D0E84BBAEB10507BD8AA1210AB8221D574DAD7`; subkey `B7EDA21D27DFA75B25ADB94BA88EBC5B76AA44D1`; recorded expiry 19 September 2023. No private key is included or requested.

## Status and non-regression
- Published under `experimental/` on main; existing runtime and workspace members unchanged.
- Unit tests authored but **not executed**: Cargo is unavailable in the current execution environment.
- No original key material has been independently retrieved in this change.
- This is not a streaming parser, and is not integrated into the evidence vault.
- Next gates: `cargo fmt --manifest-path experimental/openpgp-inventory/Cargo.toml --check`, `cargo test --manifest-path experimental/openpgp-inventory/Cargo.toml`, `cargo clippy --manifest-path experimental/openpgp-inventory/Cargo.toml --all-targets -- -D warnings`; then native Android AArch64 and existing-workspace regression gates.
