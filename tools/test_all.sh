#!/bin/sh
# Run every A380 crate's tests. The root workspace only covers crates/fms, so
# `cargo test` at the root alone misses the rest. Oracle tests need FlyByWire's
# goldens; they run (--include-ignored) only when E:/A380/fbw-build or one of
# the oracle env vars is there, otherwise they show as ignored.
cd "$(dirname "$0")/.."
EXTRA=""
if [ -d /e/A380/fbw-build ] || env | grep -qE '^(FMS|GPWS|OANS|HOSTS)_ORACLE_DIR=|^(RMP|ECL)_ORACLE_GOLDEN=|^FWS_ORACLE_STATES='; then
  EXTRA="-- --include-ignored"
fi
failed=""
for dir in . crates/* installer/engine Converter; do
  [ -f "$dir/Cargo.toml" ] || continue
  # Only builds once vendored into FlyByWire (tools/sync-deep-systems.sh); its tests run in the plugin.
  [ "$dir" = crates/deep_systems ] && continue
  echo "=== $dir"
  ( cd "$dir" && cargo test --quiet --no-fail-fast $EXTRA ) || failed="$failed $dir"
done
[ -z "$failed" ] && echo "all passed" && exit 0
echo "FAILED:$failed"; exit 1
