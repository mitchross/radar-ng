# Level II freshness and regional mosaic

Follow-on work to `#293` (the 30-day shadow pilot).

## Verified lag finding

On a 29-valid-day pilot report over five enabled stations:

- NOAA `source_lag` p50 was `1.7 s` (p95 `7.5 s`).
- Internal `processing` lag p50 was `121.9 s` (`129.6 s` on the newest valid day).
- `scan_end_to_edge_display` p50 was `146.2 s`.

Two code paths added unnecessary delay:

1. `Feed::chunks` stopped on the first completed low sweep newer than `after`, missing later
   completed low sweeps in the same live volume (SAILS/MRLE).
2. `Poller::poll` returned `decode_saturated` immediately with no wait, and `tracer::acquire` slept
   10 s while holding a decode permit on clean live listings.

## Fixes

- `Feed::chunks` now decodes all already-published chunks in a live volume group and pairs each
  completed low sweep (`AcquiredSweep`) with its own `source_arrival_at` and source list. If a later
  chunk fails after one valid sweep is decoded, the completed sweeps are still returned.
- `Poller::from_env` reads `LEVEL2_DECODE_WAIT_MS` (default `15000`, max `60000`). `Poller::new`
  keeps `0` so the pool harness stays fast.
- `tracer::acquire` releases the decode permit immediately on clean live listings instead of
  sleeping 10 s inside the loop.

## Regional mosaic prototype

Composite 10 to 15 nearby stations onto one lat/lon grid and measure overlap, seam differences, and
age:

```sh
radar level2-mosaic \
  --lat 42.893889 \
  --lon -85.544889 \
  --count 12 \
  --mode max \
  --res-km 2.0 \
  --out /tmp/level2-mosaic \
  --compare-mrms
```

Outputs:

- `mosaic.png`: classic-palette reflectivity preview.
- `mosaic-report.json`: coverage, overlap fraction, seam MAE/p95 in dBZ, per-station scan ages, and
  optional MRMS age savings plus CSI/POD/FAR/bias at 20 and 35 dBZ.
