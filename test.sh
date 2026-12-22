#!/usr/bin/env bash
# Build and run the test suite: every crate's tests. Arguments go to cargo test
# (./test.sh -p rustsuite-core, ./test.sh some_test_name).
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$DIR"

# Nothing a test sets may reach ~/.rustsuite/settings.json of the person running
# them: they get a settings file of their own and hold settings in memory.
PREFS="$(mktemp -d)"
trap 'rm -rf "$PREFS"' EXIT
export RUSTSUITE_SETTINGS="$PREFS/settings.json"
export RUSTSUITE_TEST_IN_MEMORY_SETTINGS=true
# Sizes follow the desktop font. The tests pin the smallest size, so that a
# measured width means the same on every machine.
export RUSTSUITE_FONT_SIZE=11
mkdir -p "$PREFS/tmp"
export TMPDIR="$PREFS/tmp" TMP="$PREFS/tmp" TEMP="$PREFS/tmp"
cargo test --workspace "$@"
