#!/usr/bin/env python3
"""Build rust/crates/radar-api/assets/tornado-tracks.bin.gz from NOAA/NWS SPC tornado CSV.

Source: https://www.spc.noaa.gov/wcm/data/1950-2025_actual_tornadoes.csv (US government public domain).
Format:
  Header (8 bytes): b"TORN1\0\0\0"
  Records (31 bytes each, little-endian <HBBb2siiiiHHHH):
    yr (u16), mo (u8), dy (u8), ef (i8: 0..=5 or -1 for unknown), st (2 ASCII bytes),
    slat_e4 (i32), slon_e4 (i32), elat_e4 (i32), elon_e4 (i32),
    len_x100 (u16), wid_yd (u16), inj (u16), fat (u16)
  Sorted ascending by (ef, yr, mo, dy, slat_e4, slon_e4) so strong tracks render on top.
"""

import csv
import gzip
import io
import struct
import sys
import urllib.request
from pathlib import Path

SOURCE_URL = "https://www.spc.noaa.gov/wcm/data/1950-2025_actual_tornadoes.csv"
MAGIC = b"TORN1\0\0\0"
RECORD = struct.Struct("<HBBb2siiiiHHHH")
OUT_PATH = Path(__file__).resolve().parent.parent / "crates" / "radar-api" / "assets" / "tornado-tracks.bin.gz"


def load_csv_text(arg: str | None) -> str:
    if arg:
        return Path(arg).read_text(encoding="utf-8", errors="replace")
    with urllib.request.urlopen(SOURCE_URL, timeout=30) as resp:
        return resp.read().decode("utf-8", errors="replace")


def clamp_u16(value: float) -> int:
    return max(0, min(65535, int(round(value))))


def main() -> None:
    text = load_csv_text(sys.argv[1] if len(sys.argv) > 1 else None)
    reader = csv.DictReader(io.StringIO(text))
    rows: list[tuple] = []
    skipped = 0
    for r in reader:
        slat = float(r.get("slat") or 0.0)
        slon = float(r.get("slon") or 0.0)
        if slat == 0.0 and slon == 0.0:
            skipped += 1
            continue
        elat = float(r.get("elat") or 0.0)
        elon = float(r.get("elon") or 0.0)
        if elat == 0.0 and elon == 0.0:
            elat, elon = slat, slon
        yr = int(r["yr"])
        mo = int(r["mo"])
        dy = int(r["dy"])
        mag = int(r.get("mag") or -9)
        ef = mag if 0 <= mag <= 5 else -1
        st = (r.get("st") or "  ").strip().upper().ljust(2)[:2].encode("ascii", "replace")
        slat_e4 = int(round(slat * 10000.0))
        slon_e4 = int(round(slon * 10000.0))
        elat_e4 = int(round(elat * 10000.0))
        elon_e4 = int(round(elon * 10000.0))
        len_x100 = clamp_u16(float(r.get("len") or 0.0) * 100.0)
        wid_yd = clamp_u16(float(r.get("wid") or 0.0))
        inj = clamp_u16(float(r.get("inj") or 0.0))
        fat = clamp_u16(float(r.get("fat") or 0.0))
        rows.append((ef, yr, mo, dy, slat_e4, slon_e4, st, elat_e4, elon_e4, len_x100, wid_yd, inj, fat))

    rows.sort(key=lambda item: (item[0], item[1], item[2], item[3], item[4], item[5]))

    raw = bytearray(MAGIC)
    for ef, yr, mo, dy, slat_e4, slon_e4, st, elat_e4, elon_e4, len_x100, wid_yd, inj, fat in rows:
        raw.extend(
            RECORD.pack(
                yr,
                mo,
                dy,
                ef,
                st,
                slat_e4,
                slon_e4,
                elat_e4,
                elon_e4,
                len_x100,
                wid_yd,
                inj,
                fat,
            )
        )

    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    compressed = gzip.compress(bytes(raw), compresslevel=9, mtime=0)
    OUT_PATH.write_bytes(compressed)
    print(f"Wrote {len(rows)} tracks (skipped {skipped}) -> {OUT_PATH} ({len(compressed)} bytes gz, {len(raw)} bytes raw)")


if __name__ == "__main__":
    main()
