#!/usr/bin/env bash
set -euo pipefail
# Run against an existing local emulator. Maestro clears Radar's app data.
cd "$(dirname "$0")/../frontend"
case ${1:-} in
  "") replay=false ;;
  --replay) replay=true ;;
  *) echo "Usage: bash scripts/android.sh [--replay]" >&2; exit 2 ;;
esac
for tool in adb maestro node; do
  command -v "$tool" >/dev/null || { echo "Missing $tool on PATH" >&2; exit 1; }
done
timer=$(command -v timeout || command -v gtimeout) || {
  echo "Install GNU coreutils for timeout (gtimeout on macOS)." >&2
  exit 1
}
serial=${ANDROID_SERIAL:-}
if [[ -z $serial ]]; then
  serial=$(adb devices | awk '$1 ~ /^emulator-[0-9]+$/ && $2 == "device" { print $1 }')
fi
if [[ ! $serial =~ ^emulator-[0-9]+$ ]]; then
  echo "Start one Android emulator or select one with ANDROID_SERIAL=emulator-5554." >&2
  adb devices >&2
  exit 1
fi
export ANDROID_SERIAL="$serial"
id=$(node -p "require('./identity').androidPackage")
out=$(mktemp -d "${TMPDIR:-/tmp}/radar-android.XXXXXXXX")
echo "Device: $serial. Maestro clears $id app data. Results: $out"

wait_ready() {
  local boot
  for _ in {1..30}; do
    boot=$("$timer" 3 adb shell getprop sys.boot_completed 2>/dev/null) || boot=""
    if [[ ${boot//$'\r'/} == 1 ]] && "$timer" 3 adb shell pm path android 2>/dev/null | grep -q '^package:'; then
      return 0
    fi
    sleep 1
  done
  echo "Android device $serial is unavailable" >&2
  return 1
}

trap '"$timer" 10 adb logcat -d | grep -iE "inmap|maplibre|AndroidRuntime" > "$out/radar.log" || true' EXIT
wait_ready
if ! "$timer" 8 adb shell pm path "$id" | grep -q '^package:'; then
  echo "Install $id first. See docs/app/phone-acceptance.md." >&2
  exit 1
fi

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
    if ! "$timer" 3 adb get-state 2>/dev/null | grep -qx device; then
      "$timer" 5 adb reconnect || true
    fi
    wait_ready || return 1
  done
}
status=0
run_flow fast 06-fast-radar || {
  echo "Fast radar failed. Check $out/fast-*/ before retrying." >&2
  exit 1
}
if [[ $replay == true ]]; then
  base=$(node -p "require('./identity').defaultServerUrl")
  curl -fsS --max-time 30 "$base/api/replays" -o "$out/catalogue.json"
  node -e '
    const cases = require(process.argv[1]).cases;
    const missing = ["greenfield-2024", "rolling-fork-2023"].filter(id => !cases.some(c => c.id === id));
    if (missing.length) {
      console.error("Fast radar passed. Replay tests blocked by missing cases at " + process.argv[2] + ": " + missing.join(", "));
      process.exit(2);
    }' "$out/catalogue.json" "$base/api/replays"
  run_flow greenfield 07-replay -e REPLAY_CASE=Greenfield || status=1
  run_flow rolling-fork 07-replay -e 'REPLAY_CASE=Rolling Fork' || status=1
fi
exit "$status"
