# Huntsman-Dingo for Android Termux

Candidate for local analysis of authorised incident records. The primary
executable includes the loopback HTTP server, touch graph view and SQLite.
The workspace also retains legacy utilities and their compatibility paths.
The primary executable can run without launching those utilities.

## Build and check on the phone

Use unrooted AArch64 Termux, a clean Git checkout, and a free port 18865.
Initial dependency retrieval needs a network connection. The installed
application can import local files and render graphs offline.

```sh
pkg install -y git rust clang make llvm curl coreutils diffutils
sh scripts/verify-termux.sh
```

The verifier runs source checks, uses temporary synthetic records, tests a
release server, inspects ELF load alignment and installs the executable in
`$PREFIX/bin`. It checks the installed service and stops its temporary server.
Read the output for the exact Git revision and peak RSS. The import test
measures a single server handling 2,048 records. It cannot establish a
universal memory ceiling or validate Chrome.

## First case

```sh
huntsman-dingo doctor
case_id=$(huntsman-dingo investigation-create "Local review")
printf 'Case %s\n' "$case_id"
huntsman-dingo start
huntsman-dingo status --service
```

Open http://127.0.0.1:18865 in Chrome. Select the case number when
importing. Use **Entity relationships** to reload a case and tap a node.
The managed process lives independently of the browser. Android may still
terminate it. Use `huntsman-dingo stop` for a managed shutdown.
Plain `status` prints the static program descriptor. Use `status --service`
to query the running loopback process. No boot entry is installed.

## Storage, exports and recovery

Default private directory is `$PREFIX/var/lib/huntsman-dingo`. A legacy
`HUNTSMAN_INVESTIGATIONS_DB` override remains supported for existing cases.
The optional credentials file is created with mode 0600 and preserved on
reinstallation. No provider keys are required.

```sh
umask 077
cd "$PREFIX/var/lib/huntsman-dingo"
huntsman-dingo export "$case_id" json > "case-$case_id.json" 2> "case-$case_id.sha256"
sha256sum -c "case-$case_id.sha256"
huntsman-dingo backup
```

Choose json, csv, graphml or dot. Exports include the canonical graph hash.
The CLI emits the exact file checksum on standard error. Graph limits are
256 nodes and 512 edges. Inspect the truncation flag. The incident download
contains the latest 50 observations across cases and a hash of the compact
rows array. Source hashes are over the parser input for each accepted row.
Seals detect accidental changes. They do not authenticate a publisher.
Unknown confidence and open end times remain NULL.

Stop the service before restoring. Pass the basename printed by backup to
`huntsman-dingo restore`. An existing database gets a recovery copy.
Use `huntsman-dingo update` with a trusted, independently verified local
executable path. The installer runs that executable to check its health.
A failed health check after replacement restores the previous executable.
The updater does not verify vendor signatures. Restart after updating.

## Scope

Android verification, visual checks in Chrome, long-running resource tests
and feature parity are pending. No automated release or branch cleanup
is performed by these scripts. The optional sync script accepts only a
clean canonical main checkout and uses a fast-forward merge.
