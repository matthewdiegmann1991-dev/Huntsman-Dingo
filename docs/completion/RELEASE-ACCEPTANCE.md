# Release acceptance

| Criterion | Status | Evidence |
|---|---|---|
| GitHub CI on e95eb81 | PASS | GitHub workflow history |
| GitHub Rust source checks on e95eb81 | PASS | GitHub workflow history |
| Source archive on e95eb81 | PASS | Physical Termux archive and workflow history |
| Current HEAD Rust fmt/check/clippy/test/release | NOT_TESTED | Run on current HEAD |
| Current HEAD native Android AArch64 build | NOT_TESTED | Physical Termux execution required |
| CLI and HTTP API runtime | NOT_TESTED | Native integration tests required |
| Android Chrome Web UI | NOT_TESTED | Physical browser acceptance required |
| SQLite and evidence persistence | NOT_TESTED | Restart and import tests required |
| Graph and transforms | NOT_TESTED | Integration tests required |
| SpiderFoot parity | NOT_TESTED | Comparative capability tests required |
| Maltego parity | NOT_TESTED | Comparative capability tests required |
| 16 KiB ELF LOAD alignment | NOT_TESTED | Inspect release binary |
| Final release archive | NOT_TESTED | Build at final release SHA |

Do not infer end-to-end acceptance from source archive or CI.
