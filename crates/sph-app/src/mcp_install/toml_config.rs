//! Format-preserving inspect, upsert, and removal helpers for Codex `config.toml`.

use super::toml_parse::{self, InlineTableSpan, Node, Removal, Table, TomlVal};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct McpTomlEntry {
    pub command: Option<String>,
    /// `Some(vec)` only when `args` is present and every element is a TOML string.
    pub args: Option<Vec<String>>,
}

impl McpTomlEntry {
    pub(super) fn matches(&self, expected_prog: &str, expected_args: &[String]) -> bool {
        self.command.as_deref() == Some(expected_prog) && self.args.as_deref() == Some(expected_args)
    }
}

pub(super) fn inspect_mcp_server(raw: &str) -> Result<Option<McpTomlEntry>, String> {
    let text = strip_bom(raw);
    if text.trim().is_empty() {
        return Ok(None);
    }
    let doc = toml_parse::parse_document(text)?;
    let Some(servers) = doc.root.children.get("mcp_servers") else {
        return Ok(None);
    };
    let Node::Table(servers_tbl) = servers else {
        return Err("'mcp_servers' must be a TOML table".into());
    };
    let Some(entry_node) = servers_tbl.children.get("sweepspot") else {
        return Ok(None);
    };
    let Node::Table(entry_tbl) = entry_node else {
        return Err("'mcp_servers.sweepspot' must be a TOML table".into());
    };
    let command = match entry_tbl.children.get("command") {
        Some(Node::Value(TomlVal::Str(s))) => Some(s.clone()),
        _ => None,
    };
    let args = match entry_tbl.children.get("args") {
        Some(Node::Value(TomlVal::Array(items))) => {
            let mut out = Vec::with_capacity(items.len());
            let mut all_str = true;
            for item in items {
                match item {
                    TomlVal::Str(s) => out.push(s.clone()),
                    _ => {
                        all_str = false;
                        break;
                    }
                }
            }
            if all_str {
                Some(out)
            } else {
                None
            }
        }
        _ => None,
    };
    Ok(Some(McpTomlEntry { command, args }))
}

pub(super) fn upsert_mcp_server(raw: &str, prog: &str, args: &[String]) -> Result<String, String> {
    let text = strip_bom(raw);
    let out = if text.trim().is_empty() {
        format_section(prog, args)
    } else {
        let doc = toml_parse::parse_document(text)
            .map_err(|e| format!("Refusing to overwrite invalid TOML in Codex config: {e}"))?;
        validate_mcp_target(&doc.root)?;

        // Inline `mcp_servers = { ... }` cannot be extended with `[mcp_servers.sweepspot]`.
        if let Some(inline) = doc.inline_mcp_servers.as_ref() {
            let updated = if !doc.has_sweepspot || inline.entries.iter().any(|(k, _, _)| k == "sweepspot") {
                upsert_into_inline_table(text, inline, prog, args)
            } else {
                let (cleaned, _) = strip_all_sweepspot(text)?;
                let re = toml_parse::parse_document(&cleaned)?;
                let inline2 = re
                    .inline_mcp_servers
                    .as_ref()
                    .ok_or_else(|| "Inline 'mcp_servers' table vanished after cleanup.".to_string())?;
                upsert_into_inline_table(&cleaned, inline2, prog, args)
            };
            toml_parse::parse_document(&updated)
                .map_err(|e| format!("Generated invalid TOML for Codex config: {e}"))?;
            return Ok(updated);
        }

        let (stripped, _) = strip_all_sweepspot(text)?;
        let section = format_section(prog, args);
        let trimmed_end = stripped.trim_end_matches(['\r', '\n']);
        if trimmed_end.is_empty() {
            section
        } else {
            format!("{trimmed_end}\n\n{section}")
        }
    };

    toml_parse::parse_document(&out).map_err(|e| format!("Generated invalid TOML for Codex config: {e}"))?;
    Ok(out)
}

pub(super) fn remove_mcp_server(raw: &str) -> Result<(String, bool), String> {
    let text = strip_bom(raw);
    if text.trim().is_empty() {
        return Ok((String::new(), false));
    }
    let doc = toml_parse::parse_document(text)
        .map_err(|e| format!("Refusing to modify invalid TOML in Codex config: {e}"))?;
    if !doc.has_sweepspot {
        return Ok((raw.to_string(), false));
    }
    let (out, removed) = strip_all_sweepspot(text)?;
    toml_parse::parse_document(&out).map_err(|e| format!("Generated invalid TOML after removal: {e}"))?;
    Ok((out, removed))
}

fn strip_all_sweepspot(text: &str) -> Result<(String, bool), String> {
    let mut cur = text.to_string();
    let mut removed_any = false;
    loop {
        let doc = toml_parse::parse_document(&cur)?;
        if !doc.has_sweepspot || doc.sweepspot_removals.is_empty() {
            break;
        }
        removed_any = true;
        // Remove inline-table entries one at a time so neighboring commas never collide.
        if let Some(first_inline) = doc.sweepspot_removals.iter().find(|r| matches!(r, Removal::InlineEntry { .. })) {
            let Removal::InlineEntry { entry_start, entry_end, table_open_end, table_close_start } = *first_inline
            else {
                unreachable!()
            };
            let (s, e) = expand_inline_entry_removal(&cur, entry_start, entry_end, table_open_end, table_close_start);
            cur.replace_range(s..e, "");
            continue;
        }
        cur = apply_span_removals(&cur, &doc.sweepspot_removals);
        break;
    }
    Ok((cur, removed_any))
}

fn validate_mcp_target(root: &Table) -> Result<(), String> {
    if let Some(servers) = root.children.get("mcp_servers") {
        if !matches!(servers, Node::Table(_)) {
            return Err("'mcp_servers' in Codex config is not a TOML table.".into());
        }
    }
    Ok(())
}

fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}

fn format_section(prog: &str, args: &[String]) -> String {
    format!("[mcp_servers.sweepspot]\ncommand = {}\nargs = {}\n", format_basic_string(prog), format_string_array(args))
}

fn format_inline_entry(prog: &str, args: &[String]) -> String {
    format!("sweepspot = {{ command = {}, args = {} }}", format_basic_string(prog), format_string_array(args))
}

fn format_string_array(items: &[String]) -> String {
    let inner: Vec<String> = items.iter().map(|s| format_basic_string(s)).collect();
    format!("[{}]", inner.join(", "))
}

fn format_basic_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0C}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || c == '\u{7F}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn upsert_into_inline_table(text: &str, inline: &InlineTableSpan, prog: &str, args: &[String]) -> String {
    let entry_txt = format_inline_entry(prog, args);
    if let Some((_, start, end)) = inline.entries.iter().find(|(k, _, _)| k == "sweepspot") {
        let mut out = String::with_capacity(text.len() + entry_txt.len());
        out.push_str(&text[..*start]);
        out.push_str(&entry_txt);
        out.push_str(&text[*end..]);
        return out;
    }
    let mut out = String::with_capacity(text.len() + entry_txt.len() + 4);
    out.push_str(&text[..inline.close_start]);
    if inline.entries.is_empty() {
        out.push(' ');
        out.push_str(&entry_txt);
        out.push(' ');
    } else {
        out.truncate(out.trim_end_matches([' ', '\t']).len());
        out.push_str(", ");
        out.push_str(&entry_txt);
        out.push(' ');
    }
    out.push_str(&text[inline.close_start..]);
    out
}

fn apply_span_removals(text: &str, removals: &[Removal]) -> String {
    let mut spans: Vec<(usize, usize)> = removals
        .iter()
        .filter_map(|r| match *r {
            Removal::Span(s, e) => Some((s, e)),
            Removal::InlineEntry { .. } => None,
        })
        .collect();
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (s, e) in spans {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (s, e) in merged {
        out.push_str(&text[cursor..s]);
        cursor = e;
    }
    out.push_str(&text[cursor..]);
    let collapsed = collapse_excess_blanks(&out);
    if collapsed.trim().is_empty() {
        String::new()
    } else if collapsed.ends_with('\n') {
        collapsed
    } else {
        format!("{collapsed}\n")
    }
}

fn expand_inline_entry_removal(
    text: &str,
    start: usize,
    end: usize,
    open_end: usize,
    close_start: usize,
) -> (usize, usize) {
    let after = &text[end..close_start];
    let after_ws = after.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count();
    if after.as_bytes().get(after_ws) == Some(&b',') {
        let mut del_end = end + after_ws + 1;
        while del_end < close_start && matches!(text.as_bytes()[del_end], b' ' | b'\t') {
            del_end += 1;
        }
        return (start, del_end);
    }
    let before = &text[open_end..start];
    let trimmed_before = before.trim_end_matches([' ', '\t']);
    if trimmed_before.ends_with(',') {
        let comma_pos = open_end + trimmed_before.len() - 1;
        let mut del_start = comma_pos;
        while del_start > open_end && matches!(text.as_bytes()[del_start - 1], b' ' | b'\t') {
            del_start -= 1;
        }
        return (del_start, end);
    }
    (start, end)
}

fn collapse_excess_blanks(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank_run = 0usize;
    let mut saw_content = false;
    for chunk in s.split_inclusive('\n') {
        if chunk.trim().is_empty() {
            if !saw_content {
                continue;
            }
            blank_run += 1;
            if blank_run <= 1 {
                out.push_str(chunk);
            }
        } else {
            blank_run = 0;
            saw_content = true;
            out.push_str(chunk);
        }
    }
    while out.ends_with("\n\n") || out.ends_with("\r\n\r\n") {
        out.truncate(out.trim_end_matches(['\r', '\n']).len());
        out.push('\n');
    }
    out
}
