#!/usr/bin/env bash
# Local checks only. The iPhone Maestro flow clears Radar's simulator data.
set -euo pipefail
cd "$(dirname "$0")/../frontend"
mode=${1:-both}
case "$mode" in
  ios|carplay|both) ;;
  *) echo "Usage: bash scripts/mac.sh [ios|carplay|both]" >&2; exit 2 ;;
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
status=0
if [[ $mode != ios ]]; then
  echo "Running the CarPlay driving preview"
  IOS_SIMULATOR_UDID="$udid" bash scripts/test-carplay-simulator.sh || status=1
fi
if [[ $mode != carplay ]]; then
  echo "Running iPhone fast radar. Maestro clears Radar simulator data."
  id=$(node -p "require('./identity').bundleId")
  if [[ ${BUILD_IOS:-0} == 1 ]] || ! xcrun simctl get_app_container "$udid" "$id" app >/dev/null 2>&1; then
    SIMULATOR_UDID="$udid" MAESTRO_FLOW=.maestro/06-fast-radar.yaml bash scripts/test-ios-simulator.sh || status=1
  else
    maestro --device "$udid" test -e APP_ID="$id" .maestro/06-fast-radar.yaml || status=1
  fi
fi
exit "$status"
