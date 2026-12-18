#!/bin/sh
# Rebuild and copy only the plugin binaries; tools/install.sh does the full install with FlyByWire's instruments.
set -e
AIRCRAFT="${1:-/d/Steam Games/steamapps/common/X-Plane 12/Aircraft/A380 for X-Plane 12}"
TARGET="${CARGO_TARGET_DIR:-/d/A380/fbw-build/target}"
cd "$(dirname "$0")/.."
FEATURES="${FBW_FEATURES:-js,native-displays}"
# Fat LTO bakes the builder's own paths into the binary; keep them out of what ships.
export RUSTFLAGS="${RUSTFLAGS:--C target-cpu=x86-64-v2} --remap-path-prefix=${USERPROFILE:-$HOME}=~"
CARGO_TARGET_DIR="$TARGET" cargo +stable-x86_64-pc-windows-gnu build --release --features "$FEATURES"
cp "$TARGET/release/fbw_a380_systems.dll" "$AIRCRAFT/plugins/fbw_a380_systems/64/win.xpl"
case ",$FEATURES," in
  *,native-displays,*) cp "$TARGET/release/a380_displays.dll" "$AIRCRAFT/plugins/fbw_a380_systems/64/a380_displays.dll" ;;
esac
cp "$TARGET/release/fbw_a380_systems_server.exe" "$AIRCRAFT/plugins/fbw_a380_systems/64/fbw_a380_systems_server.exe"
echo "fast install into $AIRCRAFT"
