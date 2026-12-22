#!/usr/bin/env bash
# Publish a release, built on GitHub.
#
# The script makes a draft release, and GitHub builds, tests and attaches the
# three files from the pushed commit. The assets keep fixed names, so the
# releases/latest/download/ links always serve the newest release.
#
# Usage:
#   ./publish.sh <notes-file>            draft the release and start the three builds
#   ./publish.sh --publish <timestamp>   make the draft public, once the builds are attached
set -e
DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$DIR"
REPO="${RUSTSUITE_REPO:?set RUSTSUITE_REPO to owner/name of the GitHub repository to publish to}"
ASSETS="rustsuite-x86_64.appimage rustsuite-macos-arm64.dmg rustsuite-windows-x64.zip"

if [ "${1:-}" = "--publish" ]; then
    TS="${2:?usage: ./publish.sh --publish <timestamp>}"
    have="$(gh release view "$TS" --repo "$REPO" --json assets --jq '.assets[].name')"
    for name in $ASSETS; do
        echo "$have" | grep -qx "$name" || { echo "the draft has no $name yet: a build is still running, or failed its test"; exit 1; }
    done
    gh release edit "$TS" --repo "$REPO" --draft=false --latest >/dev/null
    echo ">> verifying"
    for name in $ASSETS; do
        target="$(curl -sI "https://github.com/$REPO/releases/latest/download/$name" \
            | grep -i '^location' | grep -o 'releases/download/[^/]*' || true)"
        if [ "$target" = "releases/download/$TS" ]; then echo "   ok  $name  (latest link -> $TS)"
        else echo "   FAIL $name  latest->$target"; exit 1; fi
    done
    echo "Published https://github.com/$REPO/releases/tag/$TS"
    exit 0
fi

NOTES="${1:?usage: ./publish.sh <notes-file>   or   ./publish.sh --publish <timestamp>}"
[ -f "$NOTES" ] || { echo "missing notes file $NOTES"; exit 1; }

# GitHub builds what is on GitHub: everything has to be committed and pushed.
[ -z "$(git status --porcelain)" ] || { echo "there are uncommitted changes"; exit 1; }
git fetch -q origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || { echo "HEAD is not what origin/main holds: push first"; exit 1; }

TS="$(date -u +%Y%m%d-%H%M%S)"
echo ">> drafting $TS"
gh release create "$TS" --repo "$REPO" --draft --target main --title "RustSuite $TS" --notes-file "$NOTES" >/dev/null
for wf in linux-app.yml macos-app.yml windows-app.yml; do
    gh workflow run "$wf" --repo "$REPO" --ref main -f release="$TS"
done
echo
echo "Draft $TS made and the three builds started. Watch them with:  gh run list --repo $REPO -L 5"
echo "A build that fails its test attaches nothing: look at the failure, then run it again."
echo "Add the checksums each build prints to the notes, then:  ./publish.sh --publish $TS"
