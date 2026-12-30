# RainViewer-compatible API

`radar-api` serves RadarNG's existing MRMS past radar, S-PROG nowcast, and satellite frames in the
RainViewer `weather-maps.json` format.

## Endpoints

| Route | Purpose |
| --- | --- |
| `GET /public/weather-maps.json` | Lists `radar.past`, `radar.nowcast`, and `satellite.infrared` frames from the cached manifest. Supports `ETag` and `If-None-Match` (`304 Not Modified`). |
| `GET /v2/radar/past/{ts}/{size}/{z}/{x}/{y}/{color}/{options}` | Serves one MRMS radar tile from `TILE_DIR` or S3. |
| `GET /v2/radar/nowcast/{anchor}/{ts}/{size}/{z}/{x}/{y}/{color}/{options}` | Serves one nowcast tile from the matching run anchor. |
| `GET /v2/satellite/infrared/{ts}/{size}/{z}/{x}/{y}/{color}/{options}` | Serves one GOES satellite tile when GIBS is enabled. |

`{size}` accepts `256` or `512`. RadarNG renders 256x256 PNG tiles and sends `X-RadarNG-Tile-Size: 256`.
`{options}` must be `0_0.png`, `0_1.png`, `1_0.png`, or `1_1.png`.

## Color mapping

`{color}` accepts integers `0` through `8`.

| RainViewer ID | RadarNG palette |
| --- | --- |
| `1`, `5` | `muted` |
| `3`, `7`, `8` | `vivid` |
| `0`, `2`, `4`, `6` | `classic` |

If a frame does not have the mapped palette, the route falls back to `classic`.

## Empty tiles and errors

- Missing tiles inside a complete pyramid return HTTP `200` with a valid 256x256 transparent RGBA PNG.
- `/tiles/*` keeps its existing HTTP `204` behavior for empty tiles.
- Invalid tile parameters return HTTP `400`.
- Unknown or expired timestamps return HTTP `404`.

## Configuration and metrics

- Set `RAINVIEWER_PUBLIC_HOST` (for example `https://radar.example.com`) to pin the `host` field in
  `/public/weather-maps.json`. When unset, the server derives it from `X-Forwarded-Proto` and
  `X-Forwarded-Host` (or `Host`).
- Track usage and bandwidth on `/api/metrics` with:
  - `radar_ng_rainviewer_requests_total`
  - `radar_ng_rainviewer_tile_bytes_total`

## Test with an external client

1. Point the client's RainViewer metadata URL at `https://<your-host>/public/weather-maps.json`.
2. Confirm `radar.past` and `radar.nowcast` frames load in chronological order.
3. Scrub across empty ocean tiles and confirm no console errors or broken images appear.
4. Check `/api/metrics` before and after playback to measure bytes per user session.
