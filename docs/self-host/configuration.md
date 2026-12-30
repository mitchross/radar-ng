# Configuration reference

The environment variables operators usually set. For Docker Compose, copy
[`deploy/.env.example`](../../deploy/.env.example) to `.env` and edit; on
Kubernetes, edit [`deploy/kubernetes/base/settings.env`](../../deploy/kubernetes/base/settings.env) and
[`worker.env`](../../deploy/kubernetes/base/worker.env) (see [kubernetes.md](kubernetes.md)). Defaults below
are the code defaults unless marked "compose". Each crate README under
`rust/crates/` lists every variable that crate reads.

Set one value. Everything else has a working default:

| Must set | Why |
|---|---|
| `NWS_USER_AGENT` | `api.weather.gov` rejects requests without a real contact in the User-Agent. Use your email. `deploy/up.sh` refuses to start until it's set. |

---

## The basemap download

This is the Protomaps basemap: the vector map (roads, water, city labels) drawn under the radar.
`build.protomaps.com` serves date-stamped daily planet builds (`YYYYMMDD.pmtiles`) with about 6 days of
retention and no `latest` alias. The bootstrap finds the newest build itself. Compose's
`basemap-bootstrap` and the Kubernetes `fetch-basemap` init container run the same script
(`deploy/kubernetes/base/fetch-basemap.sh`). It extracts your `BASEMAP_BBOX` (default CONUS up to zoom 14, ~9 GB) to
a temp file and renames it over `basemap.pmtiles`, which the api serves. A marker file makes re-runs a
no-op until the bbox, the max zoom (or, on Kubernetes, `REFRESH`) changes.

- Leave `BASEMAP_PMTILES_URL` empty. Set it only to pin one build, and expect that pin to 404 within
  about a week.
- Narrow `BASEMAP_BBOX` to shrink the download.

---

## All values

### Ports (host side)
| Var | Default | Notes |
|---|---|---|
| `TILE_SERVER_PORT` | `8080` | Public API / tiles (container `:8080`). |
| `TEMPORAL_PORT` | `7233` | Temporal gRPC. |
| `TEMPORAL_UI_PORT` | `8233` | Temporal Web UI (compose `--profile ui`). |

### Temporal
| Var | Default | Notes |
|---|---|---|
| `TEMPORAL_ADDRESS` | `temporal:7233` (compose) | Point at an external cluster to skip the bundled `temporal` + `temporal-postgres`. |
| `TEMPORAL_NAMESPACE` | `default` | Namespace workers + API use. |
| `WORKER_ROLE` | `legacy` | Activity bundle and task queue: `legacy`, `mrms`, `nowcast`, `hrrr`, `aux`, `alerts`, `open-meteo`, or `all`. `radar worker --role` overrides it. |
| `SEED_SCHEDULES` | `1` for `legacy`/`all`, else `0` | Whether this worker (re)seeds the Temporal Schedules on boot. Exactly one worker should. |
| `SKIP_SCHEDULE_SEED` | `0` | `1` stops the worker from seeding. |
| `USE_ISOLATED_TASK_QUEUES` | `0` | `1` puts each role on its own queue (`radar-ng-<role>`) and seeds Schedules onto them; production uses `1` with five role pools. Deploy every role worker before switching. |
| `TEMPORAL_MAX_CONCURRENT_ACTIVITIES` | `4` (compose `2`) | Concurrent activities per worker. |
| `TEMPORAL_MAX_CONCURRENT_ACTIVITY_TASK_POLLS` | `2` (compose `1`) | Concurrent activity task polls. |
| `TEMPORAL_GRACEFUL_SHUTDOWN_S` | `25` | Drain time for in-flight activities on SIGTERM. |
| `TEMPORAL_METRICS_BIND` | `0.0.0.0:9464` | Worker Prometheus endpoint; `off` disables it. |

### Upstream identification
| Var | Default | Notes |
|---|---|---|
| `NWS_USER_AGENT` | `(radar-ng, you@example.com)` | **Set this.** Real contact required by api.weather.gov. |
| `NWS_ALERTS_URL` | `https://api.weather.gov/alerts/active?status=actual` | Active-alerts feed, polled every 5 min. |
| `TROPICAL_FEED_URL` | `https://www.nhc.noaa.gov/CurrentStorms.json` | NHC tropical cyclone feed, hourly. |

### Basemap
| Var | Default | Notes |
|---|---|---|
| `BASEMAP_PMTILES_URL` | empty (newest build) | Compose bootstrap only. Pins one build; leave empty (see above). |
| `BASEMAP_BBOX` | `-125,24,-66,50` | Compose bootstrap only. `minLon,minLat,maxLon,maxLat`; default = CONUS. |
| `BASEMAP_PMTILES` | `/data/basemap.pmtiles` | api: the archive it serves at `/basemap/tiles/*`. |
| `BASEMAP_TILES_UPSTREAM` | `http://basemap:8081` | api: go-pmtiles server to proxy `/basemap/tiles/*` to when `BASEMAP_PMTILES` does not exist. |
| `BASEMAP_PMTILES_RECHECK_S` | `10` | api: how often the archive's file identity is checked, so a renamed-in replacement is picked up. |

### Web radar
| Var | Default | Notes |
|---|---|---|
| `WEB_ROOT` | unset (image: `/srv/web`) | api: the built web radar. The api serves it on every path no API or static route owns. Empty turns it off. |
| `WEB_ANALYTICS_ORIGIN` | empty (image: the build's `VITE_UMAMI_HOST`) | api: the one third-party origin the page's CSP allows. |

### Frontend basemap provider (bundled vs external)

By default the map renders the bundled
Protomaps basemap served by your own tile server (`/basemap/styles/*` and
`/basemap/tiles/*`, backed by the `basemap-bootstrap` archive above). Forks and upstream users set nothing.

Optionally, the frontend can point at an external MapLibre style URL instead,
for example a self-hosted [VersaTiles](https://versatiles.org) instance shared across
several apps. Then you need not deploy the bundled basemap. These are frontend
build-time vars (`EXPO_PUBLIC_*`, inlined into the app bundle by Expo, same as
the telemetry vars). They are not backend or compose settings. Leave them unset
for bundled mode.

| Var (build-time `EXPO_PUBLIC_*`) | Default | Notes |
|---|---|---|
| `EXPO_PUBLIC_BASEMAP_LIGHT_STYLE_URL` | _(unset → bundled)_ | Absolute MapLibre style URL for the light theme. |
| `EXPO_PUBLIC_BASEMAP_DARK_STYLE_URL` | _(unset → bundled)_ | Absolute MapLibre style URL for the dark theme. |
| `EXPO_PUBLIC_BASEMAP_SATELLITE_STYLE_URL` | _(unset → bundled)_ | Optional. The bundled style uses public-domain USGS imagery that the tile server fetches and serves at `/basemap/imagery`, so the app never contacts a third party. |

Each style resolves independently. Set only light and dark to move the vector
basemap external and keep the bundled satellite. An external style must be
a complete absolute document (its own `sources`/`glyphs`/`sprite`); the app
loads it directly instead of rewriting relative tile paths. The provider serving
it must allow the app's origin via CORS. Example (build the app with):

```bash
EXPO_PUBLIC_BASEMAP_LIGHT_STYLE_URL=https://maps.vanillax.me/styles/light.json \
EXPO_PUBLIC_BASEMAP_DARK_STYLE_URL=https://maps.vanillax.me/styles/dark.json
```

### Ingest / render tunables
| Var | Default | Notes |
|---|---|---|
| `PALETTES` | `classic,muted,vivid` | Palettes are built into the binary (`classic`, `muted`, `vivid`). |
| `BACKLOG_PER_CYCLE` | `3` (compose `2`) | Max MRMS frames back-filled per schedule fire (fires every minute; prod: 1). |
| `STORM_THRESHOLD_DBZ` | `40` | Reflectivity threshold used to form tracked storm cells. |
| `STORM_MIN_PIXELS` | `5` | Minimum connected MRMS pixels in a storm cell. |
| `STORM_MAX_CELLS` | `500` | Strongest storm cells retained per frame. |
| `STORM_MAX_TRACK_SPEED_KMH` | `160` | Association and extrapolation speed ceiling. |
| `STORM_PREFETCH_PADDING_KM` | `12` | Padding around each predicted storm bbox. |
| `STORM_PREFETCH_MAX_DISTANCE_KM` | `500` | Do not prefetch when the nearest storm is farther from the user. |
| `FORECAST_HOURS` | `18` | HRRR forecast hours rendered per model run. |
| `EXTENDED_FORECAST_HOURS` | `48` | Extended sub-hourly HRRR hours. |
| `HRRR_ENABLED_LAYERS` | `radar-hrrr` (compose: all layers) | Comma-separated HRRR layers: `radar-hrrr`, `temperature`, `feels-like`, `dewpoint`, `humidity`, `wind`, `cape`, `precip-type`, `precip-accum`, `cloud`. `feels-like` is the NWS heat index or wind chill. |
| `MRMS_QPE_24H_ENABLED` | `0` (compose: `1`) | Render the `precip-24h` layer: MRMS MultiSensor QPE Pass 1, past 24 hours, in inches, colored with `precip_accum`. Hourly; each file lands about 16 minutes after the hour. Read by the MRMS worker. The `ingest-mrms-qpe-24h` schedule is always seeded; with `0` it lists nothing and its cleanup removes old frames. |
| `MRMS_SEVERE_ENABLED` | `0` (compose: `1`) | Render the three severe-weather layers from MRMS products in the same bucket: `hail-size` (`MESH_Max_60min_00.50`, inches), `rotation-track` (`RotationTrack60min_00.50`, s⁻¹) and `echo-top` (`EchoTop_18_00.50`, kft). 2-minute cadence like reflectivity, 4-hour tile retention, raster tiles only. Read by the MRMS worker. The `ingest-mrms-hail`, `ingest-mrms-rotation` and `ingest-mrms-echo-top` schedules are always seeded; with `0` they list nothing and cleanup removes old frames. |
| `WINTER_ENABLED` | `1` | Render the NOAA NBM winter totals: `snowfall-forecast` (`ASNOW`, inches) and `ice-forecast` (`FICEAC`, inches, shown to 0.01). Each is a running total of the 6-hour amounts from the 00/06/12/18z runs, 12 frames from +6 h to +72 h, 12-hour tile retention, raster tiles only. Reads byte ranges through the `.idx` files, never whole files. Read by the HRRR worker. The `ingest-nbm-snow` schedule (every 30 min) is always seeded; with `0` it does nothing and cleanup removes old frames. The same switch turns on `snow-depth` (SNODAS, inches, one frame a day) and `snowfall-24h` (NOHRSC 24 h analysis, inches), both on hourly schedules with 48-hour retention, and `snow-chance-1`, `snow-chance-4` and `snow-chance-8` (WPC chance of at least 1, 4 or 8 in of snow in the 24 h ending at each frame, percent, a frame every 6 h to about +72 h, hourly schedule, 12-hour retention). |
| `PACKED_TILES` | `1` | Write packed data tile buckets (`docs/reference/packed-tiles.md`) for `radar`, `radar-composite`, `nowcast`, the HRRR layers (not `precip-type`) and the AQM layers. `0` stops new buckets; HRRR and AQM publishes then drop their buckets from the manifest. The PNG pyramids are unchanged. Read by the MRMS, nowcast, HRRR and AQM workers. |
| `PRECIP_TYPE` | `1` | Color `radar` and `radar-composite` by precipitation type (rain, snow, mix) from MRMS PrecipFlag, plus ice from the HRRR `precip-type` grid. The nowcast holds the newest observed types still, and `radar-hrrr` and `radar-gfs` are typed from the model's CRAIN/CSNOW/CFRZR/CICEP flags. Packed buckets become v2 typed codes. `0` gives rain-only frames and v1 buckets. Read by the MRMS and HRRR workers (GFS runs in the HRRR worker); the nowcast follows the MRMS type dump. |
| `PRECIP_FLAG_PREFIX` | `CONUS/PrecipFlag_00.00` | MRMS PrecipFlag product prefix in `noaa-mrms-pds`. |
| `GFS_RADAR_ENABLED` | `1` | Render GFS 0.25° simulated reflectivity at 1 km above ground as `radar-gfs` (North America crop 7°N–72°N, 170°W–50°W, zooms 3–6). Clients play it after the last HRRR frame, to 84 h. One run every 6 h. Raster tiles only (no packed buckets). Read by the hrrr worker. |
| `GFS_WIND_ENABLED` | `1` | Render GFS 0.25° 10-meter wind speed (`wind-gfs`, mph, zooms 3–6) over North America. Clients extend the `wind` timeline past HRRR. Read by the hrrr worker. |
| `GFS_CLOUD_ENABLED` | `1` | Render GFS 0.25° total cloud cover (`cloud-gfs`, %, zooms 3–6) over North America. Clients extend the `cloud` timeline past HRRR. Read by the hrrr worker. |
| `GFS_RADAR_FIRST_HOUR` / `GFS_RADAR_LAST_HOUR` | `24` / `84` | GFS forecast hours rendered. The run is used once its last hour is posted (about 5 h after init). |
| `UV_ENABLED` | `1` | Render the NOAA/CPC UV Index forecast (TUV model on the 12z GFS, from NOMADS) as `uv`. One run a day, posted about 18:30 UTC: about 35 CPU-seconds and 30 MB. Requests are paced to one a second, under the NOMADS limit of 120 a minute. Raster tiles only (no packed buckets). Read by the hrrr worker. |
| `UV_LAST_HOUR` | `96` | Last UV forecast hour rendered (from f01). 96 keeps 72 h ahead until the next run lands. |
| `TEMP_ANOMALY_ENABLED` | `1` | Render `temp-anomaly`: each day's GFS high (max of the four 6-hour `TMAX` records, 06Z to 06Z) minus the 1991-2020 normal high, degrees F, days 1 to 7, one frame a day at 18Z. Lower 48 only. Does nothing until the normals store exists. A run waits until f186 is posted; measured, one run took about 14 s and wrote 0.7 MB of tiles and 1.6 MB of grids. Raster tiles only. Read by the hrrr worker. |
| `NORMALS_BASE_URL` | NCEI archive | Where the aux worker's `ensure-static-data` schedule fetches the nClimGrid normals (`tmax-` and `tmin-1991_2020-daily-normals-v1.0.nc`, 1.2 GB each, read by byte range). Built once into `STATE_DIR/static/normals/` (1,208,473,738 bytes measured, not under `GRID_DIR`); later runs only check the `normals.json` marker. Delete the folder to rebuild. |
| `RADAR_PACKED_RTS_WRITE` | `0` | With `RADAR_TILES_READ_S3=1`, write new packed buckets as per-slot `.rts` objects instead of one `.rtb`. Turn it on only after every API pod and every packed writer runs a release that reads RTS. An existing bucket keeps its format. |

### Nowcast (Lucas-Kanade motion + S-PROG)
| Var | Default | Notes |
|---|---|---|
| `NOWCAST_HORIZON_MIN` | `60` | Minutes of extrapolated nowcast. |
| `NOWCAST_STEP_MIN` | `5` | Minutes between nowcast frames. |
| `NOWCAST_INPUT_FRAMES` | `4` | Recent MRMS frames fed to the motion field; values below 3 are clamped to 3. |
| `NOWCAST_GRID_INPUT_LAYER` | `radar-nowcast-input` | Higher-fidelity grid dedicated to motion estimation. |
| `NOWCAST_MAX_INPUT_GAP_MIN` | `6` | Fail closed when consecutive input frames exceed this cadence. |
| `NOWCAST_ALLOW_PERSISTENCE_FALLBACK` | `0` | Opt-in stationary fallback; disabled so degraded output is not presented as a motion forecast. |
| `NOWCAST_INPUT_STEP_MIN` | `5` | Target spacing (minutes) between the input grids picked from the ~2-min MRMS stream. |
| `NOWCAST_RENDER_WORKERS` | `4` | Threads encoding lead-time pyramids in parallel. |
| `NOWCAST_KICK_ENABLED` | `1` | Each new base-reflectivity science grid triggers the nowcast Schedule (`BUFFER_ONE`) instead of waiting for its 2-min tick. `0` = timer only. |
| `NOWCAST_SCHEDULE_ID` | `nowcast` | Schedule the kick triggers. |
| `NOWCAST_KICK_TIMEOUT_S` | `5` | RPC budget for the kick; a slow Temporal never delays the frame. |
| `NOWCAST_POINT_GRID_RETENTION_RUNS` | `36` | Complete nowcast runs kept on the grids volume (13 grids of ~1.5 MB each); 36 covers scoring the 60-minute lead at a 2-min cadence. |
| `NOWCAST_SKILL_WINDOW_HOURS` | `24` | Rolling window the verified-accuracy summary (`/api/nowcast/skill`) aggregates. |
| `NOWCAST_SKILL_HEADLINE_LEAD_MIN` | `30` | Lead time the app's accuracy headline is taken from. |
| `NOWCAST_SKILL_MIN_RUNS` | `6` | Scored runs needed before the headline is shown at all. |

### Storm watch
| Var | Default | Notes |
|---|---|---|
| `INTENSIFY_DBZ_DELTA` | `10` | dBZ increase over previous frame = "intensifying". |
| `DISSIPATE_DBZ_DELTA` | `10` | dBZ decrease = "dissipating". |
| `HAIL_DBZ_THRESHOLD` | `60` | dBZ at/above which hail is flagged. |
| `PUSH_DISABLED` | `1` | `1` = never touch APNS/FCM (needs key files wired to enable). |

### Lightning (Blitzortung)
| Var | Default | Notes |
|---|---|---|
| `LIGHTNING_RETENTION_MIN` | `15` | Minutes of strikes kept in the rolling buffer. |
| `LIGHTNING_FLUSH_S` | `2.0` | Seconds between buffer flushes to the state dir. |
| `LIGHTNING_WS_ENDPOINTS` | unset | Comma-separated websocket endpoints to prefer over the built-in `wss://ws{1,2,7,8}.blitzortung.org:443/` list (legacy ports stay the last resort). |

### Tile-server API
| Var | Default | Notes |
|---|---|---|
| `LISTEN_ADDR` | `0.0.0.0:8080` (image) | Bind address. |
| `OPEN_METEO_BASE` | `http://open-meteo:8080/v1/forecast` | Forecast upstream; default is the bundled self-hosted Open-Meteo. |
| `MRMS_MAX_AGE_S` | `600` | Radar age (s) past which `/api/health` reports `degraded`. |
| `FORECAST_TTL_S` | `900` | In-process forecast response cache TTL (s); the cluster sets 300. |
| `FORECAST_CACHE_MAX_BYTES` | `67108864` (64 MiB) | Byte budget for cached forecast bodies (replaces `FORECAST_CACHE_MAX_ENTRIES`). |
| `WIND_CACHE_MAX_BYTES` | `33554432` (32 MiB) | Byte budget for cached wind-field bodies (replaces `WIND_CACHE_MAX_ENTRIES`). |
| `NOWCAST_POINT_CACHE_MAX_BYTES` | `16777216` (16 MiB) | Byte budget for cached nowcast point bodies. |
| `NOWCAST_POINT_COLD_CONCURRENCY` | `4` | Uncached nowcast points sampled at once, across all requests. |
| `SNOW_CACHE_MAX_BYTES` | `8388608` (8 MiB) | Byte budget for cached `/api/snow` bodies (15 min per 0.1° cell). |
| `ALERTS_CACHE_MAX_BYTES` | `16777216` (16 MiB) | Byte budget for point-to-zone lookups and direct point alert bodies. |
| `GEOCODE_CACHE_MAX_BYTES` | `8388608` (8 MiB) | Byte budget for each geocode cache (forward, reverse). |
| `NWS_POINTS_URL` | `https://api.weather.gov/points` | NWS point-to-zone lookup used to match zone alerts. |
| `API_RATE_LIMIT_RPS` | `20` | Per-client token refill rate for API routes. |
| `API_RATE_LIMIT_BURST` | `60` | Per-client API token bucket capacity. |
| `DISABLE_WORKFLOW_ROUTES` | `0` | Disable watch/push mutation routes until an identity issuer and signing key are configured. |
| `WORKFLOW_AUTH_SIGNING_KEY` | unset | HMAC key for scoped workflow-route bearer tokens (`WORKFLOW_API_SIGNING_KEY` also accepted). |
| `TEMPORAL_ALERTS_TASK_QUEUE` | `radar-ng-alerts` | Queue the api starts `WatchStormWorkflow` on; compose sets `radar-ng` for the legacy worker. |
| `GEOCODER_URL` / `PHOTON_URL` | unset | Geocoder behind `/api/geocode` and `/api/reverse-geocode`; neither set means 503. |
| `LLM_BASE_URL` / `LLM_MODEL` / `LLM_API_KEY` | unset; model `qwen4-35b-a3b`; key optional | Optional OpenAI-compatible endpoint for `/api/briefing`; unset hides the briefing. |
| `GIBS_WMTS_BASE` | `https://gibs.earthdata.nasa.gov/wmts/epsg3857/nrt` | NASA GIBS WMTS root for the GOES satellite layer (`/tiles/satellite/*` and the manifest `satellite` layer). Empty turns the layer off. |
| `OPEN_METEO_MARINE_BASE` | `https://marine-api.open-meteo.com/v1/marine` | Open-Meteo Marine API base for `/api/marine/{lat}/{lon}` (waves, swell, period, sea surface temperature). |
| `NOAA_COOPS_MDAPI_BASE` | `https://api.tidesandcurrents.noaa.gov/mdapi/prod/webapi` | NOAA CO-OPS station metadata root for `/api/tides/stations` and nearest-station lookup. |
| `NOAA_COOPS_DATA_BASE` | `https://api.tidesandcurrents.noaa.gov/api/prod/datagetter` | NOAA CO-OPS tide prediction endpoint for `/api/tides/{lat}/{lon}` (15-day high/low + hourly curve). |
| `RADAR_ARCHIVE_TILE_BASE` | `https://mesonet.agron.iastate.edu/cache/tile.py/1.0.0` | Public IEM NEXRAD composite archive tile base for `/tiles/archive/radar/*` (up to 365 days). Empty disables it. |
| `IMAGERY_CACHE_DIR` | unset | Optional persistent disk directory for USGS imagery tiles (`/basemap/imagery/*`, issue #375). Survives restarts and serves stale tiles during USGS outages. |
| `IMAGERY_DISK_MAX_BYTES` | `19327352832` (18 GiB) | Byte budget for the persistent imagery disk cache (LRU eviction by last access). |
| `IMAGERY_FRESH_S` | `2592000` (30 days) | Freshness window for cached 200 imagery tiles before revalidating against USGS. |
| `IMAGERY_NOT_FOUND_TTL_S` | `86400` (1 day) | Negative-cache TTL for upstream USGS 404 responses. |
| `IMAGERY_INACTIVE_S` | `31536000` (365 days) | Inactivity expiry for unused imagery tiles on disk. |
| `SATELLITE_CACHE_MAX_BYTES` | `134217728` (128 MiB) | In-process cache for satellite tiles. Count it in the api memory limit. `0` turns the cache off. |
| `ECCC_GEOMET_URL` | `https://geo.weather.gc.ca/geomet` | Environment and Climate Change Canada (ECCC) GeoMet WMS endpoint for `radar-na` (1 km North America composite, zooms 2–9). Empty turns `radar-na` off. |
| `RADAR_NA_ENABLED` | `1` | Enable the `/tiles/radar-na/*` proxy and `radar-na` manifest layer. `0` turns it off. |
| `RADAR_NA_CACHE_MAX_BYTES` | `67108864` (64 MiB) | In-process Moka byte budget shared by cached `radar-na` and `precip-sat` PNG tiles. |
| `PRECIP_SAT_ENABLED` | `1` | Enable the `/tiles/precip-sat/*` proxy and `precip-sat` manifest layer (NASA GIBS IMERG 30-min global precipitation rate, zooms 2–6, via `GIBS_WMTS_BASE`). `0` turns it off. |
| `ECCC_ALERTS_ENABLED` | `1` | Best-effort merge of active ECCC Canadian weather alerts into `/api/alerts` and `/api/alerts/map`. `0` disables ECCC alerts. |
| `ECCC_ALERTS_URL` | `https://api.weather.gc.ca/collections/weather-alerts/items?f=json&limit=2000` | ECCC OGC API Features GeoJSON endpoint polled on each `/api/alerts` feed refresh. |
| `OTLP_UPSTREAM` | unset | OTLP/HTTP collector base (for example `http://otel-collector:4318`). Turns on `POST /api/telemetry/v1/{traces,logs}`, which forwards the app's telemetry there. Unset answers 404. |
| `TELEMETRY_TOKEN` | unset | When set, the relay requires `Authorization: Bearer <token>` (401 otherwise). Build the app with the same value in `EXPO_PUBLIC_TELEMETRY_TOKEN`. It ships inside the app, so treat it as a revocable abuse filter, not a secret. |
| `TELEMETRY_RATE_PER_MIN` / `TELEMETRY_RATE_BURST` | `60` / `20` | Per-client limit for the relay, on top of the API limit. Bodies over 1 MiB answer 413. |

### Performance and tracing

Production mobile builds send timing reports only while using the default API.
Set `EXPO_PUBLIC_PERFORMANCE_ENABLED=0` to disable them.
Production web builds use the same origin and respect Do Not Track and the Usage analytics switch.

The server accepts `POST /api/performance` when `OTLP_UPSTREAM` is set. Otherwise it returns 404.
Clients stop reporting for the session on 404. They pause for one minute after other HTTP errors or network failures.
This rate-limited endpoint accepts up to 24 samples and 4 KiB per batch.
It writes local `client_timing` logs with platform, operation, duration in milliseconds and outcome.
These are untrusted client measurements. The server never forwards these bodies to the collector.

On a first-party request, the client creates a random W3C `traceparent` and reports it with the start time.
The API builds a client span from the fixed fields and links its route and dependency spans under that ID.
Find `radar-ng-web`, `radar-ng-mobile` and `radar-ng-api` in Tempo. Search the API logs by `trace_id`.
A cache span includes time spent filling the cache. Use the nested spans to identify slow upstream calls.
Clients without trace context still report timings. Reports with clocks more than five minutes out can lose their client spans.
The API uses separate process-wide trace budgets for incoming requests and client samples.
Each budget uses `API_RATE_LIMIT_RPS` and `API_RATE_LIMIT_BURST`. Exhaustion skips tracing without rejecting requests.
Batches, tile samples and the export queue have limits. Network loss and shutdown can also leave partial traces.

Set `OTLP_UPSTREAM` on Temporal workers to export `radar-ng-worker` traces.
Each completed activity attempt records execution time and queue wait when the SDK provides scheduling times.
Background jobs have their own traces. The spans exclude activity inputs, outputs and workflow IDs.

The regular API metrics endpoint also exports `radar_ng_http_request_duration_seconds` histograms by method and route template.

The app exports additional SDK spans and logs only when built with `EXPO_PUBLIC_TELEMETRY_ENABLED=1`. It posts
them to its default stack (`EXPO_PUBLIC_RADAR_DEFAULT_URL`) at `/api/telemetry/v1/*`, so the server
needs `OTLP_UPSTREAM` set. If the server sets `TELEMETRY_TOKEN`, put the same value in
`EXPO_PUBLIC_TELEMETRY_TOKEN` in the git-ignored `frontend/.env.local`.

---

See also: [docs/start/getting-started.md](../start/getting-started.md) ·
[self-hosting.md](compose.md) · [tuning.md](tuning.md) (what to change for
faster/cheaper/fresher).

### SPC product source

`SPC_PRODUCTS_BASE` defaults to `https://www.spc.noaa.gov/products`.
The API reads watches, mesoscale discussions and published watch probability text from this root.
Fetching runs on demand, with a 60-second cache and last-good fallback. No worker schedule is required.
