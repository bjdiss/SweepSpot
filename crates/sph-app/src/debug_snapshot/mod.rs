//! Global debug snapshot: captures all configuration, live controller state, derived acoustic
//! metrics, plot curves, and simulated-vs-measured comparison into a single JSON file.
//!
//! Available in two modes using the exact same [`DebugSnapshot`] schema:
//! 1. **Live GUI export** (`Ctrl+Shift+D` or About → Export debug snapshot) via [`export_live_dialog`].
//! 2. **Headless CLI export** (`sweepspot --debug-snapshot ...`) via [`maybe_run_cli`].

pub mod anonymize;
pub mod cli;
mod collect_bass_eq;
mod collect_measure;
mod collect_planner;
pub mod compare;
pub mod schema;
pub mod schema_measure;

#[cfg(test)]
mod tests;

pub use anonymize::anonymize_snapshot;
pub use cli::maybe_run_cli;
pub use collect_bass_eq::{BassLiveData, EqLiveData};
pub use collect_planner::PlannerLiveData;
pub use schema::{DebugSnapshot, PlannerUiFlagsSnapshot, SNAPSHOT_FORMAT, SNAPSHOT_SCHEMA_VERSION};

use crate::app::{set_status, Shared, ERROR, OK};
use crate::model::{evaluate, Options, Position, Ranking};
use crate::planner_view::SavedPlanner;
use crate::session::{self, Provenance};
use crate::settings::Settings;
use crate::{build_info, file_dialog, storage, AppWindow};
use collect_bass_eq::{build_bass_graphs_snapshot, build_eq_studio_snapshot};
use collect_measure::{build_app_snapshot_live, build_app_snapshot_offline, build_measure_snapshot};
use collect_planner::build_planner_snapshot;
use compare::{build_sim_vs_measured, pick_compare_position};
use sph_core::acoustics::{simulate as simulate_acoustics, SimOptions};
use sph_core::assess::TakeInput;
use sph_core::bass_breakdown::{ComponentOverride, MeasuredBassContext};
use sph_core::calibration::Calibration;
use sph_core::eq::{input_from_measured, input_from_planner_layout, optimize_eq, EqConfig};
use sph_core::planner::{analyze as analyze_planner, PlannerBassContext};
use sph_core::preference::TargetCurve;
use sph_core::stereo_sub::StereoSubKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Configuration for building a [`DebugSnapshot`] headlessly from files on disk.
#[derive(Clone, Debug)]
pub struct OfflineSnapshotConfig {
    pub data_dir: Option<PathBuf>,
    pub settings_path: Option<PathBuf>,
    pub planner_path: Option<PathBuf>,
    pub session_path: Option<PathBuf>,
    pub position_selector: Option<String>,
    pub run_acoustics: bool,
    pub run_eq: bool,
    pub include_raw_irs: bool,
    /// Strip personal/identifying metadata so the snapshot is safe to share publicly (default: `true`).
    pub anonymize: bool,
}

impl Default for OfflineSnapshotConfig {
    fn default() -> Self {
        Self {
            data_dir: None,
            settings_path: None,
            planner_path: None,
            session_path: None,
            position_selector: None,
            run_acoustics: false,
            run_eq: false,
            include_raw_irs: false,
            anonymize: true,
        }
    }
}

/// Capture an anonymized, share-safe [`DebugSnapshot`] from the running GUI controllers.
pub fn capture_live(ui: &AppWindow, shared: &Shared, include_raw_irs: bool) -> DebugSnapshot {
    let active_tab = ui.get_app_mode();
    let planner_live = crate::planner_view::snapshot_data().unwrap_or_else(|| {
        let saved = SavedPlanner::load();
        let analysis = analyze_planner(&saved.layout);
        PlannerLiveData {
            saved_state: saved,
            analysis,
            acoustics: None,
            ui_flags: PlannerUiFlagsSnapshot {
                bass_view_mode: 0,
                wave_playing: false,
                acoustics_matches_layout: false,
                acoustics_running: false,
                heatmap_running: false,
                optimizing: false,
                modes_pending: false,
            },
        }
    });

    let eq_live = crate::eq_view::snapshot_data().unwrap_or_else(|| EqLiveData {
        source_mode: 0,
        measured_pos_id: None,
        range_index: 0,
        bottom_tab: 0,
        show_before: true,
        show_target: true,
        show_filter_curve: true,
        bypass: false,
        cfg: EqConfig::default(),
        input: None,
        result: None,
    });

    let st = shared.lock().unwrap();
    let opts = st.options();
    let bass_live = crate::bass_view::snapshot_data(&st).unwrap_or_else(|| {
        build_offline_bass_data(
            &planner_live.saved_state.layout,
            &st.positions,
            st.selected,
            &st.ranking,
            &st.settings,
            &opts,
            st.calibration.as_ref(),
        )
    });

    let app = build_app_snapshot_live(&st, active_tab);
    let planner = build_planner_snapshot(&planner_live);
    let measure =
        build_measure_snapshot(&st.positions, st.selected, st.compare, &st.ranking, st.settings.smoothing_index);
    let bass_graphs = build_bass_graphs_snapshot(&bass_live);
    let eq_studio = build_eq_studio_snapshot(&eq_live);
    let sim_vs_measured = build_sim_vs_measured(
        &planner_live.saved_state.layout,
        &planner_live.analysis,
        &st.positions,
        st.selected,
        &st.ranking,
        &opts,
    );
    let raw_session = include_raw_irs.then(|| st.session_file());

    let mut snapshot = DebugSnapshot {
        format: SNAPSHOT_FORMAT.to_string(),
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        app_version: build_info::VERSION.to_string(),
        exported_unix: Provenance::now(),
        source: "gui".to_string(),
        data_folder: storage::folder().map(|p| p.display().to_string()),
        include_raw_irs,
        anonymized: false,
        app,
        planner,
        measure,
        bass_graphs,
        eq_studio,
        sim_vs_measured,
        raw_session,
    };
    anonymize_snapshot(&mut snapshot);
    snapshot
}

/// Open a non-blocking Save File dialog and write the anonymized live [`DebugSnapshot`] as pretty JSON.
pub fn export_live_dialog(ui: &AppWindow, shared: &Shared) {
    let sh = shared.clone();
    file_dialog::save_file(
        ui,
        |d| {
            d.set_title("Export anonymized SweepSpot debug snapshot")
                .add_filter("SweepSpot Debug Snapshot (JSON)", &["json"])
                .set_file_name("sweepspot-debug-snapshot.json")
        },
        move |ui, raw_path| {
            let path = file_dialog::ensure_extension(raw_path, "json");
            let snapshot = capture_live(&ui, &sh, false);
            match write_json(&path, &snapshot, true) {
                Ok(bytes) => {
                    let msg = format!(
                        "Anonymized debug snapshot saved ({:.0} KB) → {}",
                        (bytes as f64 / 1024.0).max(1.0),
                        path.file_name().and_then(|n| n.to_str()).unwrap_or("sweepspot-debug-snapshot.json")
                    );
                    set_status(&ui, OK, msg.clone());
                    crate::planner_view::show_info_toast(msg);
                }
                Err(e) => {
                    let msg = format!("Could not export debug snapshot: {e}");
                    set_status(&ui, ERROR, msg.clone());
                    crate::planner_view::show_warning_toast(msg);
                }
            }
        },
    );
}

/// Build a [`DebugSnapshot`] headlessly from saved SweepSpot files on disk.
pub fn build_offline_snapshot(cfg: &OfflineSnapshotConfig) -> Result<DebugSnapshot, String> {
    let data_dir = cfg.data_dir.clone().or_else(|| storage::folder().map(Path::to_path_buf));

    let settings = match &cfg.settings_path {
        Some(p) => Settings::load_from(p)?,
        None => match data_dir.as_ref().map(|d| d.join("settings.json")).filter(|p| p.exists()) {
            Some(p) => Settings::load_from(&p)?,
            None => Settings::default(),
        },
    };

    let mut saved_planner = match &cfg.planner_path {
        Some(p) => SavedPlanner::load_from(p)?,
        None => match data_dir.as_ref().map(|d| d.join("planner.json")).filter(|p| p.exists()) {
            Some(p) => SavedPlanner::load_from(&p)?,
            None => SavedPlanner::default(),
        },
    };
    saved_planner.layout.bass_shelf_db = settings.bass_shelf_db.clamp(0, 10) as f64;
    saved_planner.layout.rating_limits = settings.rating_limits();

    let session_path = cfg.session_path.clone().or_else(|| {
        data_dir.as_ref().map(|d| d.join(format!("autosave.{}", session::EXTENSION))).filter(|p| p.exists())
    });
    let session_file = match &session_path {
        Some(p) => Some(session::load(p).map_err(|e| format!("failed to load session {}: {e}", p.display()))?),
        None => None,
    };

    let calibration = session_file
        .as_ref()
        .and_then(|sf| sf.calibration.clone())
        .or_else(|| settings.calibration_path.as_deref().and_then(|p| Calibration::load(p).ok()));

    let opts = options_from_settings(&settings);
    let mut positions: Vec<Position> = session_file
        .as_ref()
        .map(|sf| {
            sf.positions.iter().cloned().filter_map(|pd| Position::from_data(pd, calibration.as_ref(), &opts)).collect()
        })
        .unwrap_or_default();
    let ranking = evaluate(&mut positions, calibration.as_ref(), &opts, 1);
    let selected = resolve_position_selector(&positions, cfg.position_selector.as_deref(), &ranking)?;

    let analysis = analyze_planner(&saved_planner.layout);
    let acoustics = if cfg.run_acoustics {
        let cancel = AtomicBool::new(false);
        simulate_acoustics(&saved_planner.layout, &SimOptions::default(), &cancel)
    } else {
        None
    };

    let planner_live = PlannerLiveData {
        saved_state: saved_planner,
        analysis,
        acoustics: acoustics.clone(),
        ui_flags: PlannerUiFlagsSnapshot {
            bass_view_mode: 0,
            wave_playing: false,
            acoustics_matches_layout: acoustics.is_some(),
            acoustics_running: false,
            heatmap_running: false,
            optimizing: false,
            modes_pending: false,
        },
    };

    let bass_live = build_offline_bass_data(
        &planner_live.saved_state.layout,
        &positions,
        selected,
        &ranking,
        &settings,
        &opts,
        calibration.as_ref(),
    );

    let eq_live = build_offline_eq_data(
        &planner_live.saved_state.layout,
        &positions,
        selected,
        &settings,
        &opts,
        calibration.as_ref(),
        cfg.run_eq,
    );

    let geometry = session_file.as_ref().and_then(|sf| sf.geometry.clone());
    let app = build_app_snapshot_offline(
        &settings,
        &opts,
        calibration.as_ref(),
        geometry.as_ref(),
        session_path.as_deref(),
        &positions,
        selected,
        &ranking,
    );
    let planner = build_planner_snapshot(&planner_live);
    let measure = build_measure_snapshot(&positions, selected, None, &ranking, settings.smoothing_index);
    let bass_graphs = build_bass_graphs_snapshot(&bass_live);
    let eq_studio = build_eq_studio_snapshot(&eq_live);
    let sim_vs_measured = build_sim_vs_measured(
        &planner_live.saved_state.layout,
        &planner_live.analysis,
        &positions,
        selected,
        &ranking,
        &opts,
    );

    let mut snapshot = DebugSnapshot {
        format: SNAPSHOT_FORMAT.to_string(),
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        app_version: build_info::VERSION.to_string(),
        exported_unix: Provenance::now(),
        source: "cli".to_string(),
        data_folder: data_dir.map(|p| p.display().to_string()),
        include_raw_irs: cfg.include_raw_irs,
        anonymized: false,
        app,
        planner,
        measure,
        bass_graphs,
        eq_studio,
        sim_vs_measured,
        raw_session: if cfg.include_raw_irs { session_file } else { None },
    };
    if cfg.anonymize {
        anonymize_snapshot(&mut snapshot);
    }
    Ok(snapshot)
}

/// Write `snapshot` to `path` atomically (temporary file + rename) and return the written byte count.
pub fn write_json(path: &Path, snapshot: &DebugSnapshot, pretty: bool) -> Result<usize, String> {
    let bytes = if pretty {
        serde_json::to_vec_pretty(snapshot).map_err(|e| format!("serialization failed: {e}"))?
    } else {
        serde_json::to_vec(snapshot).map_err(|e| format!("serialization failed: {e}"))?
    };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    }
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);
    std::fs::write(&tmp, &bytes).map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    if std::fs::rename(&tmp, path).is_err() {
        std::fs::write(path, &bytes).map_err(|e| format!("could not write {}: {e}", path.display()))?;
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(bytes.len())
}

fn options_from_settings(s: &Settings) -> Options {
    let target = TargetCurve::harman(s.bass_shelf_db.clamp(0, 10) as f64);
    let eq_plan = sph_core::score::EqPlan::from_index(s.eq_plan);
    let smoothing = crate::app::SMOOTHING[s.smoothing_index.clamp(0, 3) as usize];
    Options {
        report: sph_core::insights::ReportOptions {
            smoothing,
            speed_of_sound: sph_core::room::speed_of_sound(s.temperature_c().unwrap_or(20.0)),
            target,
            eq_plan,
            freq_limits: s.rating_limits(),
            ..Default::default()
        },
        assess: sph_core::assess::AssessOptions {
            target,
            eq_plan,
            crossover_hz: s.crossover_hz(),
            crossover_mode: s.crossover_mode,
            auto_crossover: s.crossover_auto,
            align_crossover_hz: None,
            shared_sub: false,
            align_subs: s.align_subs,
            manual_subs: std::collections::BTreeMap::new(),
            stereo_angle_deg: None,
            include_image: s.include_image,
            display_smoothing: smoothing,
            freq_limits: s.rating_limits(),
        },
    }
}

fn resolve_position_selector(
    positions: &[Position],
    selector: Option<&str>,
    ranking: &Ranking,
) -> Result<Option<usize>, String> {
    let Some(sel) = selector else {
        return Ok(pick_compare_position(positions, None, ranking));
    };
    if let Ok(idx) = sel.parse::<usize>() {
        if idx < positions.len() {
            return Ok(Some(idx));
        }
        return Err(format!("position index {idx} out of range (session has {} positions)", positions.len()));
    }
    let lower = sel.to_lowercase();
    positions
        .iter()
        .position(|p| p.name.to_lowercase() == lower)
        .or_else(|| positions.iter().position(|p| p.name.to_lowercase().contains(&lower)))
        .map(Some)
        .ok_or_else(|| format!("no measured position matching '{sel}'"))
}

pub(crate) fn build_offline_bass_data(
    layout: &sph_core::planner::Layout,
    positions: &[Position],
    selected: Option<usize>,
    ranking: &Ranking,
    settings: &Settings,
    opts: &Options,
    cal: Option<&Calibration>,
) -> BassLiveData {
    let planner_breakdown = PlannerBassContext::new(layout).map(|ctx| {
        let ovs = vec![ComponentOverride::default(); ctx.component_count()];
        ctx.evaluate(&ovs, None)
    });
    let pos_id = pick_compare_position(positions, selected, ranking);
    let measured_breakdown = pos_id.and_then(|id| evaluate_measured_bass(positions.get(id)?, settings, opts, cal));

    BassLiveData {
        source_mode: if measured_breakdown.is_some() { 1 } else { 0 },
        measured_pos_id: pos_id,
        range_index: 0,
        show_target: true,
        show_power_sum: true,
        bottom_mode: 0,
        layout_mode: 0,
        focused_planner: None,
        focused_measured: None,
        overrides_planner: Vec::new(),
        overrides_measured: Vec::new(),
        planner_breakdown,
        measured_breakdown,
    }
}

fn evaluate_measured_bass(
    pos: &Position,
    settings: &Settings,
    opts: &Options,
    cal: Option<&Calibration>,
) -> Option<sph_core::bass_breakdown::BassBreakdown> {
    let ao = opts.assess_for_position(pos);
    let inputs: Vec<TakeInput> = pos.takes.iter().map(|t| t.input(cal)).collect();
    let alignment = pos
        .eval
        .as_ref()
        .and_then(|e| e.full_assessment.as_ref().unwrap_or(&e.assessment).system.as_ref())
        .and_then(|sv| sv.alignment.clone());
    let pts = pos.points().len();
    let label = if pts >= 2 {
        format!("Measured · {} ({pts} mic points)", pos.name)
    } else {
        format!("Measured · {}", pos.name)
    };
    let ctx = MeasuredBassContext::new(label, &inputs, &ao, alignment)?;
    let ovs = vec![ComponentOverride::default(); ctx.component_count()];
    let is_sep_21 = pos.main().data.stereo_sub == StereoSubKind::Separated;
    let is_aligned = settings.align_subs && !pos.sub_align_manual;
    let eval_fc = pos
        .eval
        .as_ref()
        .and_then(|e| e.full_assessment.as_ref().unwrap_or(&e.assessment).system.as_ref())
        .and_then(|sv| sv.effective_crossover_hz);
    let cfg_fc = if is_sep_21 { None } else { settings.crossover_hz() };
    let xo_arg = if is_sep_21 { Some(None) } else { Some(eval_fc.or(cfg_fc)) };
    Some(ctx.evaluate_with_config(
        &ovs,
        is_aligned && ctx.has_alignment(),
        xo_arg,
        settings.crossover_mode,
        &pos.manual_subs,
    ))
}

fn build_offline_eq_data(
    layout: &sph_core::planner::Layout,
    positions: &[Position],
    selected: Option<usize>,
    settings: &Settings,
    opts: &Options,
    cal: Option<&Calibration>,
    run_eq: bool,
) -> EqLiveData {
    let shelf = settings.bass_shelf_db.clamp(0, 10) as f64;
    let cfg = EqConfig { target: TargetCurve::harman(shelf), ..EqConfig::default() };
    let (source_mode, input) = if let Some(pos_id) = selected {
        if let Some(pos) = positions.get(pos_id) {
            let takes: Vec<TakeInput<'_>> = pos.takes.iter().map(|t| t.input(cal)).collect();
            let ao = opts.assess_for_position(pos);
            let schroeder = pos.main().data.geometry.as_ref().map(|g| {
                let rt = layout.rt60_s.clamp(0.15, 1.5);
                (2000.0_f64 * (rt / g.room.volume().max(1.0)).sqrt()).clamp(80.0, 450.0)
            });
            (1, input_from_measured(&pos.name, &takes, &ao, schroeder))
        } else {
            (0, input_from_planner_layout(layout, cfg.sample_rate))
        }
    } else {
        (0, input_from_planner_layout(layout, cfg.sample_rate))
    };
    let result = if run_eq { input.as_ref().map(|inp| optimize_eq(inp, &cfg)) } else { None };
    EqLiveData {
        source_mode,
        measured_pos_id: selected,
        range_index: 0,
        bottom_tab: 0,
        show_before: true,
        show_target: true,
        show_filter_curve: true,
        bypass: false,
        cfg,
        input,
        result,
    }
}
