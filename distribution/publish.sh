#!/bin/sh
# distribution/publish.sh <version> ["release notes"] [--patch-from <version>] [--prerelease] [--dev|--experimental] [--texture-pack 4k=<dir>] [--texture-pack 8k=<dir>]
# --dev and --experimental publish a test build: a prerelease the stable channel cannot see, carrying manifest-dev.json or manifest-experimental.json for that channel of the installer.
set -e
VERSION="${1:?usage: distribution/publish.sh <version> [notes] [--patch-from <version>] [--prerelease]}"
NOTES="${2:-}"
shift; [ $# -gt 0 ] && shift
PRE=""
PATCH=""
PACKS=""
DEV=""
SUF=""
LABEL=""
while [ $# -gt 0 ]; do
  case "$1" in
    --prerelease) PRE="--prerelease" ;;
    --dev) DEV="--dev"; SUF="-dev"; PRE="--prerelease"; LABEL=" (dev build)" ;;
    --experimental) DEV="--experimental"; SUF="-experimental"; PRE="--prerelease"; LABEL=" (experimental build)" ;;
    --patch-from) PATCH="--patch-from $2"; shift ;;
    --texture-pack) PACKS="$PACKS --texture-pack $2"; shift ;;
  esac
  shift
done
REPO=Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST="$ROOT/dist/$VERSION$SUF"
TARGET=/e/A380/fbw-build/target

echo "== installer engine"
(cd "$ROOT/installer/engine" && CARGO_TARGET_DIR="$TARGET" RUSTFLAGS="-C target-feature=+crt-static --remap-path-prefix=$USERPROFILE=~" \
  cargo +stable-x86_64-pc-windows-msvc build --release --target x86_64-pc-windows-msvc)
BUILT="$TARGET/x86_64-pc-windows-msvc/release/a380x-xp-engine.exe"
SETUP="$(ls "$ROOT"/installer/dist/A380-for-X-Plane-12-Installer-*-x64.exe 2>/dev/null | tail -1)"

if [ -f "$DIST/manifest$SUF.json" ] && ls "$DIST"/*.zip >/dev/null 2>&1; then
  echo "== using the existing package in $DIST (delete it to repackage)"
else
  echo "== packaging $VERSION"
  python "$ROOT/tools/package_release.py" "$VERSION" --notes "$NOTES" --installer "$BUILT" $PATCH $PACKS $DEV
fi
INSTALLER=""
if [ -n "$SETUP" ]; then
  INSTALLER="$DIST/$(basename "$SETUP")"
  cp "$SETUP" "$INSTALLER"
fi

echo "== GitHub release v$VERSION"
gh repo view "$REPO" >/dev/null 2>&1 || { echo "$REPO is not reachable with gh; log in with gh auth login" >&2; exit 1; }
if ! gh release view "v$VERSION" --repo "$REPO" >/dev/null 2>&1; then
  gh release create "v$VERSION" "$DIST/tree$SUF.json" --repo "$REPO" $PRE \
    --title "A380 for X-Plane 12 (Ported from FBW A380) $VERSION$LABEL" --notes "${NOTES:-Release $VERSION}"
fi
if [ -n "$DEV" ]; then
  # A test build carries only its own files: the beta scripts and the Mac and Linux screens stay on the stable release.
  set -- "$DIST"/*.zip "$DIST/tree$SUF.json"
else
  cmp -s "$ROOT/tools/beta/mac.sh" "$ROOT/tools/beta/linux.sh" || { echo "tools/beta/mac.sh and linux.sh differ" >&2; exit 1; }
  set -- "$DIST"/*.zip "$DIST/tree.json" "$ROOT/tools/beta/mac.sh" "$ROOT/tools/beta/linux.sh" $INSTALLER
  # The native screens for Mac and Linux, which the beta scripts download from the latest release.
  for LIBFILE in "$ROOT"/dist/native/liba380_displays-*; do
    [ -f "$LIBFILE" ] && set -- "$@" "$LIBFILE"
  done
fi
TOTAL=$#
N=0
for FILE in "$@"; do
  N=$((N + 1))
  echo "[$N/$TOTAL] $(basename "$FILE") ($(( $(wc -c < "$FILE") / 1048576 )) MB)"
  gh release upload "v$VERSION" "$FILE" --repo "$REPO" --clobber
done
gh release upload "v$VERSION" "$DIST/manifest$SUF.json" --repo "$REPO" --clobber

echo
echo "Published v$VERSION to https://github.com/$REPO/releases/tag/v$VERSION"
echo "Installer: ${INSTALLER:-none (build installer/ with npm run package:win first)}"
