#!/usr/bin/env bash
# Build RustSuite in release mode: target/release/rustsuite.
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$DIR"
cargo build --release -p rustsuite
BIN=target/release/rustsuite
if [ -f "$BIN.exe" ]; then BIN="$BIN.exe"; fi
echo "Built $BIN ($(du -h "$BIN" | cut -f1))"
