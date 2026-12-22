#!/usr/bin/env bash
# Launch RustSuite (the release build ./build.sh makes).
#
# To force a scale for one launch:
#   ./run.sh 2                  (pass the scale as the first argument)
#   RUSTSUITE_SCALE=1.5 ./run.sh (or an environment variable)
set -u
DIR="$(cd "$(dirname "$0")" && pwd)"

if [[ "${1:-}" =~ ^[0-9]+(\.[0-9]+)?$ ]]; then
    export RUSTSUITE_SCALE="${RUSTSUITE_SCALE:-$1}"
    shift
fi

BIN="$DIR/target/release/rustsuite"
if [ ! -f "$BIN" ] && [ ! -f "$BIN.exe" ]; then
    echo "target/release/rustsuite not found. Build it first:  ./build.sh" >&2
    exit 1
fi
# The system's allocator keeps a pool of memory per thread unless told otherwise.
export MALLOC_ARENA_MAX="${MALLOC_ARENA_MAX:-2}"
exec "$BIN" "$@"
