"""Keep release dSYMs on the trusted Mac until GlitchTip confirms their UUIDs."""

import http.client
import json
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path
from urllib.parse import urlsplit

ARCHIVE = Path("ios/build/app.xcarchive")
PENDING = Path.home() / ".radar-ng" / "pending-dsyms"
HOST = "glitchtip.vanillax.me"
FILES = "/api/0/projects/homelab/radar-ng/files/dsyms/"
TARGETS = ("radarng.app", "Watch/radar-ngWatch.app", "PlugIns/RadarWidget.appex")


def uuids(binary):
    if binary.suffix == ".dSYM":
        files = list((binary / "Contents/Resources/DWARF").glob("*"))
        if len(files) != 1:
            raise RuntimeError(f"Expected one DWARF binary in {binary.name}")
        binary = files[0]
    output = subprocess.check_output(["xcrun", "dwarfdump", "--uuid", binary], text=True)
    ids = set(re.findall(r"uuid: ([0-9a-f-]{36})", output.lower()))
    if not ids:
        raise RuntimeError(f"No UUID in {binary.name}")
    return ids


def remember(symbol):
    ids = uuids(symbol)
    dest = PENDING / (min(ids) + ".dSYM")
    if not dest.exists():
        with tempfile.TemporaryDirectory(dir=PENDING) as tmp:
            data = Path(tmp) / symbol.name
            shutil.copytree(symbol, data)
            data.rename(dest)
    return ids


def bundle_info(bundle):
    with (bundle / "Info.plist").open("rb") as f:
        return plistlib.load(f)


def capture():
    app = ARCHIVE / "Products/Applications/radarng.app"
    symbols = {path.name: remember(path) for path in (ARCHIVE / "dSYMs").glob("*.dSYM")}
    required = set()
    for name in TARGETS:
        bundle = app if name == app.name else app / name
        ids = uuids(bundle / bundle_info(bundle)["CFBundleExecutable"])
        if not ids <= symbols.get(bundle.name + ".dSYM", set()):
            raise RuntimeError(f"Archive UUID mismatch for {name}")
        required.update(ids)
    # MapLibre distributes device symbols separately from its dynamic XCFramework.
    framework = app / "Frameworks/MapLibre.framework"
    ids = uuids(framework / "MapLibre")
    version = bundle_info(framework)["CFBundleShortVersionString"]
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise RuntimeError("Unexpected MapLibre version")
    return required, ids, version


def maplibre(version, expected):
    url = f"https://github.com/maplibre/maplibre-native/releases/download/ios-v{version}/MapLibre_ios_device.framework.dSYM.zip"
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "symbols.zip"
        subprocess.run(["curl", "-fsSL", "--retry", "2", "--max-time", "120", "-o", path, url], check=True)
        bundle = Path(tmp) / "MapLibre_ios_device.framework.dSYM"
        with zipfile.ZipFile(path) as archive:
            for name in ("Info.plist", "Resources/DWARF/MapLibre_ios_device"):
                archive.extract(f"{bundle.name}/Contents/{name}", tmp)
        if uuids(bundle) != expected:
            raise RuntimeError(f"MapLibre {version} UUID mismatch")
        remember(bundle)


def uploaded():
    path = FILES
    result = set()
    while path:
        conn = http.client.HTTPSConnection(HOST, timeout=20)
        try:
            conn.request("GET", path, headers={"Authorization": "Bearer " + os.environ["SENTRY_AUTH_TOKEN"]})
            response = conn.getresponse()
            if response.status != 200:
                raise RuntimeError(f"GlitchTip symbol list returned {response.status}")
            result.update(item["debugId"].lower() for item in json.load(response) if item.get("debugId"))
            link = re.search(r'<([^>]+)>; rel="next"; results="true"', response.getheader("Link", ""))
            # Follow only the pagination query. Never send the token to a returned host.
            path = FILES + "?" + urlsplit(link[1]).query if link else None
        finally:
            conn.close()
    return result


def recover():
    # A previous build can survive checkout cleanup in Xcode's archive intermediates.
    previous = Path(os.environ["RUNNER_TEMP"]) / "previous-dsyms"
    for name in TARGETS:
        candidate = previous / (Path(name).name + ".dSYM")
        if candidate.is_dir():
            remember(candidate)
    root = Path.home() / "Library/Developer/Xcode/DerivedData"
    for products in root.glob("radarng-*/Build/Intermediates.noindex/ArchiveIntermediates/radarng/BuildProductsPath"):
        for name in TARGETS:
            for bundle in products.glob("Release-*/" + Path(name).name):
                symbol = bundle.with_name(bundle.name + ".dSYM")
                if not symbol.is_dir() or not (bundle / "Info.plist").is_file():
                    continue
                info = bundle_info(bundle)
                if info["CFBundleIdentifier"].split(".")[:3] != ["com", "vanillax", "radar-ng"]:
                    continue
                if uuids(bundle / info["CFBundleExecutable"]) <= uuids(symbol):
                    remember(symbol)


def main():
    os.umask(0o077)
    if (os.environ.get("SENTRY_URL") != f"https://{HOST}/"
            or os.environ.get("SENTRY_ORG") != "homelab"
            or os.environ.get("SENTRY_PROJECT") != "radar-ng"
            or not os.environ.get("SENTRY_AUTH_TOKEN")):
        raise SystemExit("The Mac needs ~/.radar-ng/glitchtip-token before a release.")
    PENDING.mkdir(parents=True, exist_ok=True)
    if sys.argv[1:] == ["--recover"]:
        recover()
        return
    required, map_ids, version = capture()
    existing = uploaded()
    if not map_ids <= existing and not (PENDING / (min(map_ids) + ".dSYM")).exists():
        maplibre(version, map_ids)
    pending = {path: uuids(path) for path in PENDING.glob("*.dSYM")}
    missing = [path for path, ids in pending.items() if not ids <= existing]
    if missing:
        subprocess.run(["node_modules/.bin/sentry-cli", "debug-files", "upload", "--type", "dsym",
                        "--wait-for", "180", *missing], check=True)
    confirmed = uploaded()
    for path, ids in pending.items():
        if ids <= confirmed:
            shutil.rmtree(path)
    absent = (required | map_ids) - confirmed
    if absent:
        raise SystemExit("GlitchTip missing native symbols: " + ", ".join(sorted(absent)))
    print("GlitchTip verified native UUIDs for iOS, CarPlay, Watch, widget and MapLibre.")


if __name__ == "__main__":
    main()
