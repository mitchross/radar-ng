# radar-bench

Measurement binaries for the radar-ng backend, plus `noaa_dump`, which the live-NOAA check uses. None of
them is part of the service.

## Binaries

| Binary | Calls | Input |
|---|---|---|
| `bench_tile` | `radar_tiler::render_frame_palettes` (overview max, zooms 4 to 7, classic/muted/vivid, indexed-rs1) | `mrms_3500x7000_t0.f32`, `lats_3500.f64`, `lons_7000.f64` in `--input-dir` |
| `bench_grib` | `radar_grib::mrms::decode_gz` + `ensure_south_up`, or `decode_message` per message | `*.grib2.gz`, `*.grib2` |
| `bench_storms` | `radar_storms::detect_storms` with tracking, frame B with frame A as `previous` | `mrms_3500x7000_t{0,1}.f32` |
| `bench_nowcast` | `radar_nowcast::estimate_motion` (stride 2), then `forecast` (12 leads, 6 levels, 5 dBZ) | `nowcast_{H}x{W}_t{0..3}.f32` |
| `noaa_dump` | `fetch`: newest MRMS key and object, latest HRRR run with `.idx` and the ranged subset, latest NAQFC run, and a HEAD of a missing key per bucket. `dump`: MRMS decode and south-up flip, every HRRR message decoded and hashed, `.idx` picks for the 13 variables, values, axes and the Lambert mesh | real NOAA files (used by `rust/scripts/live-noaa-check.sh`) |
| `bench_api_server` | `radar_api::serve(Config::from_env())`, for timing the API from outside with a load tool | environment only: `LISTEN_ADDR`, `TILE_DIR`, `STATE_DIR`, `GRID_DIR`, `API_RATE_LIMIT_RPS` |

Common flags: `--warmup`, `--iters`, `--json <file>`. Each run is one process that makes warmup calls, then timed
calls. Input arrays are raw little-endian `f32`/`f64` (numpy `tofile` layout). The synthetic-input
generator and the Python comparison runners were removed with the Python backend. The recorded results
are in `docs/archive/rust-migration/benchmark-results.md`.

```sh
cd rust
cargo build --release -p radar-bench
target/release/bench_tile --input-dir <inputs> --out-root <out> --warmup 1 --iters 5 --json tile.json
```

## Measurement

`src/lib.rs`:

- wall time: `std::time::Instant` around one call;
- CPU: `getrusage(RUSAGE_SELF)` user plus system time, through a single `libc` call (rustix 1.1 does not
  expose it). This is measurement-only `unsafe`;
- memory: `VmRSS` and `VmHWM` from `/proc/self/status`;
- median, p90 (linear interpolation), min and cold-call time.

Inputs are read in 1 MB chunks into the final vector, so peak RSS is the data, not twice the data.

## Notes

- The tile runner removes earlier iteration trees outside the timed loop. Only the last tree stays.
- The storms runner writes a normalized summary (ids, peaks, pixel counts, areas, bboxes, coordinates).
  It does not time that write.
- The nowcast runner writes the forecast with NaN replaced by -9999.
- The GRIB multi-message runner splits the file by the 8-byte GRIB2 total length, because
  `decode_message` decodes one message.

## Compare forecasts on historical radar

Run from `rust/` with a fresh Python 3.13 virtual environment.
The Python tools stay outside the service image.

```sh
python -m pip install numpy eccodes pysteps==1.21.5 matplotlib jsmin jsonschema opencv-python-headless pillow
python -m unittest discover -s scripts -p test_experiments.py
cargo build -p radar-bench --bin bench_nowcast
python scripts/storm_replay.py --cache /tmp/storms --output /tmp/skill.csv 20250516 20250517
```

The [replay script](../../scripts/storm_replay.py) downloads 13 [NOAA MRMS](https://registry.opendata.aws/noaa-mrms-pds/) base reflectivity scans per date.
It caches only the crops and scan keys. Reuse the cache with a new output filename for offline runs.
Each date contributes one window ending at the last scan at or before 20:00 UTC.
Each input and verification scan must fall within 135 seconds of its target.

At the anchor scan, choose the complete 256 × 256 block with the most pixels at or above 35 dBZ.
Use a fixed grid of blocks from the northwest corner. Ignore partial edge blocks.
Only the four input scans determine motion. The median spacing sets the time step.
Compare three forecasts at ten-minute intervals through 90 minutes.

- **RadarNG** runs the Rust S-PROG core with its usual stride of two.
- **Persistence** repeats the anchor image.
- **pySTEPS motion** estimates full-resolution motion with Lucas-Kanade and moves the anchor image without growth or decay.

For each lead, model and threshold, sum hits, misses and false alarms across dates.
Divide hits by their combined total to get the pooled critical success index (CSI).
Empty denominators have no score. Ignore unknown observations. Count missing predictions as dry.

### Development sample

The 50 consecutive dates from 2025-05-16 through 2025-07-04 yielded these pooled scores.

| Lead | Threshold | RadarNG | Persistence | pySTEPS motion |
| --- | --- | --- | --- | --- |
| 10 minutes | 20 dBZ | 0.719 | 0.657 | 0.744 |
| 10 minutes | 35 dBZ | 0.454 | 0.340 | 0.508 |
| 60 minutes | 20 dBZ | 0.471 | 0.335 | 0.439 |
| 60 minutes | 35 dBZ | 0.133 | 0.073 | 0.118 |

These crops favor active weather. They exclude incoming storms outside the crop.
They measure reflectivity on a development sample. Reserve new dates for independent checks.
Do not compare these scores with national results or rain-rate thresholds.

## Test a playback server

Run the [standalone client](../../scripts/play_radar.py) against a trusted test server that implements
the [RainViewer index and tile format](https://www.rainviewer.com/api/weather-maps-api.html).

```sh
python scripts/play_radar.py http://localhost:8080 /tmp/playback.gif --tile 6/16/23
```

The client reads the last 12 past and up to 12 forecast frames for one tile.
It checks time order, rejects redirects and different tile origins, and decodes each 256-pixel PNG.
Inspect the timestamps in the GIF. The byte count includes the index and images, excluding HTTP headers.
The client requires a compatible server. It does not enable routes on the default API.
