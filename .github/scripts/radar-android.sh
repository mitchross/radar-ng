#!/usr/bin/env bash
set -euo pipefail
cd frontend
# Keep each invocation isolated so an old disconnect never triggers a retry.
mkdir -p acceptance-results
out=$(mktemp -d "$PWD/acceptance-results/run.XXXXXXXX")
serial=${ANDROID_SERIAL:-$(adb get-serialno)}
export ANDROID_SERIAL="$serial"
id=$(node -p "require('./identity').androidPackage")

wait_ready() {
  local boot
  for _ in {1..30}; do
    boot=$(timeout 3 adb shell getprop sys.boot_completed 2>/dev/null) || boot=""
    if [[ ${boot//$'\r'/} == 1 ]] && timeout 3 adb shell pm path android 2>/dev/null | grep -q '^package:'; then
      return 0
    fi
    sleep 1
  done
  echo "Android device $serial is unavailable" >&2
  return 1
}

trap 'timeout 10 adb logcat -d | grep -iE "inmap|maplibre|AndroidRuntime" > "$out/radar.log" || true' EXIT
wait_ready
adb install -r android/app/build/outputs/apk/release/app-release.apk

run_flow() {
  local label=$1 flow=$2 attempt dir
  shift 2
  for attempt in 1 2; do
    dir="$out/$label-$attempt"
    mkdir -p "$dir" || return 1
    if maestro --device "$serial" test --test-output-dir "$dir" --debug-output "$dir" \
      -e APP_ID="$id" "$@" ".maestro/$flow.yaml"; then
      return 0
    fi
    # Maestro reports the transport failure in its debug log, not stdout.
    if [[ $attempt == 2 ]] || ! grep -rFq --include=maestro.log \
      "Command failed (host:transport:$serial): device offline" "$dir"; then
      return 1
    fi
    echo "Maestro lost $serial during $label. Waiting for ADB before one retry." >&2
    if ! timeout 3 adb get-state 2>/dev/null | grep -qx device; then
      timeout 5 adb reconnect || true
    fi
    wait_ready || return 1
  done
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
