# Next execution handoff

1. Fetch live canonical `main` and record exact HEAD.
2. Verify clean physical Android AArch64 Termux checkout and fast-forward only if safe.
3. Run `cargo fmt --all -- --check`, `cargo check --workspace --all-targets --locked --offline`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo test --workspace --locked --offline`, `cargo build --workspace --release --locked --offline`.
4. Record each actual exit code, environment, SHA and AEST timestamp; do not claim results before running.
5. Execute CLI, HTTP, SQLite, graph and mobile Chrome acceptance on device.
6. Inspect all open PR diffs and historical sources; integrate unique validated functionality in dependency order.
7. Update completion and parity matrices with reproducible evidence and publish verified changes to main.

Completion baseline: provisional 35%; do not revise without an evidence-based criterion denominator.
