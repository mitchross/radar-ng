//! Verification with `RADAR_GRIDS_READ_S3=1`: runs exist only in the object store, never under the
//! local `GRID_DIR`. Own test binary because the S3 store is a process-wide `OnceLock` read from env.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use chrono::{TimeDelta, TimeZone, Utc};
use radar_core::env::Paths;
use radar_core::grid_dump::{GridConfig, GridInput, write_grid};
use radar_core::time::{isoformat_utc, parse_iso_as_utc};
use radar_nowcast::config::NowcastConfig;
use radar_nowcast::field::Field2;
use radar_nowcast::inputs::linspace;
use radar_nowcast::score::score_observation;
use serde_json::Value;

const H: usize = 20;
const W: usize = 30;
const BUCKET: &str = "radar";

type Objects = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

fn ts(minute: i64) -> String {
    let base = Utc.with_ymd_and_hms(2026, 7, 15, 16, 0, 0).unwrap();
    isoformat_utc(&(base + TimeDelta::minutes(minute)))
}

fn axes() -> (Vec<f64>, Vec<f64>) {
    (linspace(54.0, 20.0, H), linspace(-130.0, -60.0, W))
}

/// Minimal path-style S3: PUT, GET, HEAD and ListObjectsV2 (all keys; callers filter by prefix).
fn serve(objects: Objects, mut sock: TcpStream) {
    let mut reader = BufReader::new(sock.try_clone().unwrap());
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().unwrap();
        }
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).unwrap();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let key = path
        .trim_start_matches('/')
        .trim_start_matches(BUCKET)
        .trim_start_matches('/')
        .replace("%3A", ":")
        .replace("%2B", "+");
    let mut map = objects.lock().unwrap();
    let (status, out): (&str, Vec<u8>) = match method {
        "PUT" => {
            map.insert(key, body);
            ("200 OK", Vec::new())
        }
        "GET" if query.contains("list-type=2") => {
            let mut xml = String::from("<ListBucketResult><IsTruncated>false</IsTruncated>");
            for (k, v) in map.iter() {
                xml.push_str(&format!(
                    "<Contents><Key>{k}</Key><Size>{}</Size></Contents>",
                    v.len()
                ));
            }
            xml.push_str("</ListBucketResult>");
            ("200 OK", xml.into_bytes())
        }
        "GET" | "HEAD" => match map.get(&key) {
            Some(v) => ("200 OK", v.clone()),
            None => ("404 Not Found", Vec::new()),
        },
        _ => ("405 Method Not Allowed", Vec::new()),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        out.len()
    );
    sock.write_all(head.as_bytes()).unwrap();
    if method != "HEAD" {
        sock.write_all(&out).unwrap();
    }
}

fn start_mock_s3() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let objects: Objects = Arc::default();
    std::thread::spawn(move || {
        for sock in listener.incoming().flatten() {
            let objects = Arc::clone(&objects);
            std::thread::spawn(move || serve(objects, sock));
        }
    });
    format!("http://{addr}")
}

fn put_point_grid(cfg: &NowcastConfig, anchor: &str, key: &str) {
    let (lats, lons) = axes();
    let data = vec![30.0f32; H * W];
    write_grid(
        &cfg.grid,
        "nowcast",
        key,
        &GridInput {
            data: &data,
            lats: &lats,
            lons: &lons,
            unit: "dBZ",
            fill: -9999.0,
            max_cells: None,
            grid_key: Some(&format!("runs/{anchor}/{key}")),
        },
    )
    .unwrap()
    .unwrap();
}

/// The skill scorer must find runs in S3 when the local runs directory does not exist.
#[test]
fn scores_runs_stored_only_in_s3() {
    let dir = tempfile::tempdir().unwrap();
    let grid_dir = dir.path().join("grids");
    let endpoint = start_mock_s3();
    // SAFETY: the only test in this binary, and the mock server thread never reads the environment.
    unsafe {
        std::env::set_var("RADAR_S3_ENDPOINT", &endpoint);
        std::env::set_var("RADAR_S3_BUCKET", BUCKET);
        std::env::set_var("RADAR_S3_ACCESS_KEY_ID", "test");
        std::env::set_var("RADAR_S3_SECRET_ACCESS_KEY", "test");
        std::env::set_var("RADAR_GRIDS_READ_S3", "1");
        std::env::set_var("GRID_DIR", &grid_dir);
    }
    assert!(radar_core::object_store::read_grids_s3());

    let paths = Paths::new(
        dir.path().join("state"),
        grid_dir.clone(),
        dir.path().join("tiles"),
    );
    let mut cfg = NowcastConfig::with_paths(paths);
    cfg.grid = GridConfig::with_dir(grid_dir.clone());

    let anchor = ts(0);
    put_point_grid(&cfg, &anchor, &ts(5));
    put_point_grid(&cfg, &anchor, "observed");
    assert!(
        !grid_dir.join("nowcast").join("runs").exists(),
        "S3 mode must not write runs locally"
    );

    let (lats, lons) = axes();
    let observed = Field2::new(W, H, vec![30.0f32; H * W]).unwrap();
    let now = parse_iso_as_utc(&ts(5)).unwrap();
    let entries = score_observation(&cfg, &observed, &ts(4), &lats, &lons, now).unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["anchor"], Value::from(anchor));
    assert_eq!(entries[0]["lead_minutes"], Value::from(5));
    assert!(!entries[0]["persistence"].is_null());
    assert!(cfg.paths.state_dir.join("nowcast-skill.json").exists());
}
