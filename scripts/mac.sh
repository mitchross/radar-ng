#!/usr/bin/env bash
# Local checks only. The iPhone Maestro flow clears Radar's simulator data.
set -euo pipefail
cd "$(dirname "$0")/../frontend"
mode=${1:-both}
case "$mode" in
  ios|carplay|both|status) ;;
  *) echo "Usage: bash scripts/mac.sh [ios|carplay|both|status]" >&2; exit 2 ;;
esac
command -v xcrun >/dev/null || { echo "Run on macOS with Xcode installed." >&2; exit 1; }
udid=${SIMULATOR_UDID:-}
if [[ -z $udid ]]; then
  udid=$(xcrun simctl list devices booted -j | python3 -c '
import json, sys
phones = [d["udid"] for runtime, devices in json.load(sys.stdin)["devices"].items()
          if ".iOS-" in runtime for d in devices if d["state"] == "Booted"
          and "iPhone" in d.get("deviceTypeIdentifier", d["name"])]
if len(phones) != 1:
    sys.exit("Boot one iPhone in Simulator or set SIMULATOR_UDID to an iPhone simulator UUID.")
print(phones[0])')
fi
xcrun simctl bootstatus "$udid" -b
echo "Using iPhone simulator $udid"
# Capture before another launch clears the simulator. Keep the complete screen
# local and print only radar diagnostics, even for a single-line hierarchy.
capture_status() {
  local out
  out=$(mktemp -d "${TMPDIR:-/tmp}/radar-ios-status.XXXXXXXX") || return 1
  echo "Current simulator screen and hierarchy: $out"
  xcrun simctl io "$udid" screenshot "$out/screen.png" || echo "Screenshot unavailable." >&2
  if ! maestro --device "$udid" hierarchy >"$out/hierarchy.txt"; then
    echo "Could not read Maestro hierarchy. Check the screenshot." >&2
    return 1
  fi
  if ! grep -Eo 'radar-close-(pending|ready|fallback)|In-map:[^"<]*|fallback:[^"<]*|last error:[^"<]*|no errors[^"<]*' "$out/hierarchy.txt" | sort -u; then
    echo "No radar diagnostics visible. Check the screenshot." >&2
  fi
}

if [[ $mode == status ]]; then
  capture_status
  exit 0
fi

status=0
if [[ $mode != ios ]]; then
  echo "Running the CarPlay driving preview"
  IOS_SIMULATOR_UDID="$udid" bash scripts/test-carplay-simulator.sh || status=1
fi
if [[ $mode != carplay ]]; then
  echo "Running iPhone fast radar. Maestro clears Radar simulator data."
  id=$(node -p "require('./identity').bundleId")
  ios_status=0
  if [[ ${BUILD_IOS:-0} == 1 ]] || ! xcrun simctl get_app_container "$udid" "$id" app >/dev/null 2>&1; then
    SIMULATOR_UDID="$udid" MAESTRO_FLOW=.maestro/06-fast-radar.yaml bash scripts/test-ios-simulator.sh || ios_status=$?
  else
    maestro --device "$udid" test -e APP_ID="$id" .maestro/06-fast-radar.yaml || ios_status=$?
  fi
  if (( ios_status != 0 )); then
    status=$ios_status
    capture_status || true
  fi
fi
exit "$status"
