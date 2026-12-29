//! Persisted user settings (`settings.json` in the app's folder, see `storage`).

use serde::{Deserialize, Serialize};
use sph_core::channels::Role;
use sph_core::freq_limits::{RatingFreqLimits, SweepFreqLimits, DEFAULT_SWEEP_MAX_HZ, DEFAULT_SWEEP_MIN_HZ};
use sph_core::plan::PlanSettings;
use sph_core::stereo_sub::StereoSubKind;
use sph_core::sub_config::{clamp_crossover_hz, CrossoverFilterMode};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub input_id: Option<String>,
    pub output_id: Option<String>,
    pub calibration_path: Option<PathBuf>,
    pub level_dbfs: f64,
    pub ref_distance: String,
    /// Ticked channels, per output device id.
    pub enabled_channels: BTreeMap<String, Vec<usize>>,
    pub smoothing_index: i32,
    pub view_index: i32,
    pub compare_best: bool,
    /// Comparison plot layout: 0 overlay, 1 delta (A − B), 2 split (overlay + delta).
    #[serde(default = "default_compare_mode")]
    pub compare_mode: i32,
    /// 0 follow the OS, 1 light, 2 dark.
    pub theme_mode: i32,
    /// Main view: 0 room planner, 1 measure, 2 bass graphs.
    pub app_mode: i32,
    /// Level meter weighting: 0 Z, 1 A, 2 C.
    pub meter_weighting: i32,
    /// User SPL calibration per input device id: offset in dB (dB SPL = RMS dBFS + offset).
    /// Overrides the calibration file's sensitivity for that microphone.
    pub spl_offsets: BTreeMap<String, f64>,
    /// 0 response, 1 ringing (time–frequency).
    pub graph_tab: i32,
    /// 0 off, 1 target curve, 2 preferred range.
    pub target_mode: i32,
    /// Bass shelf of the target curve, dB.
    pub bass_shelf_db: i32,
    pub tf_normalize: bool,
    pub tf_gd_line: bool,
    /// Share of the results height given to the scores (the graph gets the rest).
    pub results_split: f32,
    /// Speaker roles that differ from the default layout, per output device id.
    pub roles: BTreeMap<String, BTreeMap<usize, Role>>,
    /// Timing-reference channel per output device id.
    pub reference: BTreeMap<String, usize>,
    /// Stereo 2.1 handling per output device id (when a subwoofer is fed from stereo L/R).
    #[serde(default)]
    pub stereo_sub: BTreeMap<String, StereoSubKind>,
    /// Room EQ the user will apply afterwards: 0 none, 1 cuts only, 2 full.
    pub eq_plan: i32,
    /// Legacy mains/sub crossover index (0..=4 → in-chain / 60 / 80 / 100 / 120 Hz).
    /// Kept for backward compatibility with older `settings.json` files.
    pub crossover_index: i32,
    /// Mains/sub crossover frequency in Hz (`Some(0)` = already in the chain, `Some(30..=200)` =
    /// virtual LR24 crossover). `None` falls back to legacy `crossover_index`.
    #[serde(default)]
    pub crossover_hz: Option<i32>,
    /// Automatically choose the best crossover frequency per measured position.
    #[serde(default)]
    pub crossover_auto: bool,
    /// Virtual crossover topology (`Lr24Both` vs `MainsFullRange`).
    #[serde(default)]
    pub crossover_mode: CrossoverFilterMode,
    pub align_subs: bool,
    /// Include stereo image (L/R symmetry + angle) in the placement score.
    #[serde(default = "default_true")]
    pub include_image: bool,
    /// Listening area: 0 the seat, 1 three points, 2 five points.
    pub mic_points_index: i32,
    /// Spacing of the listening-area points: 0 20 cm, 1 30 cm, 2 45 cm.
    pub mic_spacing_index: i32,
    /// Room temperature, °C (text as typed; empty = 20 °C).
    pub temperature: String,
    /// Pause other media players while measuring.
    pub pause_media: bool,
    /// Lengths in feet and inches instead of metres.
    pub imperial: bool,
    /// Walk-away countdown before starting a sweep: 0 = Off, 1 = 3 s, 2 = 5 s.
    #[serde(default)]
    pub countdown_index: i32,
    /// Collapse the Setup cards into a compact status strip once ready.
    #[serde(default)]
    pub setup_collapsed: bool,
    /// Show detailed receiver settings and per-speaker cards in simple 2.0 stereo mode.
    #[serde(default)]
    pub show_advanced_results: bool,
    /// Measurement sweep lower frequency limit, Hz (default 10 Hz).
    #[serde(default = "default_sweep_min_hz")]
    pub sweep_min_hz: f64,
    /// Measurement sweep upper frequency limit, Hz (default 20 kHz).
    #[serde(default = "default_sweep_max_hz")]
    pub sweep_max_hz: f64,
    /// Optional rating lower frequency limit, Hz (`None` = Auto from speaker extension).
    #[serde(default)]
    pub rating_min_hz: Option<f64>,
    /// Rating upper frequency limit, Hz (`None` = Auto metric defaults).
    #[serde(default)]
    pub rating_max_hz: Option<f64>,
    /// Whether the Measure Setup left rail is expanded.
    #[serde(default = "default_true")]
    pub measure_setup_rail_open: bool,
    /// Saved width (logical px) of the Measure Setup left rail.
    #[serde(default = "default_measure_setup_width")]
    pub measure_setup_width: f32,
    /// Saved width (logical px) of the Measure Positions middle rail.
    #[serde(default = "default_measure_positions_width")]
    pub measure_positions_width: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            input_id: None,
            output_id: None,
            calibration_path: None,
            level_dbfs: -15.0,
            ref_distance: String::new(),
            enabled_channels: BTreeMap::new(),
            smoothing_index: 2,
            view_index: 0,
            compare_best: true,
            compare_mode: 2,
            theme_mode: 0,
            app_mode: 0,
            meter_weighting: 2,
            spl_offsets: BTreeMap::new(),
            graph_tab: 0,
            target_mode: 1,
            bass_shelf_db: 4,
            tf_normalize: true,
            tf_gd_line: true,
            results_split: 0.53,
            roles: BTreeMap::new(),
            reference: BTreeMap::new(),
            stereo_sub: BTreeMap::new(),
            eq_plan: 0,
            crossover_index: 2,
            crossover_hz: Some(80),
            crossover_auto: false,
            crossover_mode: CrossoverFilterMode::Lr24Both,
            align_subs: true,
            include_image: true,
            mic_points_index: 0,
            mic_spacing_index: 1,
            temperature: String::new(),
            pause_media: true,
            imperial: false,
            countdown_index: 0,
            setup_collapsed: false,
            show_advanced_results: false,
            sweep_min_hz: DEFAULT_SWEEP_MIN_HZ,
            sweep_max_hz: DEFAULT_SWEEP_MAX_HZ,
            rating_min_hz: None,
            rating_max_hz: None,
            measure_setup_rail_open: true,
            measure_setup_width: default_measure_setup_width(),
            measure_positions_width: default_measure_positions_width(),
        }
    }
}

fn default_measure_setup_width() -> f32 {
    318.0
}

fn default_measure_positions_width() -> f32 {
    296.0
}

fn default_sweep_min_hz() -> f64 {
    DEFAULT_SWEEP_MIN_HZ
}

fn default_sweep_max_hz() -> f64 {
    DEFAULT_SWEEP_MAX_HZ
}

fn default_true() -> bool {
    true
}

fn default_compare_mode() -> i32 {
    2
}

/// Mains/sub crossover choices matching Setup's ComboBox:
/// 0 = already in the chain, 1..=7 = 50 / 60 / 70 / 80 / 90 / 100 / 120 Hz.
pub const CROSSOVERS: [Option<f64>; 8] =
    [None, Some(50.0), Some(60.0), Some(70.0), Some(80.0), Some(90.0), Some(100.0), Some(120.0)];
pub const MIC_POINTS: [usize; 3] = [1, 3, 5];
pub const MIC_SPACING_M: [f64; 3] = [0.2, 0.3, 0.45];
pub const COUNTDOWN_S: [u32; 3] = [0, 3, 5];

impl Settings {
    /// Index into [`CROSSOVERS`] (and the Setup ComboBox), migrating legacy `crossover_index`
    /// values cleanly when `crossover_hz` is absent.
    pub fn crossover_ui_index(&self) -> i32 {
        if let Some(hz) = self.crossover_hz {
            if hz <= 0 {
                return 0;
            }
            if let Some(i) = Self::index_for_crossover_hz(hz as f64) {
                return i;
            }
            // Snap any custom/unknown Hz to the nearest standard step.
            return CROSSOVERS
                .iter()
                .enumerate()
                .filter_map(|(i, f)| f.map(|v| (i, (v - hz as f64).abs())))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(4, |(i, _)| i as i32);
        }
        match self.crossover_index.clamp(0, 4) {
            0 => 0,
            1 => 2, // 60 Hz
            2 => 4, // 80 Hz
            3 => 6, // 100 Hz
            _ => 7, // 120 Hz
        }
    }

    #[cfg(test)]
    pub fn set_crossover_ui_index(&mut self, index: i32) {
        let idx = index.clamp(0, (CROSSOVERS.len() - 1) as i32) as usize;
        self.crossover_auto = false;
        match CROSSOVERS[idx] {
            None => {
                self.crossover_hz = Some(0);
                self.crossover_index = 0;
            }
            Some(hz) => {
                self.crossover_hz = Some(hz.round() as i32);
                self.crossover_index = match hz.round() as i32 {
                    ..=65 => 1,
                    66..=89 => 2,
                    90..=110 => 3,
                    _ => 4,
                };
            }
        }
    }

    /// Set exact crossover frequency (`None` = In the chain, `Some(hz)` = 30–200 Hz) and disable Auto.
    pub fn set_crossover_hz(&mut self, hz: Option<f64>) {
        self.crossover_auto = false;
        match hz {
            None => {
                self.crossover_hz = Some(0);
                self.crossover_index = 0;
            }
            Some(f) => {
                let v = clamp_crossover_hz(f) as i32;
                self.crossover_hz = Some(v);
                self.crossover_index = match v {
                    ..=65 => 1,
                    66..=89 => 2,
                    90..=110 => 3,
                    _ => 4,
                };
            }
        }
    }

    /// Enable or disable automatic crossover selection per position.
    pub fn set_crossover_auto(&mut self, auto: bool) {
        self.crossover_auto = auto;
        if auto && self.crossover_hz().is_none() {
            self.crossover_hz = Some(80);
            self.crossover_index = 2;
        }
    }

    /// UI index for a virtual crossover frequency in Hz (1..=7), if it matches a step in [`CROSSOVERS`].
    pub fn index_for_crossover_hz(hz: f64) -> Option<i32> {
        CROSSOVERS.iter().position(|f| f.is_some_and(|v| (v - hz).abs() < 0.5)).map(|i| i as i32)
    }

    pub fn crossover_hz(&self) -> Option<f64> {
        if let Some(hz) = self.crossover_hz {
            if hz <= 0 {
                return None;
            }
            return Some(clamp_crossover_hz(hz as f64));
        }
        CROSSOVERS[self.crossover_ui_index() as usize]
    }

    pub fn mic_points(&self) -> usize {
        MIC_POINTS[self.mic_points_index.clamp(0, 2) as usize]
    }

    pub fn mic_spacing_m(&self) -> f64 {
        MIC_SPACING_M[self.mic_spacing_index.clamp(0, 2) as usize]
    }

    pub fn countdown_s(&self) -> u32 {
        COUNTDOWN_S[self.countdown_index.clamp(0, 2) as usize]
    }

    pub fn sweep_limits(&self) -> SweepFreqLimits {
        SweepFreqLimits { min_hz: self.sweep_min_hz, max_hz: self.sweep_max_hz }.sanitized()
    }

    pub fn rating_limits(&self) -> RatingFreqLimits {
        RatingFreqLimits { min_hz: self.rating_min_hz, max_hz: self.rating_max_hz }.sanitized()
    }

    pub fn plan_settings(&self) -> PlanSettings {
        PlanSettings { level_dbfs: self.level_dbfs, sweep: self.sweep_limits().to_sweep_spec(), ..Default::default() }
    }

    /// Room temperature, °C, if a sensible one was typed. Supports math expressions (e.g.
    /// `"20 + 2"`, `"(72 - 32) * 5 / 9"`) and explicit Fahrenheit (`"72 F"`, `"72°F"`).
    /// A bare number is interpreted as °F when `imperial` is true, °C otherwise.
    pub fn temperature_c(&self) -> Option<f64> {
        parse_temperature_c_default(&self.temperature, self.imperial)
    }

    fn path() -> Option<PathBuf> {
        crate::storage::file("settings.json")
    }

    pub fn load() -> Self {
        let Some(p) = Self::path() else { return Self::default() };
        let Ok(raw) = std::fs::read_to_string(&p) else { return Self::default() };
        let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        match serde_json::from_str(trimmed) {
            Ok(s) => s,
            Err(_) => {
                // Quarantine an unreadable settings file so a subsequent click cannot overwrite it.
                let mut bad = p.as_os_str().to_os_string();
                bad.push(".bad");
                let _ = std::fs::rename(&p, PathBuf::from(bad));
                Self::default()
            }
        }
    }

    pub fn load_from(path: &std::path::Path) -> Result<Self, String> {
        let raw =
            std::fs::read_to_string(path).map_err(|e| format!("could not read settings {}: {e}", path.display()))?;
        let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        serde_json::from_str(trimmed).map_err(|e| format!("invalid settings {}: {e}", path.display()))
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Ok(json) = serde_json::to_string_pretty(self) {
            enqueue_save(path, json);
        }
    }
}

struct PendingSave {
    latest: Option<(PathBuf, String)>,
    deadline: std::time::Instant,
    flush: bool,
    writing: bool,
}

fn save_queue() -> &'static (std::sync::Mutex<PendingSave>, std::sync::Condvar) {
    static QUEUE: std::sync::OnceLock<(std::sync::Mutex<PendingSave>, std::sync::Condvar)> = std::sync::OnceLock::new();
    QUEUE.get_or_init(|| {
        (
            std::sync::Mutex::new(PendingSave {
                latest: None,
                deadline: std::time::Instant::now(),
                flush: false,
                writing: false,
            }),
            std::sync::Condvar::new(),
        )
    })
}

fn write_atomic(path: &std::path::Path, json: &str) {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);
    if std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn saver_running() -> &'static std::sync::atomic::AtomicBool {
    static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    &RUNNING
}

fn ensure_saver_thread() -> bool {
    static STARTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STARTED.get_or_init(|| {
        let res = std::thread::Builder::new().name("settings-save".into()).spawn(|| {
            saver_running().store(true, std::sync::atomic::Ordering::Release);
            let (lock, cv) = save_queue();
            loop {
                let job = {
                    let mut st = lock.lock().unwrap();
                    loop {
                        if st.latest.is_some() {
                            let now = std::time::Instant::now();
                            if st.flush || now >= st.deadline {
                                st.writing = true;
                                st.flush = false;
                                break st.latest.take();
                            }
                            let wait = st.deadline.saturating_duration_since(now);
                            let (guard, _) = cv.wait_timeout(st, wait).unwrap();
                            st = guard;
                        } else {
                            st.flush = false;
                            st = cv.wait(st).unwrap();
                        }
                    }
                };
                if let Some((path, json)) = job {
                    write_atomic(&path, &json);
                }
                let mut st = lock.lock().unwrap();
                st.writing = false;
                cv.notify_all();
            }
        });
        res.is_ok()
    })
}

fn enqueue_save(path: PathBuf, json: String) {
    if !ensure_saver_thread() {
        write_atomic(&path, &json);
        return;
    }
    let (lock, cv) = save_queue();
    let mut st = lock.lock().unwrap();
    st.latest = Some((path, json));
    st.deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
    cv.notify_all();
}

/// Flush any debounced `settings.json` write synchronously before exit.
pub fn flush_saves() {
    let (lock, cv) = save_queue();
    let mut st = lock.lock().unwrap();
    if st.latest.is_none() && !st.writing {
        return;
    }
    if !saver_running().load(std::sync::atomic::Ordering::Acquire) {
        if let Some((path, json)) = st.latest.take() {
            drop(st);
            write_atomic(&path, &json);
        }
        return;
    }
    st.flush = true;
    cv.notify_all();
    while st.latest.is_some() || st.writing {
        st = cv.wait(st).unwrap();
    }
}

/// Parse a typed room temperature into °C (`-10..=45 °C`). Supports arithmetic expressions and
/// optional `°C`/`C` or `°F`/`F` suffixes. Bare numbers default to °C.
#[cfg(test)]
pub fn parse_temperature_c(text: &str) -> Option<f64> {
    parse_temperature_c_default(text, false)
}

/// Parse a typed room temperature into °C (`-10..=45 °C`), interpreting bare numbers as °F when
/// `default_fahrenheit` is true.
pub fn parse_temperature_c_default(text: &str, default_fahrenheit: bool) -> Option<f64> {
    let raw = text.trim();
    if raw.is_empty() {
        return None;
    }
    let lower = raw.to_lowercase();
    let (expr, is_f) = if let Some(rest) = lower.strip_suffix("°f").or_else(|| lower.strip_suffix('f')) {
        (rest.trim(), true)
    } else if let Some(rest) = lower.strip_suffix("°c").or_else(|| lower.strip_suffix('c')) {
        (rest.trim(), false)
    } else {
        (lower.trim_end_matches('°').trim(), default_fahrenheit)
    };
    let v = sph_core::units::eval_number(expr)?;
    let c = if is_f { (v - 32.0) * 5.0 / 9.0 } else { v };
    (-10.0..=45.0).contains(&c).then_some(c)
}

/// Format a Celsius temperature for the room-temperature field in °C or °F.
pub fn format_temperature(c: f64, imperial: bool) -> String {
    if imperial {
        format!("{:.0}", (c * 9.0 / 5.0 + 32.0).round())
    } else if (c - c.round()).abs() < 0.05 {
        format!("{:.0}", c.round())
    } else {
        format!("{c:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_crossover_is_80_hz() {
        let s = Settings::default();
        assert_eq!(s.crossover_ui_index(), 4);
        assert_eq!(s.crossover_hz(), Some(80.0));
    }

    #[test]
    fn migrates_legacy_crossover_index_without_crossover_hz() {
        let cases = [(0, None), (1, Some(60.0)), (2, Some(80.0)), (3, Some(100.0)), (4, Some(120.0))];
        for (legacy, expected) in cases {
            let json = format!(r#"{{"crossover_index": {legacy}}}"#);
            let s: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(s.crossover_hz(), expected, "legacy {legacy}");
        }
    }

    #[test]
    fn round_trips_all_crossover_steps() {
        for (idx, expected) in CROSSOVERS.iter().enumerate() {
            let mut s = Settings::default();
            s.set_crossover_ui_index(idx as i32);
            let json = serde_json::to_string(&s).unwrap();
            let back: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(back.crossover_ui_index(), idx as i32);
            assert_eq!(back.crossover_hz(), *expected);
        }
    }

    #[test]
    fn round_trips_stereo_sub_modes() {
        let mut s = Settings::default();
        s.stereo_sub.insert("dev:a".into(), StereoSubKind::Combined);
        s.stereo_sub.insert("dev:b".into(), StereoSubKind::Separated);
        let json = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.stereo_sub.get("dev:a"), Some(&StereoSubKind::Combined));
        assert_eq!(back.stereo_sub.get("dev:b"), Some(&StereoSubKind::Separated));
        // Old settings JSON without `stereo_sub` still deserializes cleanly.
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.stereo_sub.is_empty());
    }

    #[test]
    fn parses_temperature_expressions_and_fahrenheit() {
        assert!((parse_temperature_c("20 + 2").unwrap() - 22.0).abs() < 1e-12);
        assert!((parse_temperature_c("68 F").unwrap() - 20.0).abs() < 1e-9);
        assert!((parse_temperature_c("77°F").unwrap() - 25.0).abs() < 1e-9);
        assert!((parse_temperature_c("(72 - 32) * 5 / 9").unwrap() - 22.2222222222).abs() < 1e-6);
        assert_eq!(parse_temperature_c(""), None);
    }

    #[test]
    fn legacy_settings_default_include_image_and_compare_mode() {
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.include_image);
        assert_eq!(legacy.compare_mode, 2);
        assert_eq!(legacy.countdown_s(), 0);
        assert!(!legacy.setup_collapsed);
        assert!(!legacy.show_advanced_results);

        let custom = Settings {
            include_image: false,
            compare_mode: 1,
            countdown_index: 2,
            setup_collapsed: true,
            show_advanced_results: true,
            ..Default::default()
        };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert!(!back.include_image);
        assert_eq!(back.compare_mode, 1);
        assert_eq!(back.countdown_s(), 5);
        assert!(back.setup_collapsed);
        assert!(back.show_advanced_results);
    }

    #[test]
    fn round_trips_custom_crossover_auto_and_filter_mode() {
        let mut s = Settings::default();
        s.set_crossover_hz(Some(75.0));
        s.crossover_mode = CrossoverFilterMode::MainsFullRange;
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.crossover_hz(), Some(75.0));
        assert!(!back.crossover_auto);
        assert_eq!(back.crossover_mode, CrossoverFilterMode::MainsFullRange);

        s.set_crossover_hz(None);
        assert_eq!(s.crossover_hz(), None);
        s.set_crossover_auto(true);
        assert!(s.crossover_auto);
        assert_eq!(s.crossover_hz(), Some(80.0));
    }

    #[test]
    fn round_trips_and_defaults_frequency_limits() {
        // Legacy settings JSON without frequency limit fields defaults cleanly.
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.sweep_limits().is_default());
        assert!(legacy.rating_limits().is_auto());
        let ps = legacy.plan_settings();
        assert_eq!(ps.sweep.f_start, 10.0);
        assert_eq!(ps.sweep.f_end, 20_000.0);

        let custom = Settings {
            sweep_min_hz: 45.0,
            sweep_max_hz: 16_000.0,
            rating_min_hz: Some(50.0),
            rating_max_hz: Some(10_000.0),
            ..Default::default()
        };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert_eq!(back.sweep_limits(), SweepFreqLimits::new(45.0, 16_000.0));
        assert_eq!(back.rating_limits(), RatingFreqLimits::new(Some(50.0), Some(10_000.0)));
        let ps2 = back.plan_settings();
        assert_eq!(ps2.sweep.f_start, 45.0);
        assert_eq!(ps2.sweep.f_end, 16_000.0);

        // Corrupted JSON (inverted/negative values) sanitizes safely.
        let bad: Settings = serde_json::from_str(
            r#"{"sweep_min_hz": 5000.0, "sweep_max_hz": 100.0, "rating_min_hz": 2000.0, "rating_max_hz": 50.0}"#,
        )
        .unwrap();
        assert!(bad.sweep_limits().validate().is_ok());
        assert!(bad.rating_limits().validate().is_ok());
    }

    #[test]
    fn round_trips_and_defaults_measure_rail_layout_and_temperature() {
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.measure_setup_rail_open);
        assert_eq!(legacy.measure_setup_width, 318.0);
        assert_eq!(legacy.measure_positions_width, 296.0);

        let custom = Settings {
            measure_setup_rail_open: false,
            measure_setup_width: 350.0,
            measure_positions_width: 260.0,
            imperial: true,
            temperature: "68".into(),
            ..Default::default()
        };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert!(!back.measure_setup_rail_open);
        assert_eq!(back.measure_setup_width, 350.0);
        assert_eq!(back.measure_positions_width, 260.0);
        assert!((back.temperature_c().unwrap() - 20.0).abs() < 0.05);
        assert_eq!(format_temperature(20.0, true), "68");
        assert_eq!(format_temperature(20.0, false), "20");
    }
}
