# Publishing replay cases

`radar replay publish` turns a finished private import into a public revision the read-only API
([replay-api.md](replay-api.md)) lists. Part of #285.

## What it does

```
radar replay publish --case <id> --revision <private-rev> --warnings <file> --tile-root <dir>
                     [--published-revision <name>]    # default <private-rev>-public
```

1. Refuses anything that is not a finished whole-case import: scope must be `case` (not `pilot`),
   status `tiles_complete`, `public_ready` false, `plan.json` with no `--max-frames` or layer filter.
2. Reviews coverage and fails closed on the first mismatch: every planned frame has its full tile
   footprint (each tile a non-empty PNG, bound to its frame marker), `coverage.json` gaps and
   `selection-gaps.json` are recomputed from the object list and must match, every listed archive
   object was imported (except recorded exclusions), and `manifest.json` matches the verified frames.
3. Validates the warnings file against the case (`radar_alerts::replay::validate_file`, #282).
4. Builds a new revision in `.staging-<name>` (tiles copied, warnings added, `public_ready`,
   `coverage_reviewed` and `warnings.status: complete` set), verifies the copy, then renames it into place once.
5. The private revision is never touched. Re-running with the same inputs changes nothing and reports
   `"created": false`. Re-running with a different warnings file refuses: published revisions are immutable.

The copy doubles disk for a case. Cases are small (see below), so this is cheap.

## Undecodable archive objects

NOAA's archive can hold an object that downloads but does not decode. Rolling Fork has one:
`MergedBaseReflectivityQC_00.50_20230324-231159` is truncated (GRIB2 parse error). The importer
now supports leaving it out explicitly:

```
radar replay check --case <id> --decode      # downloads and decodes every object; lists "unusable"
radar replay import ... --exclude-object <key>   # repeat per key
```

An excluded key must download and fail to decode (a good object is refused). It is recorded in
`plan.json` and `coverage.json` (`excluded`, with reason and sha256), becomes an honest gap, and shows
in the publish review. `radar replay check` without `--decode` is unchanged.

## Measurements (full local import, optimized build, `--verify-crop`)

30-core host, 98 GiB RAM, local Longhorn volume. Both cases, whole window, no `--max-frames`.

| Step | Greenfield 2024 | Rolling Fork 2023 |
| --- | --- | --- |
| Import wall time | 19.8 min (1187 s) | 31.2 min (1873 s) |
| Import peak RSS | 2.42 GiB | 2.39 GiB |
| Frames | 453 | 602 (+1 excluded object) |
| Tiles verified at the crop boundary | 7,701 | 9,632 |
| Warning import | 7.4 s, 123 versions | 5.9 s, 110 versions |
| Publish wall time / RSS | 60.8 s / 0.02 GiB | 73.9 s / 0.02 GiB |
| Revision size, apparent | 36.7 MB | 45.6 MB |
| Revision size, allocated | 79.2 MB | 103.7 MB |
| Files / inodes per revision | 8,162 / 13,612 | 10,242 / 18,082 |

Whole tree after both publishes (private + public copies of both cases): 349 MB, 36,935 files.
`radar replay check --decode` for Rolling Fork took 17 min and 2.3 GiB peak.

Per-layer frames and gaps (from the publish review):

- Greenfield: radar 90, radar-composite 90 (1 selection gap), hail-size 90 (1 coverage gap),
  rotation-track 90 (1), echo-top 90 (1 selection gap), precip-24h 3 (1 coverage gap).
- Rolling Fork: radar 119 (2 coverage gaps: one missing, one excluded), radar-composite 120
  (1 coverage, 1 selection), hail-size 120 (1), rotation-track 120 (1), echo-top 119 (1 coverage, 1 selection), precip-24h 4.

Local check: `radar api` on that tree lists both cases at `/api/replays`; each manifest and
warnings file returns 200 and a sampled tile returns `image/png`.

## Operator runbook (in cluster)

Since RFC #389 there is no tile PVC. With `RADAR_TILES_READ_S3=1` the import and the private revision
live on local scratch disk, and `publish` uploads the public revision to the object store under
`<RADAR_S3_PREFIX>/replays/<case>/<revision>/`. It then writes the marker
`<RADAR_S3_PREFIX>/replays/published/<case>/<revision>.json` last. The API lists markers and reads
everything from the bucket. Without S3 (compose, forks) everything stays under `$TILE_DIR/replays`
as before.

Run in order, as one Job with:

- the `ghcr.io/mitchross/radar-ng-tile-server` image (it contains the `radar` binary), pinned by digest;
- an `emptyDir` (about 4 GiB) at `/data/tiles` for staging, the private revisions and the warnings files;
- the tile-server's S3 env: `RADAR_S3_ENDPOINT`, `RADAR_S3_BUCKET`, `RADAR_S3_PREFIX`,
  `RADAR_S3_ACCESS_KEY_ID`, `RADAR_S3_SECRET_ACCESS_KEY` (from the same secret), and `RADAR_TILES_READ_S3=1`;
- uid and gid 1000, outbound HTTPS to `noaa-mrms-pds.s3.amazonaws.com` and `mesonet.agron.iastate.edu`;
- about 3 GiB memory and a CPU limit.

The scratch disk is lost when the pod goes. A failed step re-runs inside the same pod through
`retry`, which resumes. If the pod itself restarts, the import starts over; nothing is published until
`publish` finishes. Run it as a plain Job, not an Argo hook, because a hook times out after 30 minutes.
A publish whose upload stopped part-way re-uploads on the next run, because the marker is written only
after every object is listed at its local size.

The quota (10 GiB) counts the bytes under `replays/` in the bucket. On scratch disk the importer
needs only enough free space for the next frame; there is no live headroom to protect.

Run one replay Job at a time. The local lock does not reach across pods, and two publishers of the
same revision could overwrite each other's objects before either writes its marker.

The image is distroless plus a few busybox links: `sh`, `wget`, `ls`, `cat`, `find`, `test`, `touch`,
`sleep`. There is no `curl`, and `mkdir`, `df` and `rm` are not on the `PATH`; call them as
`busybox <applet>`. Checked on the v2.0.43 tile-server pod.

```
set -e
export TILE_DIR=/data/tiles          # the emptyDir
W=/data/tiles/work; busybox mkdir -p $W
# An archive download that drops mid-import stops the import; the same command resumes it.
retry() { for n in 1 2 3; do "$@" && return 0; echo "attempt $n failed: $*"; sleep 30; done; return 1; }

# 1. Greenfield
retry radar replay import --case greenfield-2024 --revision full-1 --verify-crop
retry radar import-replay-warnings greenfield-2024 $W/greenfield-2024.geojson
retry radar replay publish --case greenfield-2024 --revision full-1 --warnings $W/greenfield-2024.geojson

# 2. Rolling Fork (skip the one truncated object)
retry radar replay import --case rolling-fork-2023 --revision full-1 --verify-crop \
  --exclude-object CONUS/MergedBaseReflectivityQC_00.50/20230324/MRMS_MergedBaseReflectivityQC_00.50_20230324-231159.grib2.gz
retry radar import-replay-warnings rolling-fork-2023 $W/rolling-fork-2023.geojson
retry radar replay publish --case rolling-fork-2023 --revision full-1 --warnings $W/rolling-fork-2023.geojson

# 3. Check
wget -qO- http://tile-server.radar-ng.svc:8080/api/replays
```

Import and publish print JSON reports (frames, per-layer gaps, warnings checksum, allocated bytes).
Keep the Job logs; they are the evidence for [replay-acceptance.md](replay-acceptance.md). Per-object
archive checksums stay in each revision's `progress.json` and `coverage.json`.

On the 30-core host the imports took about 20 and 31 minutes. On a 6-core pod (2026-11-16) each took
about 40 minutes, and an archive download dropped mid-import three times in five import runs.
Running the same command again resumed each time, which is what `retry` does. Publish takes about a
minute per case, plus the upload. Needs ~2.5 GiB RAM. If an import fails midway, see replay-importer.md
for resume and cleanup of `.staging-full-1`.
If the archive has since changed, `radar replay check --case <id> --decode` shows which objects
fail to decode before you start.

Every step is safe to re-run. If a publish says "immutable", the public revision already holds
different warnings; pick a new `--published-revision` (for example `full-1-public-2`).

### Rollback

With S3: delete the marker `<RADAR_S3_PREFIX>/replays/published/<case>/full-1-public.json`. The case
leaves the catalogue on the next request; delete `<RADAR_S3_PREFIX>/replays/<case>/full-1-public/` to
reclaim space. Tile URLs already handed out stay servable for up to 10 s (readiness cache).

On disk: delete the public revision directory. The case leaves the catalogue within about 10 s;
nothing else changes. The tile-server mounts the volume read-only, so run this from a one-off Job
built like the import Job (same image, volume, node and uid), with the command:

```
busybox rm -rf /data/tiles/replays/<case>/full-1-public
```

The private `full-1` revision stays, so publishing again needs no re-import. To reclaim space,
delete `full-1` as well, but only after the public revision is gone or no longer needed.
