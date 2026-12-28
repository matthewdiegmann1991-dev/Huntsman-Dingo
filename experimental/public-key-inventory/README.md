# Public-key inventory (read-only)

**Purpose:** Inventory public SSH keys on an authorised local device without reading private-key contents or changing authentication settings. Public-key presence does not establish whether an account accepts that key.

**Origin:** User-requested audit of Huntsman-Dingo/GitHub, local Android Termux and Windows, and historical government OpenPGP references.

**Scope:** This isolated dependency-free Rust crate scans only `$HOME/.ssh/*.pub`, invokes `ssh-keygen -lf` on each public-key file and emits a line-oriented report. It does not enumerate account-side GitHub keys, GPG keyrings, SSH agents, Android keystore entries, Windows credential manager or remote endpoints. No network requests, key generation, uploads, rotations, revocations or file writes are performed.

**Execution on a machine with Rust and OpenSSH:**

```sh
cargo run --manifest-path experimental/public-key-inventory/Cargo.toml
cargo test --manifest-path experimental/public-key-inventory/Cargo.toml
```

**Follow-up verification:** Inspect GitHub account SSH authentication/signing keys and repository deploy keys in GitHub settings; separately list public OpenPGP fingerprints using `gpg --list-public-keys --with-fingerprint` on each authorised device. Verify fingerprint, expiry, revocation and intended account before any replacement. Add and test a new login key before revoking the old one. Do not upload private keys or publish keyring exports.

**Historical public key:** INCD 119 `team@cyber.gov.il`, primary fingerprint `67D0E84BBAEB10507BD8AA1210AB8221D574DAD7`, historical expiry 2023-09-19. Retain as historical only; do not represent it as a current valid authentication key without fresh authoritative evidence.

**Acceptance:** Local source presence and readback can be checked through GitHub. One unit test is authored for public-key filename filtering. Compilation, execution on Android/Windows, GitHub account key inventory, and actual rotations remain unverified.
