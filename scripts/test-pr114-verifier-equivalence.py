"""Paired CI-only regression tests; simulated host/Cargo are not Android evidence."""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

PIN = "1ad8415f3d5dd059de534302a46eae89b036a707"
FIXTURE = "pr114-equivalence-created-fixture"
TARGET = "aarch64-linux-android"


def run(*args, **kwargs):
    return subprocess.run(args, check=True, text=True, capture_output=True, **kwargs).stdout


def executable(path, source):
    path.write_text(source)
    path.chmod(0o700)


def create_tools(root):
    tools = root / "bin"
    tools.mkdir()
    executable(tools / "rustc", """#!/bin/bash
set -eu
if [[ "$*" == "-vV" && "$MOCK_NATIVE" == 1 ]]; then
    printf 'rustc synthetic fixture\\nhost: aarch64-linux-android\\n'
    exit 0
fi
if [[ "$MOCK_PUBLICATION_FAIL" == 1 && " $* " == *" --test "* ]]; then
    echo 'synthetic publication compilation failure' >&2
    exit 17
fi
exec "$REAL_RUSTC" "$@"
""")
    executable(tools / "uname", """#!/bin/bash
set -eu
if [[ "$*" == "-m" && "$MOCK_NATIVE" == 1 ]]; then
    echo aarch64
else
    exec "$REAL_UNAME" "$@"
fi
""")
    executable(tools / "getprop", """#!/bin/bash
set -eu
[[ "$*" == "ro.build.version.sdk" ]]
echo 35
""")
    executable(tools / "cargo", """#!/bin/bash
set -eu
printf '%s\\0' "$PWD" "${CARGO_NET_OFFLINE:-}" "${CARGO_TARGET_DIR:-}" "$@" >>"$CALL_TRACE"
printf '\\n' >>"$CALL_TRACE"
if [[ "$MOCK_CARGO_FAIL" == "$1" ]]; then
    printf 'synthetic cargo failure: %s\\n' "$1" >&2
    exit 19
fi
case "$1" in
    --version) echo 'cargo synthetic fixture' ;;
    metadata)
        if [[ "$MOCK_MUTATE" == 1 ]]; then
            printf 'synthetic mutation\\n' >pr114-equivalence-created-fixture
        fi
        if [[ "$MOCK_EMPTY" != 1 ]]; then
            printf '{"packages":[]}\\n'
        fi
        ;;
    *) printf 'synthetic cargo gate: %s\\n' "$1" ;;
esac
""")
    return tools


def gate(name, status="PASS"):
    return (status, name)


PREFIX = [
    gate("WORKTREE_DISCOVERY"), gate("WORKTREE_CLEAN"), gate("PINNED_HEAD"),
    gate("LOCK_BLOB"), gate("LOCKED_RUSTIX"), gate("CACHE_INVENTORY"),
]
NATIVE = PREFIX + [
    gate("NATIVE_ANDROID"), gate("CARGO_VERSION"), gate("PUBLICATION_COMPILE"),
    gate("PUBLICATION_TESTS"),
]
METADATA = NATIVE + [gate("METADATA")]
PRESERVED = [gate("SOURCE_PRESERVATION")]
STOP = PRESERVED + [gate("DIAGNOSTIC_STOP", "FAIL")]
FULL = [gate(x) for x in ("FMT", "CHECK", "CLIPPY", "TEST", "RELEASE")]
DIAGNOSTIC = [gate("FULL_WORKSPACE_GATES", "UNKNOWN")]

META_ARGS = ["metadata", "--locked", "--offline", "--format-version", "1", "--filter-platform", TARGET]
CHECK_ARGS = ["check", "--workspace", "--all-targets", "--target", TARGET, "--locked", "--offline"]
CLIPPY_ARGS = ["clippy", *CHECK_ARGS[1:], "--", "-D", "warnings"]
ALL_CALLS = [
    ["--version"], META_ARGS, ["fmt", "--all", "--", "--check"],
    CHECK_ARGS, CLIPPY_ARGS,
    ["test", "--workspace", "--target", TARGET, "--locked", "--offline"],
    ["build", "--workspace", "--release", "--target", TARGET, "--locked", "--offline"],
]

CASES = [
    ("real_non_native", {"MOCK_NATIVE": "0"}, 2,
     PREFIX + [gate("NATIVE_ANDROID", "BLOCKED")] + PRESERVED, 0),
    ("diagnostic", {}, 0,
     METADATA + DIAGNOSTIC + PRESERVED + [gate("NATIVE_DIAGNOSTICS")], 2),
    ("full", {"FULL": "1"}, 0,
     METADATA + FULL + PRESERVED + [gate("FULL_NATIVE_GATES")], 7),
    ("metadata_failure", {"MOCK_CARGO_FAIL": "metadata"}, 1,
     NATIVE + [gate("METADATA", "FAIL")] + STOP, 2),
    ("metadata_empty", {"MOCK_EMPTY": "1"}, 1, METADATA + STOP, 2),
    ("clippy_failure", {"FULL": "1", "MOCK_CARGO_FAIL": "clippy"}, 1,
     METADATA + FULL[:2] + [gate("CLIPPY", "FAIL")] + STOP, 5),
    ("publication_compile_failure", {"MOCK_PUBLICATION_FAIL": "1"}, 1,
     NATIVE[:-2] + [gate("PUBLICATION_COMPILE", "FAIL")] + STOP, 1),
    ("detected_source_mutation", {"MOCK_MUTATE": "1"}, 1,
     METADATA + DIAGNOSTIC + [gate("SOURCE_PRESERVATION", "FAIL")], 2),
]


def paired_run(script, label, root, env, case, wt):
    name, overrides, expected_rc, expected_gates, count = case
    out = root / name / label
    out.mkdir(parents=True)
    trace = out / "cargo-calls.bin"
    proc = subprocess.run(["bash", str(script)], env=env | overrides | {
        "OUT": str(out), "CALL_TRACE": str(trace),
    }, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120)
    if proc.returncode != expected_rc:
        raise AssertionError(f"{name}/{label}: expected {expected_rc}, got {proc.returncode}\n{proc.stdout}")
    dirs = list(out.glob("pr114-native-*"))
    assert len(dirs) == 1, (name, label, dirs)
    evidence = dirs[0]
    records = []
    for line in (evidence / "results.tsv").read_text().splitlines()[1:]:
        _, status, check, detail = line.split("\t", 3)
        records.append((status, check, detail.replace(str(evidence), "<RUN>")))
    actual_gates = [(status, check) for status, check, _ in records]
    assert actual_gates == expected_gates, (name, label, actual_gates, expected_gates)

    calls = []
    if trace.exists():
        for raw in trace.read_bytes().splitlines():
            fields = raw.decode().rstrip("\0").split("\0")
            cwd, offline, target, *args = fields
            assert offline == "true", (name, args, offline)
            if args[0] != "--version":
                assert cwd == str(wt) and target == str(evidence / "target"), (name, fields)
            calls.append(args)
    assert calls == ALL_CALLS[:count], (name, label, calls, ALL_CALLS[:count])
    probe = evidence / "PUBLICATION_TESTS.stdout"
    if ("PASS", "PUBLICATION_TESTS") in actual_gates:
        assert "4 passed; 0 failed; 0 ignored" in probe.read_text(), (name, label)
    else:
        assert not probe.exists(), (name, label)
    artifacts = sorted(x.name for x in evidence.iterdir())
    return records, calls, artifacts, (
        (evidence / "git-status-before.bin").read_bytes(),
        (evidence / "git-status-after.bin").read_bytes(),
    )


def main():
    if len(sys.argv) != 4:
        raise SystemExit("usage: test-pr114-verifier-equivalence.py BASELINE CANDIDATE PINNED_WORKTREE")
    baseline, candidate, wt = (pathlib.Path(x).resolve() for x in sys.argv[1:])
    assert baseline.is_file() and candidate.is_file()
    assert run("git", "-C", str(wt), "rev-parse", "HEAD").strip() == PIN
    assert run("git", "-C", str(wt), "status", "--porcelain") == ""
    marker = wt / FIXTURE
    assert not marker.exists()
    real_rustc, real_uname = shutil.which("rustc"), shutil.which("uname")
    assert real_rustc and real_uname
    with tempfile.TemporaryDirectory(prefix="pr114-equivalence-", dir=os.environ.get("RUNNER_TEMP")) as tmp:
        root = pathlib.Path(tmp)
        tools = create_tools(root)
        env = os.environ.copy()
        env.pop("CARGO_TARGET_DIR", None)
        env.update({
            "PATH": str(tools) + os.pathsep + env["PATH"], "WT": str(wt),
            "CARGO_HOME": str(root / "cargo-home"),
            "RUSTUP_HOME": env.get("RUSTUP_HOME", str(pathlib.Path.home() / ".rustup")),
            "REAL_RUSTC": real_rustc, "REAL_UNAME": real_uname,
            "MOCK_NATIVE": "1", "FULL": "0", "MOCK_PUBLICATION_FAIL": "0",
            "MOCK_CARGO_FAIL": "", "MOCK_EMPTY": "0", "MOCK_MUTATE": "0",
        })
        for case in CASES:
            observations = []
            for script, label in ((baseline, "baseline"), (candidate, "candidate")):
                try:
                    observations.append(paired_run(script, label, root, env, case, wt))
                    assert marker.exists() == (case[0] == "detected_source_mutation")
                finally:
                    if marker.exists():
                        marker.unlink()
                assert run("git", "-C", str(wt), "status", "--porcelain") == ""
            assert observations[0] == observations[1], (case[0], observations)
            print(f"EQUIVALENCE_PASS {case[0]} exit={case[2]} gates={len(case[3])} cargo_calls={case[4]}", flush=True)
    print(f"PAIRED_REGRESSION_PASS cases={len(CASES)}; synthetic native/Cargo fixtures, not device acceptance")


if __name__ == "__main__":
    main()
