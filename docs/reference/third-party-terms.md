# Third-party terms before store distribution

Research for task 1.6 (finding F-R7) of `docs/archive/tasks/2026-09-23-mobile-audit-and-plan.md`.
**Decision D7 (2026-09-24): option C, self-host.** The user requires every runtime request to go to
their own servers, with no API keys. Satellite moves to self-hosted US/Canada/Mexico public-domain
imagery (plan task S.1); the keyed ArcGIS path (option B) is ruled out.

**Done:** satellite now uses public-domain USGS National Map orthoimagery. The tile server proxies
it at `/basemap/imagery` for the bundled style, and the home cluster caches it at
`maps.vanillax.me/imagery` for release builds. Nothing below is still in use.

## 1. Esri World Imagery (the satellite basemap)

The bundled `satellite` style was served by the tile server (then `backend/basemap/styles/satellite.json`,
since removed; today's style is `rust/assets/basemap/styles/satellite.json`, which uses USGS imagery) and
pointed directly at Esri:

```
https://services.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}
```

There is no API key and no ArcGIS account, and tile requests go straight from the user's device to
Esri. The attribution was `"Tiles © Esri and imagery providers"`; it is now the service's own
`copyrightText`, `Powered by Esri — Esri, Vantor, Earthstar Geographics, and the GIS User
Community`, because the generic text omitted the required provider credits and Esri's licensing
page requires both a "Powered by Esri" mark and the data-source credits.

### What the service says about itself

The ArcGIS item record is authoritative and machine-readable
(`https://www.arcgis.com/sharing/rest/content/items/10df2279f9684e4a9f6a7f08febac2a9?f=json`):

- `licenseInfo`: *"This work is licensed under the Esri Master License Agreement."* It adds that the
  layer **"is not intended to be used to export tiles for offline"**, and points offline use at a
  separate *World Imagery (for Export)* layer.
- `accessInformation`: `Esri, Vantor, Earthstar Geographics, and the GIS User Community`.

So the imagery is licensed under Esri's commercial Master License Agreement, not under an open
licence, and **no published exception** covers a third-party app on a store reading that endpoint
anonymously. Hosting the style JSON yourself changes nothing about the imagery's licence. The
endpoint staying up is not evidence of permission. This is a real, if historically tolerated,
licensing gap, and the risk it carries is a takedown or an App Store complaint rather than a
runtime failure.

On retirement: Esri's published sunsetting applies to World Imagery Prime and Clarity, which
are different services. No retirement date is announced for the standard `World_Imagery/MapServer`
endpoint, but that is not the same as support for new account-free applications, which is
**UNVERIFIED**. Do not apply the Prime/Clarity dates, or the older generic migration deadlines, to
this endpoint.

### The compliant path, if you keep Esri

ArcGIS Location Platform, per its own licensing page
(`https://location.arcgis.com/help/licensing-and-attribution/`):

- *"Use access tokens generated from your ArcGIS Location Platform subscription for all ArcGIS
  location service requests"* and *"Ensure all service calls are authenticated."*
- MapLibre GL JS is explicitly a supported client, so no ArcGIS SDK or runtime licence string is
  needed for the tiles alone.
- Attribute with "Powered by Esri" plus the data-source credits. Esri states you cannot remove
  required attribution while using their resources.
- Metering (`https://developers.arcgis.com/pricing/`, `https://location.arcgis.com/pricing/`):
  **2,000,000 basemap tiles/month free, then $0.15 per 1,000 tiles.** Basemap sessions are metered
  separately (1,000 free/month, then $4.00 per 1,000). Billing counts requests to
  `basemaps-api.arcgis.com` and its siblings.

Practical cost of the change: an API key must ship inside the app, where it can be extracted; a
hosted dependency appears in a project whose whole point is self-hosting; and each operator of a
fork would need their own key. The keyed imagery URL is
`https://ibasemaps-api.arcgis.com/arcgis/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}?token=…`.
Metering is billed to the operator's subscription.

Not verified from a primary source: Esri's retention of tile-request logs, and whether the legacy
`services.arcgisonline.com` endpoint has a published retirement date (see above). The announced
retirements are for different services. Treat both as **UNVERIFIED**.

### Options

| | Change | Residual risk |
| --- | --- | --- |
| **A. Keep the public no-key endpoint** | none | Unlicensed use of commercially licensed imagery in a shipped app; could be throttled or withdrawn without notice. Nothing in the codebase today records that this is a known gamble. |
| **B. Move to the keyed ArcGIS service** | swap the style URL, add a key, add "Powered by Esri" | Compliant, but ships an extractable key, adds metered billing, and contradicts the self-hosted default. Fork operators need their own key. |
| **C. Drop satellite, or self-host imagery** | remove the style, or point it at imagery you host | Lowest legal risk. Public-domain US imagery (USGS/NAIP) can be self-hosted through the existing PMTiles path for the US; global options (e.g. Sentinel-2 cloudless) carry their own attribution terms and lower detail. Costs engineering time. |

A middle path worth noting: keep A as the *shipped default* but make the satellite style opt-in
through the existing `EXPO_PUBLIC_BASEMAP_SATELLITE_STYLE_URL` escape hatch (already documented in
`docs/self-host/configuration.md`), so a build that ships without it has no third-party imagery dependency at
all. That is a scoping decision, not a legal fix, and does not by itself make A compliant.

### Recommendation (second opinion, 2026-09-24)

**D7 → option C.** Operator-hosted NAIP imagery avoids a shared credential and per-operator Esri
billing, and fits a project whose deployment model is already self-hosted. Concretely, the
self-hosting path is shorter than the keyed path, because the delivery machinery exists: the stack
already serves a PMTiles archive for the vector basemap.

What C still needs before it can replace the Esri tiles:

1. A raster archive plus its own route and style document. Today's `/basemap/tiles/*` route
   fronts the vector PMTiles archive (then through Caddy; today `radar api` reads the archive
   itself), but the delivery mechanism is already there: a PMTiles archive on a volume, served over
   HTTP range requests. A second archive and a raster style is an
   extension of that, not a new subsystem.
2. A decision about coverage and depth, because that is where the cost lives:

   | Source | Coverage | Licence | Notes |
   | --- | --- | --- | --- |
   | NAIP (USDA) | US only | Public domain, no attribution | ~0.6–1 m native. Best quality, US-only, and no attribution burden. |
   | Sentinel-2 cloudless / ESA WorldCover style mosaics | Global | Free, attribution required (ESA/Copernicus) | 10 m, so visibly softer at high zoom. The only realistic global option. |

3. A download-and-convert pipeline, and the disk to hold it.

The data volumes are the real reason this was never done. For scale:

- The self-hosted vector basemap is a `pmtiles extract` of a CONUS bounding box up to zoom 14: ~9 GB
  (`deploy/docker-compose.yml`, `docs/self-host/compose.md`).
- NAIP as a program is on the order of 16 PB, and a single CONUS vintage is on the order of
  ~180 TB uncompressed at native resolution (USDA FPAC/NGAC presentation, 2024; BigData Earth
  analysis). That is the wrong number to plan against, though. A weather map does not need 0.6 m
  imagery, and downsampling is exactly what the conversion step does. The useful precedent is the
  ESA WorldCover toolchain, which turns 116 GB of GeoTIFFs into a single PMTiles archive with
  `geotiff2pmtiles` (pure Go, no system dependencies). A CONUS raster basemap downsampled to the
  zooms a radar map actually uses lands in the hundreds of GB, not petabytes.

4. Until that exists, the transitional state is "no satellite in shipped builds", which is a
   user-visible feature removal and needs its own release note.

So the gap is a volume and pipeline problem, not a licensing one for the US, and not an
architectural one for the app.

`World Imagery Prime` and `Clarity` are not alternatives; they are the services Esri is retiring.

## 2. NWS User-Agent

`api.weather.gov` asks for a `User-Agent` that identifies the application and a contact.
`src/lib/api.ts` (`fetchAlerts`) and `targets/watch/WatchAPI.swift` currently send
`radar-ng/2.0 (self-hosted-weather-radar)` with no address. This is a policy request rather than a
licence, it is cheap to satisfy, and it is blocked only on the user supplying an address to use.

## 3. Nominatim

No longer applicable. Task 1.4 replaced reverse geocoding with the platform geocoder, so public
Nominatim is no longer called at all. See `docs/app/privacy.md` §3. The usage-policy problem is gone.

## 4. Related

- `docs/app/privacy.md` §2 lists every destination the app contacts, so this page and that one should
  be updated together.
- `docs/self-host/configuration.md` documents the `EXPO_PUBLIC_BASEMAP_*` overrides.

## Weather data: processed by radar-ng, not an official NWS product

Every weather layer, card and notice below is processed by radar-ng from public NOAA, NWS and ECCC
data. None of it is an official NWS product, and neither NOAA nor ECCC endorses the app.

## NOAA MRMS, HRRR and GFS (winter radar, Nice Day and star maps)

Observed radar and its rain, snow and mix classes come from NOAA
[MRMS](https://registry.opendata.aws/noaa-mrms-pds/) on NOAA Open Data Dissemination. The ice class,
the winter colours on future frames, and the `nice-day` and `stargazing` layers use NOAA
[HRRR](https://registry.opendata.aws/noaa-hrrr-pds/) fields (CRAIN, CSNOW, CFRZR, CICEP, cloud
cover, temperature, wind, humidity, rain). Frames past HRRR use NOAA
[GFS](https://registry.opendata.aws/noaa-gfs-bdp-pds/). All are free and keyless. Credit NOAA, do
not imply NOAA endorses the app, and say the data was modified: we recolour, score and re-grid it.
Clients contact only our server.

## NOAA National Blend of Models (snow and ice totals)

The `snowfall-forecast` and `ice-forecast` layers come from NBM `ASNOW` and `FICEAC` in the
[NOAA NBM bucket](https://registry.opendata.aws/noaa-nbm/) (NOAA Open Data Dissemination). The data is free and keyless.
Credit NOAA, do not imply NOAA endorses the app, and say the data was modified: we sum the 6-hour
amounts into running totals and convert them to inches. The worker reads byte ranges only; clients contact only our server.

## NOAA SNODAS and NOHRSC (snow on the ground, past 24 h snow)

The `snow-depth` layer comes from the daily SNODAS masked tar at
[NSIDC G02158](https://nsidc.org/data/g02158/versions/1). Cite it as: National Operational Hydrologic
Remote Sensing Center. 2004. Snow Data Assimilation System (SNODAS) Data Products at NSIDC, Version 1.
Boulder, Colorado USA. NSIDC: National Snow and Ice Data Center. doi:10.7265/N5TB14TC. The data is free and keyless.

The `snowfall-24h` layer comes from the NWS NOHRSC
[National Snowfall Analysis](https://www.nohrsc.noaa.gov/snowfall/) (`sfav2_CONUS_24h_*_grid184.grb2`),
a public-domain NWS product. We do not use the NOHRSC `collaborators` folder: it states no terms.
For both, credit NOAA, do not imply NOAA endorses the app, and say we converted the values to inches.
Clients contact only our server.

## NOAA WPC Probabilistic Precipitation Portal (snow chance)

The `snow-chance-1`, `snow-chance-4` and `snow-chance-8` layers come from the NWS Weather Prediction
Center [Probabilistic Precipitation Portal](https://www.wpc.ncep.noaa.gov/pwpf/about_ppp_products.php)
files on `ftp-wpc.ncep.noaa.gov` (`prob_precip_portal/co/`, `ndfd_co_pw24ige{1,4,8}p00_*.grib2`). They
are public-domain NWS products, free and keyless. We do not use the legacy `pwpf` files, which end on
or about 2026-11-30. Credit NOAA WPC, do not imply NOAA endorses the app, and say we converted the
stored fractions to percent. Clients contact only our server.

## NOAA NCEI nClimGrid-Daily normals (temp vs normal)

The `temp-anomaly` layer and `GET /api/normals` use the NCEI nClimGrid-Daily 1991-2020 daily normals
([archive](https://www.ncei.noaa.gov/data/oceans/archive/arc0207/0259962/1.1/data/0-data/),
`tmax-` and `tmin-1991_2020-daily-normals-v1.0.nc`). The file headers say "no restrictions". The aux
worker downloads them once into `STATE_DIR/static/normals/` and converts them to int16 tenths of a
degree. The forecast high is the NOAA GFS `TMAX` record. Credit NOAA NCEI, do not imply NOAA endorses
the app, and say the normals are converted. Clients contact only our server.

## SPC watches, discussions and outlooks

Attribute these products to NOAA/NWS Storm Prediction Center. These federal weather products are free and keyless.
See [NWS use policy](https://www.weather.gov/disclaimer) and [SPC GIS sources](https://www.spc.noaa.gov/gis/).

The server reads the official [watch index](https://www.spc.noaa.gov/products/watch/) and
[discussion index](https://www.spc.noaa.gov/products/md/), then their linked HTML products.
Watch probabilities come from the linked `wwpNNNN.txt` products when published.
Coordinates come from the products' `LAT...LON` blocks. Watch outlines are SPC aviation approximations;
WOU defines the official watch counties. Full public text and this distinction appear in both clients.
The NOAA [discussion MapServer](https://mapservices.weather.noaa.gov/vector/rest/services/outlooks/spc_mesoscale_discussion/MapServer/0)
was also checked; its empty state uses a `NoArea` placeholder. Clients contact only our server.

`/api/spc/watches` and `/api/spc/discussions` refresh on demand every 60 seconds, without worker schedules.
Both retain last-good data on failure and remove expired products on every response. `stale` marks fallback data.
Responses use `no-store` so downstream caches cannot serve expired polygons.

## NOAA/NWS SPC historical tornado database (1950–2025)

`GET /api/climate/tornado-tracks` serves the official NOAA/NWS Storm Prediction Center WCM tornado
database ([`1950-2025_actual_tornadoes.csv`](https://www.spc.noaa.gov/wcm/data/1950-2025_actual_tornadoes.csv)),
a public-domain US government dataset, free and keyless. The CSV is packed once at build time by
`rust/scripts/build-tornado-history.py` into `rust/crates/radar-api/assets/tornado-tracks.bin.gz`
and embedded inside `radar-api`; clients contact only our server and no third-party request happens
at runtime. Credit NOAA/NWS Storm Prediction Center and do not imply endorsement.

## astronomy-engine (sun, moon and planet times)

Both clients bundle [`astronomy-engine`](https://github.com/cosinekitty/astronomy) 2.1.19 by Donald
Cross for sunrise, sunset, twilight, moon phase and planet rise and set. It is MIT licensed, pure
JavaScript with no dependencies, and runs on the device with no network call. The MIT licence asks
that the notice ships with the code. The package keeps it in its source header, and this page
repeats it:

```
MIT License

Copyright (c) 2019-2023 Don Cross <cosinekitty@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES
OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

The holiday countdown uses it for the sunset on each date. Sunset tests are pinned to US Naval
Observatory values ([`rstt/oneday`](https://aa.usno.navy.mil/data/api)).

## NCEI climate normals (White Christmas chance)

The White Christmas card uses the NOAA NCEI
[U.S. Climate Normals 1991-2020](https://www.ncei.noaa.gov/products/land-based-station/us-climate-normals),
daily, by station. It is a U.S. Government work in the public domain; credit NOAA NCEI.
`rust/scripts/build-white-christmas.py` reads the
[station archive](https://www.ncei.noaa.gov/data/normals-daily/1991-2020/archive/) once and keeps the
Dec 25 `DLY-SNWD-PCTALL-GE001WI` value: the percent of years with at least 1 inch of snow on the
ground. The NCEI docs say "tenths of percent", but the values are whole percent. Detroit (34.7),
Duluth (92.2) and Minneapolis (73.6) match NOAA's published odds. The server embeds the result, and
clients contact only our server.

## CelesTrak and sgp4 (ISS passes)

The sky card lists visible ISS passes. The aux worker fetches the ISS orbital elements (OMM, CSV)
from [CelesTrak](https://celestrak.org/NORAD/elements/gp.php?CATNR=25544&FORMAT=CSV) once every 6
hours. It follows the [usage policy](https://celestrak.org/usage-policy.php): one request per slot,
a clear User-Agent, no redirects, no retry after a non-200, and only the `.org` host. CelesTrak
states no formal licence, so we credit "Orbital elements: CelesTrak" and never re-serve the raw
file. The server computes the passes, and clients contact only our server.

Passes are computed with the [`sgp4`](https://github.com/neuromorphicsystems/sgp4) crate 2.4.0, pure
Rust, MIT licensed:

```
MIT License

Copyright (c) 2020 International Centre for Neuromorphic Systems

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

The pass test is pinned to Heavens-Above times for Detroit (within one minute).

## ECCC RDPS seeing and transparency (star map)

The star map and the sky card can use Environment and Climate Change Canada's RDPS `SeeingIndex`
and `SkyTransparencyIndex` (0-5, 10 km, North America; see the
[astronomy readme](https://eccc-msc.github.io/open-data/msc-data/nwp_rdps/readme_astro-rdps-datamart-alpha_en/)).
The [End-use licence](https://eccc-msc.github.io/open-data/licence/readme_en/) asks for the line
"Data Source: Environment and Climate Change Canada", so both clients show it in the star map
legend, in the inspector and on the sky card when the server has the fields.

The aux `ingest-star-seeing` product builds each file name from the RDPS run time and asks the
Datamart only for night hours it lacks: two files, about 1.8 MB, per hour. It never lists a directory, sends a
clear User-Agent, follows no redirects and stops at the first 404. The
[usage policy](https://eccc-msc.github.io/open-data/usage-policy/readme_en/) says systematic
retrieval must use the AMQPS service, with `curl`-style HTTPS for ad hoc use only. We have no AMQPS
client yet, so the fetch is off unless `ECCC_SEEING_ENABLED=true`. Without it the star map scores on
cloud, darkness and the moon alone. The server decodes the files (pure Rust: our rotated-grid code
plus the `grib` crate's JPEG 2000 backend), and clients contact only our server.

## Open-Meteo Marine, NOAA CO-OPS Tides, and IEM NEXRAD Archive

All additional forecast, marine, tide, isobar, altitude, and 1-year archive endpoints are proxied
through `radar-api` with no API keys required:

- **Open-Meteo Marine & Multi-Model Forecast (`OPEN_METEO_BASE`, `OPEN_METEO_MARINE_BASE`):**
  Free for non-commercial use under CC-BY 4.0 (or fully self-hosted via the Open-Meteo Docker
  container). Serves 15–16 day forecasts, ECMWF/GFS/ICON/HRRR/NAM model comparisons, upper-air
  pressure levels (`850`/`700`/`500`/`300 hPa`), synoptic `pressure_msl` grids, and wave/swell/SST
  marine forecasts.
- **NOAA CO-OPS Tides & Currents (`NOAA_COOPS_MDAPI_BASE`, `NOAA_COOPS_DATA_BASE`):**
  US Government public domain (no key required). Provides coastal harmonic tide station metadata
  and high/low + hourly MLLW tide predictions.
- **Iowa Environmental Mesonet (IEM) NEXRAD Archive (`RADAR_ARCHIVE_TILE_BASE`):**
  Public university weather data archive (Iowa State University, keyless). Provides historical US
  NEXRAD composite reflectivity tiles for the 1-year radar archive; empty disables the feature.
- **NASA GIBS GOES GeoColor Archive & IMERG Precipitation (`GIBS_WMTS_BASE`):**
  US Government public domain (NASA EOSDIS, keyless). Provides historical GOES-East and GOES-West
  GeoColor satellite tiles for the 1-year satellite archive as well as 30-minute `IMERG_Precipitation_Rate_30min`
  tiles proxied at `/tiles/precip-sat/*` (zooms 2–6) for Mexico, the Caribbean, Canada, and the US.
- **ECCC GeoMet WMS & Weather Alerts API (`ECCC_GEOMET_URL`, `ECCC_ALERTS_URL`):**
  Environment and Climate Change Canada open data (keyless). Provides the 1 km `RADAR_1KM_RRAI`
  North America composite radar WMS tiles proxied at `/tiles/radar-na/*` (zooms 2–9, 6-minute cadence)
  and Canadian active weather alert polygons merged into `/api/alerts` and `/api/alerts/map`. Attribution:
  "Data Source: Environment and Climate Change Canada".
