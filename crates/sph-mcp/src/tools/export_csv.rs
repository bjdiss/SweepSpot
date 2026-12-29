//! Frequency-response CSV export tool (`export_session_csv`) matching `sph-app`'s
//! `room_panel::export_csv` column layout for measured sessions, plus predicted planner curves.

use crate::state::ServerState;
use crate::tools::helpers::{assess_options_for_position, build_position_reports, make_take_inputs, opt_bool, opt_str};
use serde_json::{json, Value};
use sph_core::assess::assess;
use sph_core::insights::MeasurementReport;
use sph_core::planner::analyze;
use sph_core::preference::TargetCurve;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Export measured or room-planner frequency-response curves to RFC 4180 CSV.
pub fn export_session_csv(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let source = opt_str(args, "source").unwrap_or("measured").to_ascii_lowercase();
    let output_path = opt_str(args, "output_path");
    let include_content = opt_bool(args, "include_content", output_path.is_none());

    let (position_name, columns, row_count, csv) = match source.as_str() {
        "measured" => build_measured_csv(state, args)?,
        "planner" => {
            crate::tools::live_reload::ensure_desktop_layout_handover(state, args);
            build_planner_csv(state)?
        }
        other => return Err(format!("unknown export_session_csv source '{other}' (expected measured, planner)")),
    };

    let bytes = csv.len();
    if let Some(path_str) = output_path {
        write_atomic(Path::new(path_str), &csv).map_err(|e| format!("failed to write CSV to '{path_str}': {e}"))?;
    }

    let mut out = json!({
        "source": source,
        "row_count": row_count,
        "columns": columns,
        "output_path": output_path,
        "bytes": bytes,
    });
    if let Some(name) = position_name {
        out["position_name"] = json!(name);
    }
    if include_content {
        out["csv"] = json!(csv);
    }
    Ok(out)
}

fn build_measured_csv(
    state: &ServerState,
    args: &Value,
) -> Result<(Option<String>, Vec<String>, usize, String), String> {
    let pos_idx = state.resolve_position_index(args.get("position"))?;
    let pos = state.position(pos_idx)?;
    let cal = state.active_calibration();
    let reports = build_position_reports(pos, cal, args)?;
    let takes = make_take_inputs(pos, &reports, cal);
    let opts = assess_options_for_position(state, pos, args)?;
    let assessment = assess(&takes, &opts);

    let r = &reports[0];
    let target = opts.target;
    let off = target_offset(r, &target);
    let system = assessment.system.as_ref();

    let mut columns = Vec::with_capacity(r.speakers.len() + 3);
    columns.push("frequency_hz".to_string());
    for s in &r.speakers {
        columns.push(format!("{} (dB)", s.label));
    }
    if let Some(sv) = system {
        columns.push(format!("{} sum (dB)", sv.label));
    }
    columns.push(format!("target bass +{} dB (dB)", target.bass_shelf_db));

    let mut csv = String::new();
    push_csv_row(&mut csv, columns.iter().map(String::as_str));
    for (i, &f) in r.grid.iter().enumerate() {
        let mut first = true;
        push_opt_f64(&mut csv, f.is_finite().then_some(f), &mut first);
        for s in &r.speakers {
            let v = s.curve_db.get(i).copied().filter(|x| x.is_finite());
            push_opt_f64(&mut csv, v, &mut first);
        }
        if let Some(sv) = system {
            let v = sv
                .grid
                .iter()
                .position(|&g| (g - f).abs() < 1e-6)
                .and_then(|k| sv.curve_db.get(k).copied())
                .filter(|x| x.is_finite());
            push_opt_f64(&mut csv, v, &mut first);
        }
        let tv = target.db_at(f) + off;
        push_opt_f64(&mut csv, tv.is_finite().then_some(tv), &mut first);
        csv.push('\n');
    }

    Ok((Some(pos.name.clone()), columns, r.grid.len(), csv))
}

fn build_planner_csv(state: &ServerState) -> Result<(Option<String>, Vec<String>, usize, String), String> {
    let an = analyze(&state.layout);
    let mut columns = Vec::with_capacity(an.bass_components.len() + 3);
    columns.push("frequency_hz".to_string());
    columns.push("combined_bass_db".to_string());
    columns.push("target_db".to_string());
    for comp in &an.bass_components {
        columns.push(format!("{} (dB)", comp.label));
    }

    let mut csv = String::new();
    push_csv_row(&mut csv, columns.iter().map(String::as_str));
    for (i, &(f, db)) in an.curve.iter().enumerate() {
        let mut first = true;
        push_opt_f64(&mut csv, f.is_finite().then_some(f), &mut first);
        push_opt_f64(&mut csv, db.is_finite().then_some(db), &mut first);
        let tv = pair_value_at(&an.target_curve, i, f);
        push_opt_f64(&mut csv, tv, &mut first);
        for comp in &an.bass_components {
            let cv = pair_value_at(&comp.curve, i, f);
            push_opt_f64(&mut csv, cv, &mut first);
        }
        csv.push('\n');
    }

    Ok((None, columns, an.curve.len(), csv))
}

fn target_offset(report: &MeasurementReport, target: &TargetCurve) -> f64 {
    let offs: Vec<f64> =
        report.speakers.iter().filter(|s| !s.is_sub).map(|s| target.alignment_db(&report.grid, &s.curve_db)).collect();
    if offs.is_empty() {
        0.0
    } else {
        offs.iter().sum::<f64>() / offs.len() as f64
    }
}

fn pair_value_at(curve: &[(f64, f64)], index: usize, freq_hz: f64) -> Option<f64> {
    if let Some(&(cf, cv)) = curve.get(index) {
        if (cf - freq_hz).abs() < 1e-6 {
            return cv.is_finite().then_some(cv);
        }
    }
    curve.iter().find(|&&(cf, _)| (cf - freq_hz).abs() < 1e-6).map(|&(_, cv)| cv).filter(|x| x.is_finite())
}

fn push_opt_f64(out: &mut String, val: Option<f64>, first: &mut bool) {
    if !*first {
        out.push(',');
    }
    *first = false;
    if let Some(v) = val {
        let _ = write!(out, "{v:.2}");
    }
}

fn push_csv_row<'a>(out: &mut String, fields: impl IntoIterator<Item = &'a str>) {
    let mut first = true;
    for field in fields {
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str(&csv_escape(field));
    }
    out.push('\n');
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("export.csv");
    let tmp = path.with_file_name(format!(".{stem}.{pid}.{seq}.tmp"));
    if let Err(e) = std::fs::write(&tmp, content) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use crate::tools::measure::run_measurement;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/mcp-csv-test").join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn csv_escape_handles_rfc4180_specials() {
        assert_eq!(csv_escape("Left (dB)"), "Left (dB)");
        assert_eq!(csv_escape("Main, Left"), "\"Main, Left\"");
        assert_eq!(csv_escape("Sub \"A\""), "\"Sub \"\"A\"\"\"");
        assert_eq!(csv_escape("Line1\nLine2"), "\"Line1\nLine2\"");
    }

    #[test]
    fn planner_csv_has_expected_columns_and_finite_values() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let res = export_session_csv(&mut state, &json!({ "source": "planner" })).unwrap();
        assert_eq!(res["source"], "planner");
        assert!(res.get("position_name").is_none());
        let cols: Vec<&str> = res["columns"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(cols[0], "frequency_hz");
        assert_eq!(cols[1], "combined_bass_db");
        assert_eq!(cols[2], "target_db");
        assert!(cols.len() >= 4, "expected per-speaker planner bass columns: {cols:?}");

        let csv = res["csv"].as_str().unwrap();
        let rows: Vec<&str> = csv.lines().collect();
        assert_eq!(rows.len() - 1, res["row_count"].as_u64().unwrap() as usize);
        assert!(rows.len() > 20);
        for row in &rows[1..] {
            let parts: Vec<&str> = row.split(',').collect();
            assert_eq!(parts.len(), cols.len());
            for cell in parts {
                assert!(cell.parse::<f64>().unwrap().is_finite());
            }
        }
    }

    #[test]
    fn measured_csv_and_atomic_file_output() {
        let dir = temp_dir("measured");
        let mut state =
            ServerState::new(ServerConfig { demo_only: true, data_dir: Some(dir.clone()), ..Default::default() })
                .unwrap();

        run_measurement(
            &mut state,
            &json!({
                "output_id": "demo:simulated-5.1",
                "input_id": "demo:simulated",
                "channels": [0, 1, 3],
                "roles": { "0": "left", "1": "right", "3": "sub" },
                "mode": "fast_tail",
                "position_name": "CSV Test Spot",
                "sweep_duration_s": 0.5,
                "level_dbfs": -18.0
            }),
        )
        .unwrap();

        let inline = export_session_csv(&mut state, &json!({ "bass_shelf_db": 5.0 })).unwrap();
        assert_eq!(inline["source"], "measured");
        assert_eq!(inline["position_name"], "CSV Test Spot");
        let cols: Vec<&str> = inline["columns"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(cols[0], "frequency_hz");
        assert!(cols.iter().any(|c| c.ends_with("sum (dB)")), "missing system sum column: {cols:?}");
        assert_eq!(*cols.last().unwrap(), "target bass +5 dB (dB)");
        let csv_inline = inline["csv"].as_str().unwrap();
        let data_rows: Vec<&str> = csv_inline.lines().skip(1).collect();
        assert_eq!(data_rows.len(), inline["row_count"].as_u64().unwrap() as usize);
        assert!(data_rows.len() >= 48);
        assert!(data_rows.iter().all(|r| r.split(',').next().unwrap().parse::<f64>().unwrap().is_finite()));

        // File write omits csv by default, creates nested parent dirs, and writes exact bytes.
        let out_path = dir.join("nested/exports/spot.csv");
        let out_str = out_path.to_string_lossy().to_string();
        let written = export_session_csv(&mut state, &json!({ "output_path": out_str, "bass_shelf_db": 5.0 })).unwrap();
        assert!(written.get("csv").is_none());
        assert_eq!(written["output_path"], out_str);
        assert_eq!(written["bytes"], csv_inline.len());
        assert_eq!(std::fs::read_to_string(&out_path).unwrap(), csv_inline);

        // Explicit include_content: true still returns csv alongside output_path.
        let both = export_session_csv(
            &mut state,
            &json!({ "output_path": out_str, "bass_shelf_db": 5.0, "include_content": true }),
        )
        .unwrap();
        assert_eq!(both["csv"].as_str().unwrap(), csv_inline);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
