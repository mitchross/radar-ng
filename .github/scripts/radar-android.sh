#!/usr/bin/env bash
set -euo pipefail
cd frontend
out="$PWD/acceptance-results"
mkdir -p "$out"
trap 'adb logcat -d | grep -iE "inmap|maplibre|AndroidRuntime" > "$out/radar.log" || true' EXIT
adb install -r android/app/build/outputs/apk/release/app-release.apk
id=$(node -p "require('./identity').androidPackage")
run_flow() {
  local label=$1 flow=$2
  shift 2
  maestro test --test-output-dir "$out/$label" --debug-output "$out/$label" \
    -e APP_ID="$id" "$@" ".maestro/$flow.yaml"
}
status=0
run_flow fast 06-fast-radar || status=1
if [[ ${REPLAY:-false} == true ]]; then
  base=$(node -p "require('./identity').defaultServerUrl")
  curl -fsS --max-time 30 "$base/api/replays" -o "$out/catalogue.json"
  node -e '
    const cases = require(process.argv[1]).cases;
    for (const id of ["greenfield-2024", "rolling-fork-2023"]) {
      if (!cases.some(c => c.id === id)) throw Error("Missing published replay " + id);
    }' "$out/catalogue.json"
  run_flow greenfield 07-replay -e REPLAY_CASE=Greenfield || status=1
  run_flow rolling-fork 07-replay -e 'REPLAY_CASE=Rolling Fork' || status=1
fi
exit "$status"
