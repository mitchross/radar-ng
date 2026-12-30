use crate::{
    artifact::Artifact,
    catalogue::Catalogue,
    feed::Feed,
    health::Health,
    leases::Pool,
    tile::{Limits, Outcome, TileRequest, TileService},
};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use clap::Args;
use object_store::aws::AmazonS3Builder;
use serde_json::json;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Args)]
pub struct TraceArgs {
    #[arg(long, default_value_t = 42.893889)]
    pub lat: f64,
    #[arg(long,default_value_t=-85.544889,allow_hyphen_values=true)]
    pub lon: f64,
    #[arg(long, default_value_t = 9)]
    pub zoom: u8,
    #[arg(long, default_value_t = 134)]
    pub x: u32,
    #[arg(long, default_value_t = 188)]
    pub y: u32,
    /// Palette for the requested tile (classic, muted or vivid).
    #[arg(long, default_value = "classic")]
    pub palette: String,
    /// Render the requested tile from the latest indexed artifact; skip numeric acquisition.
    #[arg(long)]
    pub tile_only: bool,
}

fn required(name: &str) -> Result<String> {
    std::env::var(name).map_err(|_| anyhow::anyhow!("{name} required"))
}

pub async fn run(args: TraceArgs) -> Result<()> {
    ensure!(
        radar_core::env::bool_var("LEVEL2_NUMERIC_ENABLED", false)?,
        "Level II numeric gate disabled"
    );
    ensure!(
        (8..=13).contains(&args.zoom) && args.x < 1u32 << args.zoom && args.y < 1u32 << args.zoom,
        "invalid tile demand"
    );
    finish_demand(tokio::spawn(demand(args)), Duration::from_secs(30)).await?;
    Ok(())
}

async fn finish_demand(
    mut task: tokio::task::JoinHandle<Result<serde_json::Value>>,
    deadline: Duration,
) -> Result<bool> {
    match tokio::time::timeout(deadline, &mut task).await {
        Ok(result) => {
            println!("{}", result??);
            Ok(false)
        }
        Err(_) => {
            println!(
                "{}",
                json!({"status":"fallback","reason":"pending_timeout","permits_retained":true})
            );
            // Drain the owner before the CLI runtime shuts down and cancels permit cleanup.
            task.await??;
            Ok(true)
        }
    }
}

async fn demand(args: TraceArgs) -> Result<serde_json::Value> {
    let start = Instant::now();
    let url = required("LEVEL2_PG_URL")?;
    let schema = std::env::var("LEVEL2_PG_SCHEMA").unwrap_or_else(|_| "level2_numeric".into());
    let mut pool = Pool::connect(&url, &schema).await?;
    pool.initialize().await?;
    let feed = Feed::new()?;
    let mut catalogue = pool.catalogue().await?.unwrap_or(Catalogue::snapshot()?);
    match catalogue.refresh(&feed.http, Utc::now()).await {
        Ok(diff) => {
            if !diff.is_empty() {
                eprintln!("catalogue_diff={}", serde_json::to_string(&diff)?);
            }
            pool.save_catalogue(&catalogue).await?;
        }
        Err(_) => eprintln!("catalogue_refresh_failed_using_last_good=true"),
    }
    let candidates = catalogue.candidates(args.lat, args.lon, &["KGRR".into()])?;
    if candidates.is_empty() {
        return Ok(json!({"status":"fallback","reason":"out_of_range"}));
    }
    let endpoint = required("LEVEL2_S3_ENDPOINT")?;
    let store = AmazonS3Builder::new()
        .with_endpoint(&endpoint)
        .with_allow_http(endpoint.starts_with("http://127.0.0.1:"))
        .with_bucket_name(required("LEVEL2_S3_BUCKET")?)
        .with_region("us-east-1")
        .with_access_key_id(required("LEVEL2_S3_ACCESS_KEY")?)
        .with_secret_access_key(required("LEVEL2_S3_SECRET_KEY")?)
        .build()?;
    let namespace = required("LEVEL2_OBJECT_PREFIX")?;
    let stations: Vec<_> = candidates.iter().map(|s| s.id.clone()).collect();
    let tiles = radar_core::env::bool_var("LEVEL2_TILE_ENABLED", false)?;
    ensure!(tiles || !args.tile_only, "Level II tile gate disabled");
    let store: Arc<dyn object_store::ObjectStore> = Arc::new(store);
    let (numeric, key) = if args.tile_only {
        let station = stations.first().context("no station")?;
        let (_, _, key) = pool.latest(station).await?.context("no indexed artifact")?;
        (json!(null), Some(key))
    } else {
        let outcome = trace_candidates(&mut pool, &feed, &store, &stations, &namespace).await?;
        let key = (outcome["status"] == "numeric_ready")
            .then(|| outcome["commit"].as_str().map(str::to_owned))
            .flatten();
        (outcome, key)
    };
    let tile = match (tiles, key) {
        (true, Some(key)) => render_requested(&url, &schema, store, &key, &args).await?,
        (true, None) => json!({"status":"fallback","reason":"no_artifact"}),
        _ => json!("disabled"),
    };
    Ok(
        json!({"numeric":numeric,"tile":tile,"runtime_ms":start.elapsed().as_millis(),"peak_rss_kib":peak_rss_kib()}),
    )
}

async fn render_requested(
    url: &str,
    schema: &str,
    store: Arc<dyn object_store::ObjectStore>,
    commit_key: &str,
    args: &TraceArgs,
) -> Result<serde_json::Value> {
    let service = TileService::new(
        Pool::connect(url, schema).await?,
        store.clone(),
        Limits::default(),
    )?;
    let (cpu, start) = (cpu_ms(), Instant::now());
    let request = TileRequest {
        commit_key: commit_key.into(),
        palette: args.palette.clone(),
        z: u32::from(args.zoom),
        x: args.x,
        y: args.y,
    };
    Ok(
        match service.render(request, Duration::from_secs(60)).await {
            Outcome::Ready(tile) => {
                let stored = crate::artifact::read_bounded(
                    store.as_ref(),
                    &object_store::path::Path::from(tile.key.as_str()),
                    tile.png.len(),
                )
                .await?;
                ensure!(
                    stored.len() == tile.png.len() && crate::checksum(&stored) == tile.sha256,
                    "tile read-back mismatch"
                );
                json!({"status":"tile_ready","key":tile.key,"source":tile.source,"sha256":tile.sha256,"png_bytes":tile.png.len(),"transparent":tile.transparent,"readback_verified":true,"render_ms":start.elapsed().as_millis(),"cpu_ms":cpu_ms().zip(cpu).map(|(a,b)|a-b),"peak_scratch_bytes":service.peak_scratch_bytes(),"hot_sweep_bytes":service.hot_sweep_bytes(),"peak_rss_kib":peak_rss_kib()})
            }
            Outcome::Fallback(reason) => json!({"status":"fallback","reason":reason}),
        },
    )
}

async fn trace_candidates(
    pool: &mut Pool,
    feed: &Feed,
    store: &dyn object_store::ObjectStore,
    stations: &[String],
    namespace: &str,
) -> Result<serde_json::Value> {
    // The request task retains persistent permits after its caller times out.
    let mut outcome = json!({"status":"fallback","reason":"station_saturated"});
    for station in stations.iter().take(3) {
        if !pool.station(station).await? {
            continue;
        }
        let Some(permit) = pool.decode().await? else {
            pool.release_station(station).await?;
            outcome = json!({"status":"fallback","reason":"decode_saturated"});
            break;
        };
        let result = trace(feed, pool, store, station, namespace).await;
        pool.release_decode(&permit).await?;
        pool.release_station(station).await?;
        outcome = match result {
            Ok(outcome) => outcome,
            Err(_) => {
                json!({"status":"fallback","reason":"artifact_unavailable","health":pool.health(station).await?.report(Utc::now())})
            }
        };
        if outcome["status"] == "numeric_ready" {
            break;
        }
    }
    Ok(outcome)
}

pub(crate) async fn trace(
    feed: &Feed,
    pool: &mut Pool,
    store: &dyn object_store::ObjectStore,
    station: &str,
    namespace: &str,
) -> Result<serde_json::Value> {
    let started = Instant::now();
    let mut health = pool.health(station).await?;
    health.active = true;
    let latest = pool.latest(station).await?;
    let after = latest.as_ref().map(|(end, _, _)| *end);
    let acquisition = acquire(feed, station, &mut health, after).await;
    let mut acquired = match acquisition {
        Ok(acquired) => acquired,
        Err(_) => {
            health.access_failure = Some("source_access_failed".into());
            None
        }
    };
    let now = Utc::now();
    if let Some(a) = &mut acquired {
        a.sweeps.sort_by_key(|s| s.sweep.scan_end);
        a.sweeps.retain(|s| {
            if health.complete_low_sweep(s.sweep.scan_end, now).is_err() {
                health.processing_failure = Some("future_low_sweep".into());
                false
            } else {
                true
            }
        });
        if a.sweeps.is_empty() {
            acquired = None;
        }
    }
    pool.save_health(station, &health).await?;
    let report = health.report(Utc::now());
    if !report.eligible {
        return Ok(
            json!({"status":"fallback","reason":"low_sweep_ineligible","health":report,"clocks":health}),
        );
    }
    let Some(mut acquired) = acquired else {
        if let Some((end, identity, key)) = latest
            && verify_fresh(store, station, end, &identity, &key)
                .await
                .is_ok()
        {
            return Ok(
                json!({"status":"numeric_ready","cached":true,"public_frame_ready":false,"commit":key,"identity":identity,"health":report,"clocks":health}),
            );
        }
        return Ok(
            json!({"status":"fallback","reason":"no_verified_artifact","health":report,"clocks":health}),
        );
    };
    acquired.sweeps.sort_by_key(|s| s.sweep.scan_end);
    let acquired_sweep = acquired.sweeps.pop().context("no complete low sweep")?;
    let sweep = acquired_sweep.sweep;
    ensure_fresh(sweep.scan_end, Utc::now())?;
    let decoded_site = sweep.site.context("missing station geometry")?;
    let catalogue = pool.catalogue().await?.unwrap_or(Catalogue::snapshot()?);
    let site = catalogue
        .sites
        .get(station)
        .context("station absent from catalogue")?;
    ensure!(
        crate::catalogue::distance_m(
            site.lat,
            site.lon,
            f64::from(decoded_site.latitude_deg),
            f64::from(decoded_site.longitude_deg)
        ) <= 1500.0,
        "decoded station geometry disagrees with catalogue"
    );
    let arrived = acquired_sweep.arrived;
    let archive = acquired_sweep
        .sources
        .iter()
        .any(|s| s.bucket == "unidata-nexrad-level2");
    let artifact = Artifact::build(&sweep, acquired_sweep.sources, namespace)?;
    if let Some((end, identity, key)) = latest
        && sweep.scan_end == end
    {
        ensure!(identity == artifact.commit.identity, "timestamp collision");
        verify_fresh(store, station, end, &identity, &key).await?;
        return Ok(
            json!({"status":"numeric_ready","cached":true,"public_frame_ready":false,"commit":key,"identity":identity,"health":report,"clocks":health}),
        );
    }
    pool.reserve_objects(&artifact.commit_key, artifact.bytes()?)
        .await?;
    artifact.publish(store).await?;
    ensure_fresh(sweep.scan_end, Utc::now())?;
    pool.index(
        station,
        sweep.scan_end,
        &artifact.commit.identity,
        &artifact.commit_key,
    )
    .await?;
    let indexed_at = Utc::now();
    crate::metrics::observe(
        "radar_level2_qc_sweep_seconds",
        Duration::from_secs_f64(sweep.qc_seconds),
    );
    let clock = crate::clocks::SweepClock {
        station: station.into(),
        sweep_id: artifact.commit.identity.clone(),
        volume_start: sweep.volume_start,
        scan_start: sweep.scan_start,
        scan_end: sweep.scan_end,
        vcp: sweep.vcp.map(i32::from),
        elevation_number: i32::from(sweep.elevation_number),
        source_kind: if archive { "archive" } else { "live" }.into(),
        source_arrival_at: arrived,
        first_available_at: indexed_at,
        qc_ms: sweep.qc_seconds * 1000.0,
        rays: sweep.rays.len() as i32,
        missing_sectors: sweep.missing_sectors_deg.len() as i32,
        missing_deg: crate::clocks::missing_degrees(&sweep.missing_sectors_deg),
        source_bytes: artifact.commit.sources.iter().map(|s| s.bytes as i64).sum(),
        artifact_bytes: artifact.bytes()?,
        poll_ms: started.elapsed().as_secs_f64() * 1000.0,
    };
    // Clocks are evidence, not part of publication: a write failure never blocks the sweep.
    if let Err(e) = pool.record_clock(&clock).await {
        eprintln!("level2_clock_record_error={e}");
    }
    ensure_fresh(sweep.scan_end, Utc::now())?;
    Ok(
        json!({"status":"numeric_ready","public_frame_ready":false,"qc_ms":clock.qc_ms,"commit":artifact.commit_key,"identity":artifact.commit.identity,"source_bytes":artifact.commit.sources.iter().map(|s|s.bytes).sum::<usize>(),"sources":artifact.commit.sources,"rays":sweep.rays.len(),"scan_end":sweep.scan_end,"objects":artifact.commit.entries.len()+1,"artifact_bytes":artifact.bytes()?,"health":report,"clocks":health}),
    )
}

fn ensure_fresh(end: chrono::DateTime<Utc>, now: chrono::DateTime<Utc>) -> Result<()> {
    let age = now.signed_duration_since(end);
    ensure!(
        age >= chrono::TimeDelta::zero() && age <= chrono::TimeDelta::seconds(600),
        "numeric artifact age ineligible"
    );
    Ok(())
}

async fn verify_fresh(
    store: &dyn object_store::ObjectStore,
    station: &str,
    end: chrono::DateTime<Utc>,
    identity: &str,
    key: &str,
) -> Result<()> {
    let commit = crate::artifact::verify(store, key).await?;
    ensure!(
        commit.station == station && commit.scan_end == end && commit.identity == identity,
        "indexed artifact provenance mismatch"
    );
    ensure_fresh(commit.scan_end, Utc::now())
}

async fn acquire(
    feed: &Feed,
    station: &str,
    health: &mut Health,
    after: Option<chrono::DateTime<Utc>>,
) -> Result<Option<crate::feed::Acquisition>> {
    let now = Utc::now();
    let mut archives = None;
    let mut pending_seed = None;
    let mut volume = match resume_hint(health, now) {
        Some(volume) => volume,
        None => match archive_seed(feed, station).await {
            Ok((candidates, seeded)) => {
                let ahead = stored_hint(health).filter(|_| !archive_is_newer(&candidates, health));
                archives = Some(candidates);
                if let Some(hint) = ahead {
                    // The stored position is past the archive; keep it and use the seed only if it is empty.
                    pending_seed = Some(seeded);
                    hint
                } else {
                    health.volume_hint = Some(seeded);
                    seeded
                }
            }
            Err(e) => stored_hint(health).ok_or(e)?,
        },
    };
    let mut acquired = None;
    for attempt in 0..3 {
        let mut live_had_groups = false;
        match feed.live_groups(station, volume).await {
            Ok(groups) => {
                health.access_failure = None;
                live_had_groups = !groups.is_empty();
                if let Some(newest) = groups
                    .iter()
                    .flatten()
                    .max_by_key(|o| (o.modified, o.key.clone()))
                {
                    health.observe(&newest.key, newest.modified, Utc::now());
                }
                for group in groups {
                    if !group_may_have_newer(&group, after) {
                        continue;
                    }
                    if let Ok(a) = feed.chunks(station, &group, health, after).await {
                        acquired = Some(a);
                        break;
                    }
                }
            }
            Err(_) => health.access_failure = Some("chunk_listing_failed".into()),
        }
        if acquired.is_some() {
            break;
        }
        if let Some(seeded) = pending_seed.take() {
            health.volume_hint = Some(seeded);
            volume = seeded;
            continue;
        }
        // A clean live listing on an eligible station with no newer completed sweep means we are
        // simply between scans; skip reseeding from archive and re-walking the same live groups.
        if live_had_groups
            && health.access_failure.is_none()
            && after.is_some()
            && health.report(Utc::now()).eligible
        {
            return Ok(None);
        }
        if archives.is_none() {
            let (candidates, fresh_volume) = archive_seed(feed, station).await?;
            archives = Some(candidates);
            health.volume_hint = Some(fresh_volume);
            volume = fresh_volume;
            continue;
        }
        let check_now = Utc::now();
        let report = health.report(check_now);
        if report.eligible && after.is_some() {
            return Ok(None);
        }
        // Avoid sleeping while holding a decode permit on clean live listings; the workflow polls
        // every 10 s and other stations can use the permit immediately.
        if !report.eligible && health.access_failure.is_none() && archives.is_some() {
            break;
        }
        if after.is_some() || (live_had_groups && health.access_failure.is_none()) {
            break;
        }
        if attempt < 2 {
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    }
    if acquired.is_none() {
        let archives = match archives {
            Some(candidates) => candidates,
            None => feed.archive_candidates(station, Utc::now()).await?,
        };
        let check_now = Utc::now();
        let eligible = health.report(check_now).eligible;
        for archive in archives {
            if !archive_worth_fetching(archive.modified, check_now, eligible) {
                continue;
            }
            if let Ok(a) = feed.archive(station, &archive, health).await {
                acquired = Some(a);
                break;
            }
        }
    }
    Ok(acquired)
}

/// Clock-skew / arrival margin when skipping live volume groups older than the latest sweep.
const GROUP_SKIP_MARGIN_S: i64 = 30;

fn group_may_have_newer(
    group: &[crate::feed::Object],
    after: Option<chrono::DateTime<Utc>>,
) -> bool {
    let Some(after) = after else {
        return true;
    };
    let cutoff = after - chrono::TimeDelta::seconds(GROUP_SKIP_MARGIN_S);
    group
        .iter()
        .map(|o| o.modified)
        .max()
        .is_some_and(|newest| newest >= cutoff)
}

/// Archive objects older than this cannot satisfy `ensure_fresh` (600 s); skip downloading them
/// when a station is already ineligible so an offline radar does not waste CPU/network each poll.
const ARCHIVE_STALE_S: i64 = 900;

fn archive_worth_fetching(
    archive_modified: chrono::DateTime<Utc>,
    now: chrono::DateTime<Utc>,
    eligible: bool,
) -> bool {
    eligible
        || now.signed_duration_since(archive_modified)
            <= chrono::TimeDelta::seconds(ARCHIVE_STALE_S)
}

/// Newest-chunk age past which the stored volume hint is dropped and the volume reseeded.
const RESUME_STALE_S: i64 = 600;

fn stored_hint(health: &Health) -> Option<u16> {
    health
        .volume_hint
        .or_else(|| {
            health
                .advancing_key
                .as_deref()
                .and_then(|key| key.split('/').nth(1))
                .and_then(|n| n.parse::<u16>().ok())
        })
        .filter(|n| (1..=999).contains(n))
}

/// The live listing only looks three volumes past the hint, so an hours-old hint would walk old chunks.
fn resume_hint(health: &Health, now: chrono::DateTime<Utc>) -> Option<u16> {
    health
        .newest_chunk_modified
        .is_some_and(|t| now - t <= chrono::TimeDelta::seconds(RESUME_STALE_S))
        .then(|| stored_hint(health))
        .flatten()
}

fn archive_is_newer(candidates: &[crate::feed::Object], health: &Health) -> bool {
    candidates
        .first()
        .is_some_and(|o| health.newest_chunk_modified.is_none_or(|t| o.modified > t))
}

async fn archive_seed(feed: &Feed, station: &str) -> Result<(Vec<crate::feed::Object>, u16)> {
    let candidates = feed.archive_candidates(station, Utc::now()).await?;
    let latest = candidates.first().context("no recovery archive")?;
    let header = feed.archive_header(latest).await?;
    let file = nexrad_data::volume::File::new(header);
    let volume = file
        .header()
        .context("bad recovery header")?
        .extension_number()
        .context("missing volume")?
        .parse::<u16>()?;
    ensure!((1..=999).contains(&volume), "invalid circular volume");
    Ok((candidates, volume))
}

/// Process user plus system CPU time from /proc (100 ticks per second on Linux).
fn cpu_ms() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let (user, system): (u64, u64) = (fields.next()?.parse().ok()?, fields.next()?.parse().ok()?);
    Some((user + system) * 10)
}

fn peak_rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find(|line| line.starts_with("VmHWM:"))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_groups_older_than_after_minus_margin_are_skipped() {
        let after = Utc::now();
        let mk = |age_s: i64| crate::feed::Object {
            key: "KGRR/1/20261218-000000-001-S".into(),
            modified: after - chrono::TimeDelta::seconds(age_s),
            size: 100,
        };
        assert!(group_may_have_newer(&[mk(120)], None));
        assert!(!group_may_have_newer(&[], Some(after)));
        assert!(!group_may_have_newer(&[mk(31)], Some(after)));
        assert!(group_may_have_newer(&[mk(30)], Some(after)));
        assert!(group_may_have_newer(&[mk(120), mk(5)], Some(after)));
        assert!(group_may_have_newer(&[mk(-10)], Some(after)));
    }

    #[test]
    fn stale_archives_are_skipped_only_when_station_is_already_ineligible() {
        let now = Utc::now();
        let recent = now - chrono::TimeDelta::seconds(300);
        let stale = now - chrono::TimeDelta::seconds(3600);
        assert!(archive_worth_fetching(recent, now, false));
        assert!(!archive_worth_fetching(stale, now, false));
        assert!(archive_worth_fetching(stale, now, true));
    }

    #[test]
    fn stale_volume_hint_is_reseeded_not_walked() {
        let now = Utc::now();
        let mut health = Health {
            volume_hint: Some(42),
            newest_chunk_modified: Some(now - chrono::TimeDelta::seconds(RESUME_STALE_S)),
            ..Health::default()
        };
        assert_eq!(resume_hint(&health, now), Some(42));
        // A station left idle (or a starved pool) for hours must not resume from its old volume.
        health.newest_chunk_modified = Some(now - chrono::TimeDelta::hours(5));
        assert_eq!(resume_hint(&health, now), None);
        assert_eq!(stored_hint(&health), Some(42));
        health.newest_chunk_modified = None;
        assert_eq!(resume_hint(&health, now), None);
        health.volume_hint = None;
        health.advancing_key = Some("KDTX/7/20261215-075100-001-S".into());
        health.newest_chunk_modified = Some(now);
        assert_eq!(resume_hint(&health, now), Some(7));
    }
    #[tokio::test]
    async fn artifact_age_is_checked_independently_after_readback() -> Result<()> {
        let now = Utc::now();
        let health = Health {
            active: true,
            low_sweep_end: Some(now),
            ..Health::default()
        };
        assert!(health.report(now).eligible);
        let store = object_store::memory::InMemory::new();
        let mut sweep = crate::artifact::tests::test_sweep();
        sweep.scan_end = now - chrono::TimeDelta::seconds(601);
        let artifact = Artifact::build(&sweep, vec![], "level2/stale-test")?;
        artifact.publish(&store).await?;
        assert!(
            verify_fresh(
                &store,
                "KGRR",
                sweep.scan_end,
                &artifact.commit.identity,
                &artifact.commit_key
            )
            .await
            .is_err()
        );
        assert!(ensure_fresh(sweep.scan_end, now).is_err());
        assert!(ensure_fresh(now + chrono::TimeDelta::nanoseconds(1), now).is_err());
        let end = now - chrono::TimeDelta::seconds(600);
        assert!(ensure_fresh(end, now).is_ok());
        assert!(ensure_fresh(end, now + chrono::TimeDelta::nanoseconds(1)).is_err());
        // Publication and read-back may finish after the candidate's eligibility expires.
        sweep.scan_end = now - chrono::TimeDelta::seconds(599);
        let artifact = Artifact::build(&sweep, vec![], "level2/slow-read")?;
        artifact.publish(&store).await?;
        let store = object_store::throttle::ThrottledStore::new(
            store,
            object_store::throttle::ThrottleConfig {
                wait_get_per_call: Duration::from_millis(100),
                ..Default::default()
            },
        );
        ensure_fresh(sweep.scan_end, Utc::now())?;
        assert!(
            verify_fresh(
                &store,
                "KGRR",
                sweep.scan_end,
                &artifact.commit.identity,
                &artifact.commit_key
            )
            .await
            .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn stale_cached_artifact_cannot_use_fresh_failed_publication_health() -> Result<()> {
        let Ok(url) = std::env::var("LEVEL2_TEST_PG") else {
            eprintln!("SKIP: LEVEL2_TEST_PG absent");
            return Ok(());
        };
        let schema = format!("level2_test_{}", uuid::Uuid::new_v4().simple());
        let mut pool = Pool::connect(&url, &schema).await?;
        pool.initialize().await?;
        let store = object_store::memory::InMemory::new();
        let mut sweep = crate::artifact::tests::test_sweep();
        sweep.scan_end = Utc::now() - chrono::TimeDelta::seconds(601);
        let artifact = Artifact::build(&sweep, vec![], "level2/stale-cache")?;
        artifact.publish(&store).await?;
        pool.index(
            "KGRR",
            sweep.scan_end,
            &artifact.commit.identity,
            &artifact.commit_key,
        )
        .await?;
        pool.save_health(
            "KGRR",
            &Health {
                active: true,
                low_sweep_end: Some(Utc::now()),
                ..Health::default()
            },
        )
        .await?;
        let mut feed = Feed::new()?;
        feed.http = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all("http://127.0.0.1:1")?)
            .build()?;
        let result = trace(&feed, &mut pool, &store, "KGRR", "level2/stale-cache").await?;
        assert_eq!(result["status"], "fallback");
        assert_eq!(result["reason"], "no_verified_artifact");
        assert_eq!(result["health"]["eligible"], true);
        Ok(())
    }

    #[tokio::test]
    async fn caller_timeout_drains_actual_owner_and_releases_reservations() -> Result<()> {
        let Ok(url) = std::env::var("LEVEL2_TEST_PG") else {
            eprintln!("SKIP: LEVEL2_TEST_PG absent");
            return Ok(());
        };
        let schema = format!("level2_test_{}", uuid::Uuid::new_v4().simple());
        let mut observer = Pool::connect(&url, &schema).await?;
        observer.initialize().await?;
        let mut owner = Pool::connect(&url, &schema).await?;
        assert!(owner.station("KGRR").await?);
        let permit = owner.decode().await?.unwrap();
        let other = observer.decode().await?.unwrap();
        let (send, recv) = std::sync::mpsc::channel();
        let task = tokio::spawn(async move {
            tokio::task::spawn_blocking(move || recv.recv()).await??;
            owner.release_decode(&permit).await?;
            owner.release_station("KGRR").await?;
            Ok(json!({"status":"numeric_ready"}))
        });
        let supervisor = tokio::spawn(finish_demand(task, Duration::from_millis(1)));
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!supervisor.is_finished());
        assert!(observer.decode().await?.is_none());
        send.send(())?;
        assert!(tokio::time::timeout(Duration::from_secs(2), supervisor).await???);
        let permit = observer
            .decode()
            .await?
            .context("released timeout reservation")?;
        observer.release_decode(&permit).await?;
        observer.release_decode(&other).await?;
        let busy: bool = observer
            .client
            .query_one(
                &format!("SELECT busy FROM {schema}.stations WHERE station='KGRR'"),
                &[],
            )
            .await?
            .get(0);
        assert!(!busy);
        Ok(())
    }

    #[tokio::test]
    async fn stalled_hint_reseeds_from_archive_and_retries_live_first() -> Result<()> {
        use axum::{
            Router,
            extract::{Query, State},
            http::{HeaderMap, StatusCode},
            response::{IntoResponse, Response},
            routing::get,
        };
        use std::sync::{Arc, Mutex};
        #[derive(Clone)]
        struct Server {
            requests: Arc<Mutex<Vec<String>>>,
            volume: Arc<Vec<u8>>,
            live: Arc<std::sync::atomic::AtomicBool>,
        }
        async fn serve(
            State(s): State<Server>,
            headers: HeaderMap,
            Query(q): Query<std::collections::HashMap<String, String>>,
            uri: axum::http::Uri,
        ) -> Response {
            s.requests.lock().unwrap().push(uri.to_string());
            let path = uri.path();
            if path == "/archive" {
                let key = format!("{}KGRR20261109_000000_V06", q["prefix"]);
                return format!("<ListBucketResult><Contents><Key>{key}</Key><LastModified>2026-11-09T00:00:00Z</LastModified><Size>{}</Size></Contents></ListBucketResult>", s.volume.len()).into_response();
            }
            if path.starts_with("/archive/") {
                if !headers.contains_key("range") {
                    assert!(
                        !s.live.load(std::sync::atomic::Ordering::SeqCst),
                        "archive recovery outranked live data"
                    );
                    return s.volume.as_ref().clone().into_response();
                }
                return (
                    StatusCode::PARTIAL_CONTENT,
                    [("content-range", format!("bytes 0-23/{}", s.volume.len()))],
                    s.volume[..24].to_vec(),
                )
                    .into_response();
            }
            if path == "/chunks" {
                if s.live.load(std::sync::atomic::Ordering::SeqCst)
                    && q.get("prefix").is_some_and(|v| v == "KGRR/500/")
                {
                    return format!("<ListBucketResult><Contents><Key>KGRR/500/20261109-000000-001-S</Key><LastModified>2026-11-09T00:00:00Z</LastModified><Size>{}</Size></Contents></ListBucketResult>", s.volume.len()).into_response();
                }
                return "<ListBucketResult/>".into_response();
            }
            s.volume.as_ref().clone().into_response()
        }
        let mut volume = crate::testdata::volume(&crate::testdata::sweep(1, 2, 8));
        volume[9..12].copy_from_slice(b"500");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let live = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(
            axum::serve(
                listener,
                Router::new().fallback(get(serve)).with_state(Server {
                    requests: requests.clone(),
                    volume: Arc::new(volume),
                    live: live.clone(),
                }),
            )
            .into_future(),
        );
        let mut feed = Feed::new()?;
        feed.chunks_base = format!("http://{addr}/chunks");
        feed.archive_base = format!("http://{addr}/archive");
        let mut health = Health {
            active: true,
            volume_hint: Some(100),
            advancing_key: Some("KGRR/100/old".into()),
            newest_chunk_modified: Some(Utc::now()),
            ..Health::default()
        };
        let acquired = acquire(&feed, "KGRR", &mut health, None)
            .await?
            .context("fresh live cut")?;
        assert_eq!(acquired.sweeps.len(), 1);
        assert_eq!(
            acquired.sweeps[0].sources[0].bucket,
            "unidata-nexrad-level2-chunks"
        );
        assert_eq!(health.volume_hint, Some(500));
        {
            let requests = requests.lock().unwrap();
            let old = requests.iter().position(|v| v.contains("100%2F")).unwrap();
            let seed = requests
                .iter()
                .position(|v| v.starts_with("/archive?"))
                .unwrap();
            let fresh = requests.iter().position(|v| v.contains("500%2F")).unwrap();
            assert!(old < seed && seed < fresh);
        }
        // A stale hint behind the archive reseeds before any live listing; one ahead keeps its place first.
        for (seen, hint_first) in [
            ("2026-11-08T00:00:00Z", false),
            ("2026-11-10T00:00:00Z", true),
        ] {
            requests.lock().unwrap().clear();
            let mut stale = Health {
                active: true,
                volume_hint: Some(100),
                newest_chunk_modified: Some(seen.parse()?),
                ..Health::default()
            };
            let acquired = acquire(&feed, "KGRR", &mut stale, None)
                .await?
                .context("stale hint recovers")?;
            assert_eq!(
                acquired.sweeps[0].sources[0].bucket,
                "unidata-nexrad-level2-chunks"
            );
            assert_eq!(stale.volume_hint, Some(500));
            let requests = requests.lock().unwrap();
            let seed = requests
                .iter()
                .position(|v| v.starts_with("/archive?"))
                .unwrap();
            let old = requests.iter().position(|v| v.contains("100%2F"));
            let fresh = requests.iter().position(|v| v.contains("500%2F")).unwrap();
            assert!(seed < fresh);
            assert_eq!(old.is_some_and(|o| seed < o && o < fresh), hint_first);
            assert!(hint_first || old.is_none());
        }
        if let Ok(url) = std::env::var("LEVEL2_TEST_PG") {
            live.store(false, std::sync::atomic::Ordering::SeqCst);
            let schema = format!("level2_test_{}", uuid::Uuid::new_v4().simple());
            let mut pool = Pool::connect(&url, &schema).await?;
            pool.initialize().await?;
            health.low_sweep_end = Some(Utc::now());
            pool.save_health("KGRR", &health).await?;
            let result = trace(
                &feed,
                &mut pool,
                &object_store::memory::InMemory::new(),
                "KGRR",
                "level2/old-archive",
            )
            .await;
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("numeric artifact age")
            );
            assert!(pool.latest("KGRR").await?.is_none());
        }
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn failed_candidate_falls_through_with_three_attempt_limit() -> Result<()> {
        let Ok(url) = std::env::var("LEVEL2_TEST_PG") else {
            eprintln!("SKIP: LEVEL2_TEST_PG absent");
            return Ok(());
        };
        let schema = format!("level2_test_{}", uuid::Uuid::new_v4().simple());
        let mut pool = Pool::connect(&url, &schema).await?;
        pool.initialize().await?;
        let mut feed = Feed::new()?;
        feed.http = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all("http://127.0.0.1:1")?)
            .build()?;
        let stations = ["KGRR", "KDTX", "KLOT", "KAPX"].map(str::to_owned);
        let result = trace_candidates(
            &mut pool,
            &feed,
            &object_store::memory::InMemory::new(),
            &stations,
            "level2/test",
        )
        .await?;
        assert_eq!(result["status"], "fallback");
        assert_eq!(result["health"]["source_unreachable"], true);
        let count: i64 = pool
            .client
            .query_one(&format!("SELECT count(*) FROM {schema}.stations"), &[])
            .await?
            .get(0);
        assert_eq!(count, 3);
        assert!(
            pool.client
                .query_opt(
                    &format!("SELECT station FROM {schema}.stations WHERE station='KAPX'"),
                    &[]
                )
                .await?
                .is_none()
        );
        assert!(pool.decode().await?.is_some());
        Ok(())
    }
    #[tokio::test]
    #[ignore = "requires isolated PostgreSQL/RustFS credentials and anonymous NOAA access"]
    async fn real_kgrr_archive_recovery_when_chunk_access_fails() -> Result<()> {
        let url = required("LEVEL2_TEST_PG")?;
        let schema = format!("level2_test_{}", uuid::Uuid::new_v4().simple());
        let mut pool = Pool::connect(&url, &schema).await?;
        pool.initialize().await?;
        assert!(pool.station("KGRR").await?);
        let permit = pool.decode().await?.context("decode slot")?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .proxy(reqwest::Proxy::custom(|url| {
                (url.host_str() == Some("unidata-nexrad-level2-chunks.s3.amazonaws.com"))
                    .then_some("http://127.0.0.1:1")
            }))
            .build()?;
        let mut feed = Feed::new()?;
        feed.http = http;
        let store = AmazonS3Builder::new()
            .with_endpoint(required("LEVEL2_S3_ENDPOINT")?)
            .with_allow_http(true)
            .with_bucket_name(required("LEVEL2_S3_BUCKET")?)
            .with_region("us-east-1")
            .with_access_key_id(required("LEVEL2_S3_ACCESS_KEY")?)
            .with_secret_access_key(required("LEVEL2_S3_SECRET_KEY")?)
            .build()?;
        let prefix = format!("level2/archive-test-{}", uuid::Uuid::new_v4().simple());
        let start = Instant::now();
        let result = trace(&feed, &mut pool, &store, "KGRR", &prefix).await?;
        pool.release_decode(&permit).await?;
        pool.release_station("KGRR").await?;
        println!(
            "archive_runtime_ms={} peak_rss_kib={:?} result={result}",
            start.elapsed().as_millis(),
            peak_rss_kib()
        );
        assert_eq!(result["status"], "numeric_ready");
        assert_eq!(result["sources"][0]["bucket"], "unidata-nexrad-level2");
        assert_eq!(result["health"]["source_unreachable"], true);
        Ok(())
    }
}
