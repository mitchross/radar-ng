use crate::{
    COMPRESSED_LIMIT,
    decode::{Decoder, Sweep},
    health::Health,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::time::Duration;

pub const CHUNKS: &str = "https://unidata-nexrad-level2-chunks.s3.amazonaws.com";
pub const ARCHIVE: &str = "https://unidata-nexrad-level2.s3.amazonaws.com";
const LIST_LIMIT: usize = 1024 * 1024;
/// Consecutive validated live chunks fetched concurrently per decode step.
const CHUNK_FETCH_BATCH: usize = 4;
/// Test-only NOAA delay drill: hide source objects newer than this many seconds. Unset or 0 is off.
pub const FEED_DELAY_ENV: &str = "LEVEL2_TEST_FEED_DELAY_S";
const FEED_DELAY_MAX_S: i64 = 3600;

pub async fn bounded_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    ensure!(
        response.content_length().is_none_or(|n| n <= limit as u64),
        "HTTP content length limit"
    );
    let mut bytes = vec![];
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes
                .len()
                .checked_add(chunk.len())
                .is_some_and(|n| n <= limit),
            "HTTP streaming byte limit"
        );
        bytes.try_reserve_exact(chunk.len())?;
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[derive(Debug, Clone, Deserialize)]
pub struct Object {
    #[serde(rename = "Key")]
    pub key: String,
    #[serde(rename = "LastModified")]
    pub modified: DateTime<Utc>,
    #[serde(rename = "Size")]
    pub size: usize,
}
#[derive(Deserialize)]
struct Page {
    #[serde(rename = "Contents", default)]
    contents: Vec<Object>,
    #[serde(rename = "IsTruncated", default)]
    truncated: bool,
    #[serde(rename = "NextContinuationToken")]
    next: Option<String>,
}

#[derive(Clone)]
pub struct Feed {
    pub http: reqwest::Client,
    pub(crate) chunks_base: String,
    pub(crate) archive_base: String,
    /// Injected source delay (drills only); objects modified within it are treated as unpublished.
    pub delay: chrono::TimeDelta,
}

/// Reads the test-only feed delay. Off unless set to a positive number of seconds.
pub fn feed_delay_from_env() -> Result<chrono::TimeDelta> {
    let s = radar_core::env::int_var(FEED_DELAY_ENV, 0, 0, FEED_DELAY_MAX_S)?;
    if s > 0 {
        eprintln!(
            "level2_test_feed_delay_s={s} (test drill: NOAA objects newer than this are hidden)"
        );
    }
    crate::metrics::gauge("radar_level2_test_feed_delay_seconds", s as f64);
    Ok(chrono::TimeDelta::seconds(s))
}

impl Feed {
    pub fn new() -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            chunks_base: CHUNKS.into(),
            archive_base: ARCHIVE.into(),
            delay: feed_delay_from_env()?,
        })
    }

    /// Overrides the injected delay, for drills and tests.
    pub fn with_delay(mut self, delay: chrono::TimeDelta) -> Self {
        self.delay = delay;
        self
    }
    pub async fn list(&self, base: &str, prefix: &str) -> Result<Vec<Object>> {
        let mut token = None;
        let mut all = vec![];
        for _ in 0..4 {
            let mut request = self.http.get(base).query(&[
                ("list-type", "2"),
                ("prefix", prefix),
                ("max-keys", "1000"),
            ]);
            if let Some(t) = &token {
                request = request.query(&[("continuation-token", t)]);
            }
            let response = request.send().await?.error_for_status()?;
            let bytes = bounded_body(response, LIST_LIMIT).await?;
            let page: Page = quick_xml::de::from_reader(bytes.as_slice())?;
            ensure!(page.contents.len() <= 1000, "listing object count limit");
            ensure!(
                page.contents
                    .iter()
                    .all(|o| o.key.starts_with(prefix) && o.key.len() < 256),
                "invalid source listing"
            );
            let visible = Utc::now() - self.delay;
            all.extend(
                page.contents
                    .into_iter()
                    .filter(|o| self.delay.is_zero() || o.modified <= visible),
            );
            if !page.truncated {
                return Ok(all);
            }
            let next = page.next.context("missing listing token")?;
            ensure!(token.as_ref() != Some(&next), "repeated listing token");
            token = Some(next);
        }
        anyhow::bail!("listing page limit")
    }
    pub async fn get(&self, base: &str, object: &Object) -> Result<Vec<u8>> {
        ensure!(object.size <= COMPRESSED_LIMIT, "source object byte limit");
        let bytes = bounded_body(
            self.http
                .get(format!("{base}/{}", object.key))
                .send()
                .await?
                .error_for_status()?,
            object.size,
        )
        .await?;
        ensure!(bytes.len() == object.size, "source size changed");
        Ok(bytes)
    }
    pub async fn archive_candidates(
        &self,
        station: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<Object>> {
        let mut objects = vec![];
        for day in [
            now.date_naive(),
            now.date_naive().pred_opt().context("date underflow")?,
        ] {
            let prefix = format!("{}/{station}/", day.format("%Y/%m/%d"));
            objects.extend(
                self.list(&self.archive_base, &prefix)
                    .await?
                    .into_iter()
                    .filter(|o| o.key.ends_with("_V06") || o.key.ends_with("_V08")),
            );
        }
        objects.sort_by(|a, b| b.key.cmp(&a.key));
        objects.truncate(2);
        Ok(objects)
    }
    pub async fn archive_header(&self, object: &Object) -> Result<Vec<u8>> {
        let resp = self
            .http
            .get(format!("{}/{}", self.archive_base, object.key))
            .header("Range", "bytes=0-23")
            .send()
            .await?;
        ensure!(
            resp.status() == reqwest::StatusCode::PARTIAL_CONTENT,
            "archive ignored range"
        );
        ensure!(
            resp.headers()
                .get("content-range")
                .and_then(|s| s.to_str().ok())
                .is_some_and(|s| s.starts_with("bytes 0-23/")),
            "archive wrong range"
        );
        let b = bounded_body(resp, 24).await?;
        ensure!(b.len() == 24, "short archive header");
        Ok(b)
    }
    pub async fn live_groups(&self, station: &str, volume: u16) -> Result<Vec<Vec<Object>>> {
        let mut groups = std::collections::BTreeMap::<String, Vec<Object>>::new();
        for offset in 0..3 {
            let number = (volume - 1 + offset) % 999 + 1;
            for o in self
                .list(&self.chunks_base, &format!("{station}/{number}/"))
                .await?
            {
                if let Some((stamp, _, _)) = chunk_identity(&o.key) {
                    groups.entry(stamp).or_default().push(o);
                }
            }
        }
        let mut result: Vec<_> = groups
            .into_iter()
            .rev()
            .take(3)
            .map(|(_, mut group)| {
                group.sort_by(|a, b| a.key.cmp(&b.key));
                group
            })
            .collect();
        result.retain(|group| {
            chunk_identity(&group[0].key).is_some_and(|(_, seq, kind)| seq == 1 && kind == 'S')
        });
        Ok(result)
    }
}

pub fn chunk_identity(key: &str) -> Option<(String, u16, char)> {
    let name = key.rsplit('/').next()?;
    let mut parts = name.split('-');
    let date = parts.next()?;
    let time = parts.next()?;
    let seq = parts.next()?;
    let kind = parts.next()?;
    if date.len() != 8
        || time.len() != 6
        || seq.len() != 3
        || !["S", "I", "E"].contains(&kind)
        || parts.next().is_some()
    {
        return None;
    }
    if !date
        .bytes()
        .chain(time.bytes())
        .chain(seq.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((
        format!("{date}-{time}"),
        seq.parse().ok()?,
        kind.chars().next()?,
    ))
}

/// One completed lowest sweep paired with the exact arrival timestamp and sources that built it.
pub struct AcquiredSweep {
    pub sweep: Sweep,
    /// Newest source `LastModified` among the objects read up through completing this sweep.
    pub arrived: Option<DateTime<Utc>>,
    /// Exact provenance sources read up through completing this sweep.
    pub sources: Vec<Source>,
}

pub struct Acquisition {
    pub sweeps: Vec<AcquiredSweep>,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Source {
    pub bucket: String,
    pub key: String,
    pub sha256: String,
    pub bytes: usize,
}

impl Feed {
    pub async fn chunks(
        &self,
        station: &str,
        group: &[Object],
        health: &mut Health,
        after: Option<DateTime<Utc>>,
    ) -> Result<Acquisition> {
        let mut decoder = Decoder::new(station);
        let mut sweeps = vec![];
        let mut sources = vec![];
        let mut total = 0usize;
        let mut arrived: Option<DateTime<Utc>> = None;
        let stamp = chunk_identity(&group.first().context("empty chunks")?.key)
            .context("bad chunk")?
            .0;
        let mut index = 0;
        'outer: while index < group.len() {
            let mut batch = Vec::with_capacity(CHUNK_FETCH_BATCH);
            let mut planned_total = total;
            for (offset, object) in group[index..].iter().enumerate().take(CHUNK_FETCH_BATCH) {
                let i = index + offset;
                let valid = chunk_identity(&object.key)
                    .context("bad chunk key")
                    .and_then(|(identity, seq, kind)| {
                        ensure!(
                            identity == stamp
                                && usize::from(seq) == i + 1
                                && ((i == 0) == (kind == 'S')),
                            "chunk sequence gap"
                        );
                        let next_total = planned_total
                            .checked_add(object.size)
                            .context("chunk volume byte limit")?;
                        ensure!(next_total <= COMPRESSED_LIMIT, "chunk volume byte limit");
                        Ok(next_total)
                    });
                match valid {
                    Ok(next_total) => {
                        planned_total = next_total;
                        batch.push(object);
                    }
                    Err(e) if batch.is_empty() => return Err(e),
                    // Stop batching before an invalid entry so earlier chunks still decode first.
                    Err(_) => break,
                }
            }
            let fetches = futures_util::future::join_all(
                batch
                    .iter()
                    .map(|object| self.get(&self.chunks_base, object)),
            )
            .await;
            let batch_len = batch.len();
            for (object, fetched) in batch.into_iter().zip(fetches) {
                let bytes = match fetched {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        if !sweeps.is_empty() {
                            break 'outer;
                        }
                        health.access_failure = Some("chunk_get_failed".into());
                        return Err(e);
                    }
                };
                total += object.size;
                health.observe(&object.key, object.modified, Utc::now());
                arrived = arrived.max(Some(object.modified));
                sources.push(Source {
                    bucket: "unidata-nexrad-level2-chunks".into(),
                    key: object.key.clone(),
                    sha256: crate::checksum(&bytes),
                    bytes: bytes.len(),
                });
                let result = tokio::task::spawn_blocking(move || {
                    let started = std::time::Instant::now();
                    let completed = decoder.push(&bytes)?;
                    crate::metrics::observe("radar_level2_decode_seconds", started.elapsed());
                    Ok::<_, anyhow::Error>((decoder, completed))
                })
                .await?;
                let (next, completed) = match result {
                    Ok(result) => result,
                    Err(error) => {
                        if !sweeps.is_empty() {
                            break 'outer;
                        }
                        health.processing_failure = Some(error.to_string());
                        return Err(error);
                    }
                };
                decoder = next;
                crate::metrics::add(
                    "radar_level2_sweeps_decoded_total",
                    &[],
                    completed.len() as f64,
                );
                for sweep in completed
                    .into_iter()
                    .filter(|s| after.is_none_or(|t| s.scan_end > t))
                {
                    sweeps.push(AcquiredSweep {
                        sweep,
                        arrived,
                        sources: sources.clone(),
                    });
                }
            }
            index += batch_len;
        }
        ensure!(!sweeps.is_empty(), "low sweep still warming");
        health.processing_failure = None;
        Ok(Acquisition { sweeps })
    }
    pub async fn archive(
        &self,
        station: &str,
        object: &Object,
        health: &mut Health,
    ) -> Result<Acquisition> {
        let bytes = match self.get(&self.archive_base, object).await {
            Ok(bytes) => bytes,
            Err(error) => {
                health.access_failure = Some("archive_get_failed".into());
                return Err(error);
            }
        };
        let station = station.to_owned();
        let result = tokio::task::spawn_blocking(move || {
            let mut decoder = Decoder::new(&station);
            let sweeps = decoder.push(&bytes)?;
            decoder.finish()?;
            Ok::<_, anyhow::Error>((sweeps, crate::checksum(&bytes), bytes.len()))
        })
        .await?;
        let (sweeps, sha256, size) = match result {
            Ok(result) => result,
            Err(error) => {
                health.processing_failure = Some(error.to_string());
                return Err(error);
            }
        };
        health.processing_failure = None;
        ensure!(!sweeps.is_empty(), "archive has no completed low sweep");
        let source = Source {
            bucket: "unidata-nexrad-level2".into(),
            key: object.key.clone(),
            sha256,
            bytes: size,
        };
        let sweeps = sweeps
            .into_iter()
            .map(|sweep| AcquiredSweep {
                sweep,
                arrived: Some(object.modified),
                sources: vec![source.clone()],
            })
            .collect();
        Ok(Acquisition { sweeps })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunk_keys_and_sequence() {
        assert_eq!(
            chunk_identity("KGRR/471/20261109-025422-007-I"),
            Some(("20261109-025422".into(), 7, 'I'))
        );
        assert!(chunk_identity("KGRR/471/20261109-025422-007-X").is_none());
        assert!(chunk_identity("../../junk").is_none());
    }
    #[tokio::test]
    async fn bounded_http_with_and_without_content_length() {
        use axum::{Router, body::Body, response::Response, routing::get};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(
            axum::serve(
                listener,
                Router::new()
                    .route("/", get(|| async { Response::new(Body::from("12345")) }))
                    .route(
                        "/stream",
                        get(|| async {
                            Response::new(Body::from_stream(futures_util::stream::iter([
                                Ok::<_, std::io::Error>("123"),
                                Ok("45"),
                            ])))
                        }),
                    ),
            )
            .into_future(),
        );
        let c = reqwest::Client::new();
        assert!(
            bounded_body(c.get(format!("http://{addr}/")).send().await.unwrap(), 4)
                .await
                .is_err()
        );
        assert_eq!(
            bounded_body(c.get(format!("http://{addr}/")).send().await.unwrap(), 5)
                .await
                .unwrap(),
            b"12345"
        );
        let response = c.get(format!("http://{addr}/stream")).send().await.unwrap();
        assert!(response.content_length().is_none());
        assert!(bounded_body(response, 4).await.is_err());
        server.abort();
    }
    #[tokio::test]
    async fn injected_delay_hides_recent_objects_only() -> Result<()> {
        use axum::{Router, routing::get};
        let fresh = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let body = format!(
            "<ListBucketResult><Contents><Key>KGRR/1/old</Key><LastModified>2020-01-01T00:00:00Z</LastModified><Size>1</Size></Contents><Contents><Key>KGRR/1/new</Key><LastModified>{fresh}</LastModified><Size>1</Size></Contents></ListBucketResult>"
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let task = tokio::spawn(
            axum::serve(
                listener,
                Router::new().route("/", get(move || async move { body.clone() })),
            )
            .into_future(),
        );
        let base = format!("http://{addr}/");
        let feed = Feed::new()?.with_delay(chrono::TimeDelta::zero());
        assert_eq!(feed.list(&base, "KGRR/").await?.len(), 2);
        let late = feed.with_delay(chrono::TimeDelta::seconds(300));
        let keys: Vec<_> = late
            .list(&base, "KGRR/")
            .await?
            .into_iter()
            .map(|o| o.key)
            .collect();
        assert_eq!(keys, ["KGRR/1/old"]);
        task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn listing_pages_and_recovery_size_are_bounded() -> Result<()> {
        use axum::{Router, extract::Query, routing::get};
        async fn page(Query(q): Query<std::collections::HashMap<String, String>>) -> String {
            let n = q
                .get("continuation-token")
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(0);
            format!(
                "<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>{}</NextContinuationToken></ListBucketResult>",
                n + 1
            )
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let task =
            tokio::spawn(axum::serve(listener, Router::new().route("/", get(page))).into_future());
        let feed = Feed::new()?;
        assert!(
            feed.list(&format!("http://{addr}/"), "KGRR/")
                .await
                .unwrap_err()
                .to_string()
                .contains("listing page limit")
        );
        let object = Object {
            key: "too_large".into(),
            modified: Utc::now(),
            size: COMPRESSED_LIMIT + 1,
        };
        assert!(
            feed.get("http://127.0.0.1:1", &object)
                .await
                .unwrap_err()
                .to_string()
                .contains("source object byte limit")
        );
        task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn chunks_collects_later_low_sweeps_with_exact_provenance_and_survives_trailing_error()
    -> Result<()> {
        use axum::{Router, extract::Path as AxumPath, http::StatusCode, routing::get};
        let c1 = crate::testdata::header();
        let c2 = crate::testdata::record(&crate::testdata::sweep(1, 32, 8));
        let c3 = crate::testdata::record(&crate::testdata::sweep(2, 32, 8));
        let mut blobs = std::collections::HashMap::<String, Vec<u8>>::new();
        let mut group = Vec::new();
        let base_time = Utc::now() - chrono::TimeDelta::seconds(30);
        for (idx, (kind, data)) in [('S', c1), ('I', c2), ('I', c3), ('E', b"corrupt".to_vec())]
            .into_iter()
            .enumerate()
        {
            let key = format!("KGRR/1/20261218-000000-{:03}-{kind}", idx + 1);
            group.push(Object {
                key: key.clone(),
                modified: base_time + chrono::TimeDelta::seconds(idx as i64 * 10),
                size: data.len(),
            });
            blobs.insert(key, data);
        }
        let blobs = std::sync::Arc::new(blobs);
        let app = Router::new().route(
            "/{*key}",
            get({
                let blobs = blobs.clone();
                move |AxumPath(key): AxumPath<String>| async move {
                    match blobs.get(&key) {
                        Some(b) => (StatusCode::OK, b.clone()),
                        None => (StatusCode::NOT_FOUND, vec![]),
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let task = tokio::spawn(axum::serve(listener, app).into_future());
        let mut feed = Feed::new()?.with_delay(chrono::TimeDelta::zero());
        feed.chunks_base = format!("http://{addr}");
        let mut health = Health::default();
        let acquired = feed.chunks("KGRR", &group, &mut health, None).await?;
        assert_eq!(acquired.sweeps.len(), 2);
        let first_keys: Vec<&str> = acquired.sweeps[0]
            .sources
            .iter()
            .map(|s| s.key.as_str())
            .collect();
        assert_eq!(
            first_keys,
            [
                "KGRR/1/20261218-000000-001-S",
                "KGRR/1/20261218-000000-002-I",
            ]
        );
        assert_eq!(acquired.sweeps[0].arrived, Some(group[1].modified));
        let second_keys: Vec<&str> = acquired.sweeps[1]
            .sources
            .iter()
            .map(|s| s.key.as_str())
            .collect();
        assert_eq!(
            second_keys,
            [
                "KGRR/1/20261218-000000-001-S",
                "KGRR/1/20261218-000000-002-I",
                "KGRR/1/20261218-000000-003-I",
            ]
        );
        assert_eq!(acquired.sweeps[1].arrived, Some(group[2].modified));
        task.abort();
        Ok(())
    }
}
