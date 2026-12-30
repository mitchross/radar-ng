# Nowcast storm-replay evaluation

`radar nowcast-eval` downloads historical MRMS reflectivity windows and scores RadarNG's S-PROG
nowcast against persistence and pure semi-Lagrangian advection across 10 to 90 minute leads.

## Commands

Fetch storms from a JSON catalog:

```sh
radar nowcast-eval fetch \
  --catalog rust/crates/radar-nowcast/testdata/storm_catalog_starter.json \
  --out /tmp/storms \
  --step-min 5
```

Score fetched storms and export aligned grids for an external `pySTEPS` comparison:

```sh
radar nowcast-eval score \
  --data-dir /tmp/storms \
  --out /tmp/nowcast-eval.json \
  --leads 10,20,30,45,60,90 \
  --export-inputs /tmp/pysteps-inputs
```

Add `--split dev` or `--split holdout` to restrict either command.

## Catalog format

Each entry in `cases` sets:

- `id`: lowercase slug (`[a-z0-9-]+`).
- `title`: human-readable label.
- `split`: `dev` or `holdout`. Tune only on `dev`; reserve `holdout` for the final check.
- `start`, `anchor`, `end`: UTC RFC 3339 timestamps with `start < anchor < end`.
- `bbox`: `[lat_min, lon_min, lat_max, lon_max]` in degrees.

## Metrics

Every method (`sprog`, `advection`, `persistence`) sees the exact same four input grids, domain
mask, and target observation grids. The scoreboard reports each `(split, method, lead, threshold)`
at 20, 35, and 45 dBZ:

- Contingency metrics: `POD`, `FAR`, `CSI`, and frequency `bias`.
- Neighborhood Fractions Skill Score (`FSS`) at roughly 10 km and 30 km radii.

## Discipline

- Keep `dev` and `holdout` aggregates separate in every comparison.
- Use `--export-inputs` so external `pySTEPS` runs score the exact same cells and masks.
- Only claim a live forecast improvement after the gain holds on unseen storms and 30 days of live
  scoring.
