"""Compare archived MRMS crops using radar-ng, persistence and pySTEPS motion."""

import argparse
import csv
import gzip
import subprocess
import tempfile
import xml.etree.ElementTree as ET
from datetime import datetime, timedelta
from pathlib import Path
from urllib.request import urlopen

import eccodes
import numpy as np

ROOT = "https://noaa-mrms-pds.s3.amazonaws.com/"
PRODUCT = "CONUS/MergedBaseReflectivityQC_00.50"
LEADS = range(10, 91, 10)
SIDE = 256


def key_time(key):
    return datetime.strptime(key.removesuffix(".grib2.gz").split("_")[-1], "%Y%m%d-%H%M%S")


def select(keys, target):
    times = sorted((key_time(k), k) for k in keys if k.endswith(".grib2.gz"))
    anchor = max(t for t, _ in times if t <= target)
    if target - anchor > timedelta(seconds=135):
        raise ValueError(f"Stale scan at {target}")
    chosen = []
    for minutes in (-15, -10, -5, 0, *LEADS):
        goal = anchor + timedelta(minutes=minutes)
        stamp, key = min(times, key=lambda item: abs(item[0] - goal))
        if abs(stamp - goal) > timedelta(seconds=135):
            raise ValueError(f"No scan near {goal}")
        chosen.append((stamp, key))
    return chosen


def read_grid(key):
    with urlopen(ROOT + key, timeout=60) as response:
        handle = eccodes.codes_new_from_message(gzip.decompress(response.read()))
    try:
        geometry = [
            eccodes.codes_get(handle, name)
            for name in (
                "Ni",
                "Nj",
                "scanningMode",
                "latitudeOfFirstGridPointInDegrees",
                "longitudeOfFirstGridPointInDegrees",
                "iDirectionIncrementInDegrees",
                "jDirectionIncrementInDegrees",
            )
        ]
        if not np.allclose(geometry, [7000, 3500, 0, 54.995, 230.005, 0.01, 0.01]):
            raise ValueError(f"Unexpected MRMS grid {geometry}")
        values = eccodes.codes_get_values(handle).reshape(3500, 7000)
        values[values == eccodes.codes_get(handle, "missingValue")] = -999
        return values
    finally:
        eccodes.codes_release(handle)


def collect(target, path):
    prefix = f"{PRODUCT}/{target:%Y%m%d}/"
    with urlopen(ROOT + "?list-type=2&prefix=" + prefix, timeout=60) as response:
        doc = ET.parse(response)
    if doc.findtext("{*}IsTruncated") != "false":
        raise ValueError("Incomplete MRMS listing")
    chosen = select([k.text for k in doc.findall(".//{*}Key")], target)
    anchor = read_grid(chosen[3][1])
    # Pick the wettest fixed block at issue time. Never look ahead to choose a crop.
    blocks = anchor[: 13 * SIDE, : 27 * SIDE].reshape(13, SIDE, 27, SIDE)
    counts = (blocks >= 35).sum(axis=(1, 3))
    y, x = np.array(np.unravel_index(counts.argmax(), counts.shape)) * SIDE
    frames = np.empty((len(chosen), SIDE, SIDE), dtype="<f4")
    for i, (_, key) in enumerate(chosen):
        grid = anchor if i == 3 else read_grid(key)
        frames[i] = grid[y : y + SIDE, x : x + SIDE]
    temp = path.with_suffix(".part.npz")
    np.savez_compressed(temp, frames=frames, keys=[k for _, k in chosen], row=y, col=x)
    temp.replace(path)


def predict(binary, frames, interval):
    from pysteps.extrapolation.semilagrangian import extrapolate
    from pysteps.motion.lucaskanade import dense_lucaskanade

    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        shape = f"{SIDE}x{SIDE}"
        (root / "manifest.json").write_text("{}")
        for i, frame in enumerate(frames):
            frame.astype("<f4").tofile(root / f"nowcast_{shape}_t{i}.f32")
        subprocess.run(
            [
                binary,
                "--shape",
                shape,
                "--input-dir",
                root,
                "--out-dir",
                root,
                "--json",
                root / "timing.json",
                "--iters",
                "1",
                "--horizon-minutes",
                "90",
                "--interval-seconds",
                str(interval),
            ],
            check=True,
        )
        radar = np.fromfile(root / f"rust_{shape}_fc.f32", dtype="<f4").reshape(18, SIDE, SIDE)
    motion = dense_lucaskanade(np.where(frames < 5, 0, frames))
    steps = [m * 60 / interval for m in LEADS]
    moved = extrapolate(frames[-1], motion, steps)
    return {"radar-ng": radar[1::2], "persistence": [frames[-1]] * len(LEADS), "pysteps-motion": moved}


def score(forecast, truth, threshold):
    known = np.isfinite(truth) & (truth > -100)
    wet = truth >= threshold
    predicted = np.isfinite(forecast) & (forecast >= threshold)
    hits = np.count_nonzero(known & wet & predicted)
    misses = np.count_nonzero(known & wet & ~predicted)
    false = np.count_nonzero(known & ~wet & predicted)
    union = hits + misses + false
    return (np.count_nonzero(known), hits, misses, false, hits / union if union else None)


def replay(path, binary, writer):
    with np.load(path) as case:
        keys, frames = case["keys"], case["frames"]
        stamps = [key_time(k) for k in keys]
        gaps = [(b - a).total_seconds() for a, b in zip(stamps[:3], stamps[1:4])]
        if min(gaps) <= 0 or max(gaps) > 450:
            raise ValueError(f"Invalid input spacing {gaps} in {path}")
        predictions = predict(binary, frames[:4], int(np.median(gaps)))
        for i, lead in enumerate(LEADS):
            for threshold in (20, 35):
                for model, values in predictions.items():
                    writer.writerow(
                        [
                            stamps[3],
                            case["row"],
                            case["col"],
                            stamps[i + 4],
                            lead,
                            model,
                            threshold,
                            *score(values[i], frames[i + 4], threshold),
                        ]
                    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/bench_nowcast"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("dates", nargs="+", help="UTC dates YYYYMMDD at 20:00")
    args = parser.parse_args()
    args.cache.mkdir(parents=True, exist_ok=True)
    with args.output.open("x", newline="") as file:
        writer = csv.writer(file)
        writer.writerow(
            "anchor row col observed lead_min model dbz known hits misses false_alarms csi".split()
        )
        for date in dict.fromkeys(args.dates):
            target = datetime.strptime(date, "%Y%m%d").replace(hour=20)
            path = args.cache / f"{date}.npz"
            if not path.exists():
                collect(target, path)
            replay(path, args.binary, writer)
            file.flush()


if __name__ == "__main__":
    main()
