//! Self-contained printable HTML5 Setup Sheet and plain-text / Markdown clipboard checklist.

use super::model::SetupSheetData;
use super::svg::escape_xml;
use std::fmt::Write as _;

/// Format a crisp, scannable plain-text / Markdown checklist ready for phone Notes, chat, or forums.
pub fn render_text_checklist(d: &SetupSheetData) -> String {
    let mut out = String::with_capacity(2048);
    let _ = writeln!(out, "# SweepSpot Room Setup Sheet");
    let _ = writeln!(out, "Room: {} | {}", d.room_dims_text, d.room_arch_text);
    let _ = writeln!(out, "Placement Score: {:.0}/100 ({})", d.score, d.verdict);
    if !d.compare_delta_text.is_empty() {
        let _ = writeln!(out, "Compare: {}", d.compare_delta_text);
    }
    if !d.triangle_summary.is_empty() {
        let _ = writeln!(out, "Triangle: {}", d.triangle_summary);
    }
    if !d.acoustics_summary.is_empty() {
        let _ = writeln!(out, "3D Acoustics: {}", d.acoustics_summary);
    }
    if !d.move_steps.is_empty() {
        let ref_name = d.compare_name.as_deref().unwrap_or("Reference A");
        let _ = writeln!(out, "\n## Move Checklist (from \"{ref_name}\")");
        for m in &d.move_steps {
            let _ = writeln!(out, "- [ ] {}: move {} ({} total)", m.name, m.instruction, m.total_dist);
        }
    }
    let _ = writeln!(out, "\n## Tape-Measure Placement ({})", d.units_label);
    let _ = writeln!(out, "(Mains = front baffle / tweeter · Subs = cabinet centre · Seat = ears)");
    for p in &d.placements {
        let _ = writeln!(out, "- [ ] {} [{}] — {} | {}", p.name, p.tag, p.wall_side, p.wall_fb);
        let _ = writeln!(out, "      Height: {} | Aim: {} | To seat: {}", p.height_note, p.aim_note, p.seat_dist);
        if !p.extra_note.is_empty() {
            let _ = writeln!(out, "      Note: {}", p.extra_note);
        }
    }
    write_text_treatment_and_hw(&mut out, d);
    out
}

fn write_text_treatment_and_hw(out: &mut String, d: &SetupSheetData) {
    if !d.treatments.is_empty() {
        let _ = writeln!(out, "\n## Acoustic Treatment — Shopping & Mounting");
        for s in &d.shopping_list {
            let _ = writeln!(out, "- {s}");
        }
        let _ = writeln!(out);
        for t in &d.treatments {
            let _ = writeln!(out, "- [ ] [{}] {} ({})", t.tag, t.name, t.size_text);
            let _ = writeln!(out, "      Where: {} | Mount: {}", t.location_text, t.mount_text);
        }
    }
    if !d.crossover_text.is_empty() || !d.sub_rows.is_empty() || !d.receiver_rows.is_empty() {
        let _ = writeln!(out, "\n## Receiver & Subwoofer Settings ({})", d.hardware_source);
        if !d.crossover_text.is_empty() {
            let _ = writeln!(out, "Crossover: {}", d.crossover_text);
        }
        for s in &d.sub_rows {
            let _ = writeln!(
                out,
                "- [ ] {}: delay {} | phase {} | level {} ({})",
                s.label, s.delay_text, s.phase_text, s.gain_text, s.avr_text
            );
        }
        if !d.receiver_rows.is_empty() {
            let _ = writeln!(out, "\nChannel settings:");
            for r in &d.receiver_rows {
                if d.receiver_has_distances {
                    let _ = writeln!(out, "- {}: dist {} | delay {} | trim {}", r.label, r.distance, r.delay, r.trim);
                } else {
                    let _ = writeln!(out, "- {}: delay {} | trim {}", r.label, r.delay, r.trim);
                }
            }
        }
    }
    if let Some(eq) = &d.eq {
        let bypass = if eq.bypassed { " [BYPASSED]" } else { "" };
        let _ = writeln!(out, "\n## Equalisation — {} ({}){bypass}", eq.source_name, eq.mode_label);
        let _ = writeln!(out, "Preamp: {}", eq.preamp_text);
        for cs in &eq.channel_settings {
            let _ = writeln!(out, "- Channel: {cs}");
        }
        for b in &eq.bands {
            if b.scope.is_empty() {
                let _ = writeln!(
                    out,
                    "- Band {:>2} | {:<3} | {:>8} | {:>7} | {}",
                    b.index, b.kind_code, b.freq_text, b.gain_text, b.q_text
                );
            } else {
                let _ = writeln!(
                    out,
                    "- Band {:>2} | {} | {:<3} | {:>8} | {:>7} | {}",
                    b.index, b.scope, b.kind_code, b.freq_text, b.gain_text, b.q_text
                );
            }
        }
    }
}

fn score_hex(score: f64) -> &'static str {
    if score >= 75.0 {
        "#16a34a"
    } else if score >= 50.0 {
        "#d97706"
    } else {
        "#dc2626"
    }
}

const SHEET_CSS: &str = r#"
  :root { --bg:#f8fafc; --card:#fff; --sunken:#f1f5f9; --line:#e2e8f0; --text:#0f172a; --muted:#475569; --faint:#64748b; --accent:#2563eb; --green:#16a34a; --amber:#d97706; }
  body.dark { --bg:#141414; --card:#1e1e1e; --sunken:#262626; --line:#333333; --text:#f2f2f2; --muted:#a8a8a8; --faint:#858585; --accent:#3b82f6; --green:#22c55e; --amber:#f59e0b; }
  * { box-sizing:border-box; }
  body { margin:0; padding:24px 18px 40px; background:var(--bg); color:var(--text); font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif; line-height:1.45; }
  .wrap { max-width:980px; margin:0 auto; display:flex; flex-direction:column; gap:16px; }
  .toolbar { display:flex; flex-wrap:wrap; align-items:center; justify-content:space-between; gap:10px; background:var(--card); border:1px solid var(--line); border-radius:12px; padding:10px 14px; }
  .toolbar-btns { display:flex; flex-wrap:wrap; gap:8px; }
  button { border:1px solid var(--line); background:var(--sunken); color:var(--text); border-radius:8px; padding:7px 13px; font-size:13px; font-weight:650; cursor:pointer; }
  button.primary { background:var(--accent); border-color:var(--accent); color:#fff; }
  button:hover { filter:brightness(1.06); }
  .card { background:var(--card); border:1px solid var(--line); border-radius:12px; padding:16px 18px; }
  .header { display:flex; flex-wrap:wrap; align-items:center; justify-content:space-between; gap:14px; }
  h1 { margin:0; font-size:21px; font-weight:800; letter-spacing:-0.02em; }
  h2 { margin:0 0 10px; font-size:12px; font-weight:800; letter-spacing:0.08em; text-transform:uppercase; color:var(--muted); }
  .sub { color:var(--muted); font-size:13px; margin-top:3px; }
  .score-box { display:flex; align-items:center; gap:12px; padding:8px 14px; border-radius:10px; background:var(--sunken); border:1px solid var(--line); }
  .score-num { font-size:28px; font-weight:850; line-height:1; }
  .chips { display:flex; flex-wrap:wrap; gap:6px; margin-top:10px; }
  .chip { font-size:11.5px; font-weight:650; padding:4px 9px; border-radius:6px; background:var(--sunken); border:1px solid var(--line); color:var(--text); }
  .chip.amber { border-color:var(--amber); color:var(--amber); }
  .chip.green { border-color:var(--green); color:var(--green); }
  .svg-wrap { display:flex; justify-content:center; overflow-x:auto; }
  .svg-wrap svg { max-width:100%; height:auto; display:block; }
  body:not(.dark) .svg-dark { display:none; }
  body.dark .svg-light { display:none; }
  table { width:100%; border-collapse:collapse; font-size:13px; }
  th { text-align:left; font-size:11px; text-transform:uppercase; letter-spacing:0.06em; color:var(--faint); padding:6px 8px; border-bottom:1px solid var(--line); }
  td { padding:8px; border-bottom:1px solid var(--line); vertical-align:top; }
  tr:last-child td { border-bottom:none; }
  .dot { display:inline-block; width:9px; height:9px; border-radius:50%; margin-right:7px; vertical-align:middle; }
  .tag { display:inline-block; font-size:10.5px; font-weight:800; padding:1px 6px; border-radius:4px; background:var(--sunken); border:1px solid var(--line); margin-left:5px; color:var(--muted); }
  .muted { color:var(--muted); font-size:12px; }
  .mono { font-variant-numeric:tabular-nums; font-weight:650; }
  .move-card { border-color:var(--amber); }
  .check-list { list-style:none; padding:0; margin:0; display:flex; flex-direction:column; gap:7px; }
  .check-list li { display:flex; align-items:baseline; gap:8px; font-size:13.5px; }
  .box { display:inline-block; width:13px; height:13px; border:1.6px solid var(--muted); border-radius:3px; flex:none; transform:translateY(2px); }
  .foot { text-align:center; color:var(--faint); font-size:11.5px; margin-top:4px; }
  @media print {
    body, body.dark { --bg:#fff; --card:#fff; --sunken:#f8fafc; --line:#cbd5e1; --text:#0f172a; --muted:#334155; --faint:#475569; padding:0; background:#fff; }
    .toolbar { display:none !important; }
    .svg-dark { display:none !important; }
    .svg-light { display:block !important; }
    .card { break-inside:avoid; box-shadow:none; border-color:#cbd5e1; }
  }"#;

fn write_html_header(html: &mut String, d: &SetupSheetData, start_dark: bool) {
    let body_cls = if start_dark { " class=\"dark\"" } else { "" };
    let _ = writeln!(
        html,
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>SweepSpot Setup Sheet — {}</title>
<style>{SHEET_CSS}</style>
</head>
<body{body_cls}>
<div class="wrap">
  <div class="toolbar">
    <div><strong>SweepSpot</strong> <span class="muted">· Room Setup Sheet ({})</span></div>
    <div class="toolbar-btns">
      <button class="primary" onclick="window.print()">Print / Save PDF</button>
      <button onclick="copyChecklist(this)">Copy Checklist</button>
      <button onclick="document.body.classList.toggle('dark')">Toggle Light / Dark</button>
    </div>
  </div>
  <div class="card">
    <div class="header">
      <div><h1>Room Setup Sheet</h1><div class="sub">{} · {}</div></div>
      <div class="score-box"><div class="score-num" style="color:{}">{:.0}</div><div><div style="font-weight:750;font-size:14px;">{}</div><div class="muted">of 100</div></div></div>
    </div>
    <div class="chips">"#,
        escape_xml(&d.room_dims_text),
        escape_xml(&d.units_label),
        escape_xml(&d.room_dims_text),
        escape_xml(&d.room_arch_text),
        score_hex(d.score),
        d.score,
        escape_xml(&d.verdict),
    );
    if !d.compare_delta_text.is_empty() {
        let _ = writeln!(html, r#"      <span class="chip amber">{}</span>"#, escape_xml(&d.compare_delta_text));
    }
    if !d.triangle_summary.is_empty() {
        let _ = writeln!(html, r#"      <span class="chip">{}</span>"#, escape_xml(&d.triangle_summary));
    }
    if !d.acoustics_summary.is_empty() {
        let _ = writeln!(html, r#"      <span class="chip">{}</span>"#, escape_xml(&d.acoustics_summary));
    }
    for part in &d.score_parts {
        if let Some(v) = part.value {
            if part.detail.is_empty() {
                let _ = writeln!(html, r#"      <span class="chip">{}: {:.0}</span>"#, escape_xml(&part.label), v);
            } else {
                let _ = writeln!(
                    html,
                    r#"      <span class="chip">{}: {:.0} ({})</span>"#,
                    escape_xml(&part.label),
                    v,
                    escape_xml(&part.detail),
                );
            }
        }
    }
    let _ = writeln!(html, "    </div>\n  </div>");
}

fn write_html_moves_and_placements(html: &mut String, d: &SetupSheetData) {
    if !d.move_steps.is_empty() {
        let ref_name = escape_xml(d.compare_name.as_deref().unwrap_or("Reference A"));
        let _ = writeln!(
            html,
            r#"  <div class="card move-card"><h2>Move Checklist — From &ldquo;{ref_name}&rdquo;</h2><ul class="check-list">"#
        );
        for m in &d.move_steps {
            let _ = writeln!(
                html,
                r#"      <li><span class="box"></span><span><span class="dot" style="background:{}"></span><strong>{}</strong>: move {} <span class="muted">({} total)</span></span></li>"#,
                m.color.0,
                escape_xml(&m.name),
                escape_xml(&m.instruction),
                escape_xml(&m.total_dist)
            );
        }
        let _ = writeln!(html, "    </ul>\n  </div>");
    }
    let _ = writeln!(
        html,
        r#"  <div class="card"><h2>Speakers, Subwoofers &amp; Listening Seat</h2>
    <table><thead><tr><th>Item</th><th>Nearest Side Wall</th><th>Front / Back Wall</th><th>Height &amp; Mount</th><th>Aim / Facing</th><th>To Seat</th></tr></thead><tbody>"#
    );
    for p in &d.placements {
        let extra = if p.extra_note.is_empty() {
            String::new()
        } else {
            format!(r#"<div class="muted">{}</div>"#, escape_xml(&p.extra_note))
        };
        let _ = writeln!(
            html,
            r#"      <tr><td><span class="dot" style="background:{}"></span><strong>{}</strong><span class="tag">{}</span><div class="muted">{}</div>{extra}</td><td class="mono">{}</td><td class="mono">{}</td><td>{}</td><td>{}</td><td class="mono">{}</td></tr>"#,
            p.color.0,
            escape_xml(&p.name),
            escape_xml(&p.tag),
            escape_xml(&p.kind_label),
            escape_xml(&p.wall_side),
            escape_xml(&p.wall_fb),
            escape_xml(&p.height_note),
            escape_xml(&p.aim_note),
            escape_xml(&p.seat_dist),
        );
    }
    let _ = writeln!(html, "    </tbody></table>\n  </div>");
}

fn write_html_treatments_and_hw(html: &mut String, d: &SetupSheetData) {
    if !d.treatments.is_empty() {
        let _ = writeln!(
            html,
            r#"  <div class="card"><h2>Acoustic Treatment — Shopping &amp; Mounting</h2><div class="chips" style="margin:0 0 12px;">"#
        );
        for s in &d.shopping_list {
            let _ = writeln!(html, r#"      <span class="chip green">{}</span>"#, escape_xml(s));
        }
        let _ = writeln!(
            html,
            r#"    </div><table><thead><tr><th>Tag &amp; Name</th><th>Size &amp; Type</th><th>Wall / Position</th><th>Mounting Height &amp; Gap</th></tr></thead><tbody>"#
        );
        for t in &d.treatments {
            let _ = writeln!(
                html,
                r#"      <tr><td><span class="tag" style="margin:0 6px 0 0;color:var(--green);">{}</span><strong>{}</strong></td><td>{}<div class="muted">{}</div></td><td class="mono">{}</td><td>{}</td></tr>"#,
                escape_xml(&t.tag),
                escape_xml(&t.name),
                escape_xml(&t.size_text),
                escape_xml(&t.material_text),
                escape_xml(&t.location_text),
                escape_xml(&t.mount_text)
            );
        }
        let _ = writeln!(html, "    </tbody></table>\n  </div>");
    }
    if d.crossover_text.is_empty() && d.sub_rows.is_empty() && d.receiver_rows.is_empty() && d.eq.is_none() {
        return;
    }
    let _ = writeln!(
        html,
        r#"  <div class="card"><h2>Hardware, Subwoofer &amp; DSP Settings <span class="tag">{}</span></h2>"#,
        escape_xml(&d.hardware_source)
    );
    if !d.crossover_text.is_empty() {
        let _ = writeln!(
            html,
            r#"    <p style="margin:0 0 10px;"><strong>Crossover:</strong> <span class="mono">{}</span></p>"#,
            escape_xml(&d.crossover_text)
        );
    }
    if !d.sub_rows.is_empty() {
        let _ = writeln!(
            html,
            r#"    <table style="margin-bottom:12px;"><thead><tr><th>Subwoofer</th><th>Delay</th><th>Phase</th><th>Level</th><th>AVR Distance Equivalent</th></tr></thead><tbody>"#
        );
        for s in &d.sub_rows {
            let _ = writeln!(
                html,
                r#"      <tr><td><span class="dot" style="background:{}"></span><strong>{}</strong></td><td class="mono">{}</td><td class="mono">{}</td><td class="mono">{}</td><td class="muted">{}</td></tr>"#,
                s.color.0,
                escape_xml(&s.label),
                escape_xml(&s.delay_text),
                escape_xml(&s.phase_text),
                escape_xml(&s.gain_text),
                escape_xml(&s.avr_text)
            );
        }
        let _ = writeln!(html, "    </tbody></table>");
    }
    if !d.receiver_rows.is_empty() {
        let dist_th = if d.receiver_has_distances { "<th>Distance</th>" } else { "" };
        let _ = writeln!(
            html,
            r#"    <table style="margin-bottom:12px;"><thead><tr><th>Receiver Channel</th>{dist_th}<th>Delay</th><th>Trim</th></tr></thead><tbody>"#
        );
        for r in &d.receiver_rows {
            let dist_td = if d.receiver_has_distances {
                format!(r#"<td class="mono">{}</td>"#, escape_xml(&r.distance))
            } else {
                String::new()
            };
            let _ = writeln!(
                html,
                r#"      <tr><td><strong>{}</strong></td>{dist_td}<td class="mono">{}</td><td class="mono">{}</td></tr>"#,
                escape_xml(&r.label),
                escape_xml(&r.delay),
                escape_xml(&r.trim)
            );
        }
        let _ = writeln!(html, "    </tbody></table>");
    }
    if let Some(eq) = &d.eq {
        let bypass = if eq.bypassed { " (Bypassed)" } else { "" };
        let _ = writeln!(
            html,
            r#"    <p style="margin:6px 0 8px;"><strong>Equalisation:</strong> {} · {} · Preamp <span class="mono">{}</span>{bypass}</p>"#,
            escape_xml(&eq.source_name),
            escape_xml(&eq.mode_label),
            escape_xml(&eq.preamp_text)
        );
        if !eq.channel_settings.is_empty() {
            let _ = writeln!(html, r#"    <div class="chips" style="margin:0 0 10px;">"#);
            for cs in &eq.channel_settings {
                let _ = writeln!(html, r#"      <span class="chip">{}</span>"#, escape_xml(cs));
            }
            let _ = writeln!(html, "    </div>");
        }
        if !eq.bands.is_empty() {
            let _ = writeln!(
                html,
                r#"    <table><thead><tr><th>Band</th><th>Channel</th><th>Type</th><th>Frequency</th><th>Gain</th><th>Q</th></tr></thead><tbody>"#
            );
            for b in &eq.bands {
                let scope = if b.scope.is_empty() { "All" } else { &b.scope };
                let _ = writeln!(
                    html,
                    r#"      <tr><td class="mono">#{}</td><td>{}</td><td class="mono">{}</td><td class="mono">{}</td><td class="mono">{}</td><td class="mono">{}</td></tr>"#,
                    b.index,
                    escape_xml(scope),
                    escape_xml(&b.kind_code),
                    escape_xml(&b.freq_text),
                    escape_xml(&b.gain_text),
                    escape_xml(&b.q_text)
                );
            }
            let _ = writeln!(html, "    </tbody></table>");
        }
    }
    let _ = writeln!(html, "  </div>");
}

/// Escape JSON text for safe embedding inside an HTML `<script>` element so sequences like
/// `</script>`, `<!--`, and JS line separators cannot break out of the script tag or string literal.
fn escape_json_for_html_script(json: String) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// Render a self-contained offline HTML5 Setup Sheet with embedded light & dark vector SVG blueprints.
pub fn render_html(d: &SetupSheetData, svg_light: &str, svg_dark: &str, start_dark: bool) -> String {
    let checklist_js =
        escape_json_for_html_script(serde_json::to_string(&render_text_checklist(d)).unwrap_or_else(|_| "\"\"".into()));
    let mut html = String::with_capacity(24 * 1024);
    write_html_header(&mut html, d, start_dark);
    let _ = writeln!(
        html,
        r#"  <div class="card"><h2>Tape-Measure Floor Plan Blueprint</h2><div class="svg-wrap svg-light">{svg_light}</div><div class="svg-wrap svg-dark">{svg_dark}</div></div>"#
    );
    write_html_moves_and_placements(&mut html, d);
    write_html_treatments_and_hw(&mut html, d);
    let _ = writeln!(
        html,
        r#"  <div class="foot">Generated offline by SweepSpot · Reference points: Main speakers = front baffle centre (tweeter), Subwoofers = cabinet centre, Seat = listener's ears.</div>
</div>
<script>
const CHECKLIST = {checklist_js};
function copyChecklist(btn) {{
  const done = () => {{
    const orig = btn.textContent; btn.textContent = 'Copied!';
    setTimeout(() => btn.textContent = orig, 1600);
  }};
  const fallback = () => {{
    const ta = document.createElement('textarea');
    ta.value = CHECKLIST;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    try {{ if (document.execCommand('copy')) done(); }} catch (_) {{}}
    document.body.removeChild(ta);
  }};
  if (navigator.clipboard && navigator.clipboard.writeText) {{
    navigator.clipboard.writeText(CHECKLIST).then(done, fallback);
  }} else {{
    fallback();
  }}
}}
</script>
</body>
</html>"#
    );
    html
}
