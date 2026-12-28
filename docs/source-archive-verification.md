# Verify a published source archive offline

Download the commit-specific source ZIP and its checksum from the successful
source archive workflow. In a trusted local clone containing the exact commit,
run the existing host-side Python tool:

```bash
python3 -B scripts/archive-verified-source.py --repo . \
  --ref FULL_COMMIT_SHA --verify /path/to/HUNTSMAN-DINGO-FULL_COMMIT_SHA.zip
```

A successful receipt prints the commit, count of tracked files, SHA-256 of the
archive and `VERIFICATION=PASS`. It checks membership, each Git blob's bytes
and file mode, SHA-256 manifest digests, and the expected manifest schema,
repository label and scope. Duplicate JSON keys and non-regular manifest
entries are rejected. The repository label is not an independent authentication
of the sender; the supplied Git commit must come from a trusted source.
The archive's creation timestamp is descriptive, not a trusted timestamp.

This command does not install, extract or execute archive contents. It is
independent of native Android software acceptance and requires only Git and
Python on the verification host.
