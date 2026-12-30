use std::fs;

use chrono::{DateTime, Duration, Utc};
use radar_core::grid_dump::{self, GridConfig, GridInput};
use radar_core::time::isoformat_utc;
use radar_nowcast::Field2;
use radar_nowcast::eval::{Split, SplitFilter, StormCase, fss, score_dataset};

fn gaussian_cell(w: usize, h: usize, cx: f64, cy: f64) -> Field2<f32> {
    let mut data = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let dx = x as f64 - cx;
            let dy = y as f64 - cy;
            let r2 = dx * dx + dy * dy;
            data[y * w + x] = (50.0 * (-r2 / 36.0).exp()) as f32;
        }
    }
    Field2::new(w, h, data).unwrap()
}

fn write_synthetic_case(
    root: &std::path::Path,
    id: &str,
    split: Split,
    anchor: DateTime<Utc>,
    vx_per_5m: f64,
) {
    let (w, h) = (64usize, 64usize);
    let lats: Vec<f64> = (0..h).map(|i| 44.0 - i as f64 * 0.05).collect();
    let lons: Vec<f64> = (0..w).map(|j| -88.0 + j as f64 * 0.05).collect();
    let case_dir = root.join(id);
    fs::create_dir_all(&case_dir).unwrap();
    let case = StormCase {
        id: id.into(),
        title: id.into(),
        split,
        start: anchor - Duration::minutes(15),
        end: anchor + Duration::minutes(95),
        anchor,
        bbox: [lats[h - 1], lons[0], lats[0], lons[w - 1]],
    };
    fs::write(
        case_dir.join("case.json"),
        serde_json::to_string_pretty(&case).unwrap(),
    )
    .unwrap();
    let cfg = GridConfig::with_dir(&case_dir);
    for step in -3..=18 {
        let ts = anchor + Duration::minutes(step * 5);
        let cx = 20.0 + (step + 3) as f64 * vx_per_5m;
        let field = gaussian_cell(w, h, cx, 32.0);
        let input = GridInput::new(field.as_slice(), &lats, &lons, "dBZ");
        grid_dump::write_grid(&cfg, "frames", &isoformat_utc(&ts), &input).unwrap();
    }
}

#[test]
fn fss_properties_on_identical_dry_and_displaced_fields() {
    let a = gaussian_cell(64, 64, 30.0, 30.0);
    let b = gaussian_cell(64, 64, 33.0, 30.0);
    let dry = Field2::new(64, 64, vec![0.0f32; 64 * 64]).unwrap();

    assert_eq!(fss(&a, &a, 20.0, 2), Some(1.0));
    assert_eq!(fss(&dry, &dry, 20.0, 2), None);
    let small = fss(&a, &b, 20.0, 1).unwrap();
    let large = fss(&a, &b, 20.0, 6).unwrap();
    assert!(large > small, "expected fss {large} > {small}");
}

#[test]
fn score_dataset_separates_splits_and_beats_persistence_on_translating_storm() {
    let tmp = tempfile::tempdir().unwrap();
    let export = tempfile::tempdir().unwrap();
    let anchor = DateTime::parse_from_rfc3339("2025-05-01T20:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    write_synthetic_case(tmp.path(), "dev-storm", Split::Dev, anchor, 1.5);
    write_synthetic_case(tmp.path(), "holdout-storm", Split::Holdout, anchor, 1.5);

    let report = score_dataset(
        tmp.path(),
        &[10, 20, 30, 60, 90],
        SplitFilter::All,
        180,
        Some(export.path()),
    )
    .unwrap();
    assert_eq!(report.cases.len(), 2);
    assert!(report.cases.iter().all(|c| c.skipped_reason.is_none()));
    assert!(report.scoreboard.iter().any(|r| r.split == Split::Dev));
    assert!(report.scoreboard.iter().any(|r| r.split == Split::Holdout));

    let row = |split: Split, method: &str, lead: i64| {
        report
            .scoreboard
            .iter()
            .find(|r| {
                r.split == split
                    && r.method == method
                    && r.lead_min == lead
                    && r.threshold_dbz == 20.0
            })
            .unwrap()
    };
    let pers = row(Split::Holdout, "persistence", 30).csi.unwrap();
    let adv = row(Split::Holdout, "advection", 30).csi.unwrap();
    let sprog = row(Split::Holdout, "sprog", 30).csi.unwrap();
    assert!(adv > pers, "advection {adv} should beat persistence {pers}");
    assert!(sprog > pers, "sprog {sprog} should beat persistence {pers}");

    assert!(export.path().join("dev-storm/manifest.json").is_file());
    assert!(export.path().join("holdout-storm/manifest.json").is_file());
}
