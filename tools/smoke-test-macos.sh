#!/usr/bin/env bash
# End-to-end check of a built RustSuite.app on a Mac, as the release workflow
# runs it: the app's signature verifies, the app starts with a new project and
# its proxy carries HTTP and HTTPS.
#
# It needs python3 and openssl. Usage:
#   tools/smoke-test-macos.sh [path/to/RustSuite.app]
set -euo pipefail
DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP="${1:-$DIR/build/mac/RustSuite.app}"
WORK="$(mktemp -d)"
APP_PID=""; TARGET_PID=""
cleanup() {
    [ -n "$APP_PID" ] && kill -9 "$APP_PID" 2>/dev/null || true
    [ -n "$TARGET_PID" ] && kill "$TARGET_PID" 2>/dev/null || true
    rm -rf "$WORK"
}
trap cleanup EXIT
fail() {
    echo "FAIL: $*" >&2
    echo "--- the app's own output" >&2; cat "$WORK/app.log" >&2 2>/dev/null || true
    exit 1
}
ok() { echo "ok   $*"; }
listening() { (exec 3<>/dev/tcp/127.0.0.1/8080) 2>/dev/null; }

[ -x "$APP/Contents/MacOS/RustSuite" ] || fail "no app at $APP"
codesign --verify --deep --strict "$APP" && ok "signature verifies"

# A small local target: Python's file server, listing an empty folder.
mkdir "$WORK/site"
python3 -m http.server 8765 --bind 127.0.0.1 --directory "$WORK/site" >/dev/null 2>&1 &
TARGET_PID=$!
for _ in $(seq 1 60); do curl -fs -o /dev/null http://127.0.0.1:8765/ && break; sleep 1; done
curl -fs -o /dev/null http://127.0.0.1:8765/ || fail "the test target did not start"

# A project on the command line skips the startup dialog. The proxy listener
# starts with the window, so wait until it takes connections.
"$APP/Contents/MacOS/RustSuite" "$WORK/smoke.rsuite" >"$WORK/app.log" 2>&1 &
APP_PID=$!
for _ in $(seq 1 180); do listening && break; sleep 1; done
if ! listening; then
    echo "--- listening ports"; lsof -nP -iTCP -sTCP:LISTEN 2>/dev/null || true
    fail "the proxy listener did not open on 127.0.0.1:8080"
fi
ok "app started (pid $APP_PID), proxy listening"

via="$(curl -s -o /dev/null -w '%{http_code}' -x http://127.0.0.1:8080 http://127.0.0.1:8765/ || true)"
[ "$via" = 200 ] || fail "HTTP through the proxy (answer: ${via:-none})"
ok "HTTP through the proxy"
curl -fs -x http://127.0.0.1:8080 http://rustsuite/cert/der -o "$WORK/ca.der"
openssl x509 -inform der -in "$WORK/ca.der" -out "$WORK/ca.pem"
[ "$(curl -s -o /dev/null -w '%{http_code}' --cacert "$WORK/ca.pem" -x http://127.0.0.1:8080 https://example.com/)" = 200 ] \
    || fail "HTTPS through the proxy, trusting its CA"
ok "HTTPS through the proxy, trusting its CA"
echo "smoke test passed"
