//! Strict TOML 1.0 recursive-descent parser and span tracker for Codex `config.toml`.

pub(super) use super::toml_ast::{Document, InlineTableSpan, Node, Removal, Table, TableKind, TomlVal};
use super::toml_scalar::{is_valid_toml_scalar, looks_like_date};

fn is_sweepspot_path(path: &[String]) -> bool {
    path.len() >= 2 && path[0] == "mcp_servers" && path[1] == "sweepspot"
}

pub(super) fn parse_document(input: &str) -> Result<Document, String> {
    let mut p = Parser { s: input, b: input.as_bytes(), pos: 0, line: 1 };
    let mut root = Table::new(TableKind::Root);
    let mut current_path: Vec<String> = Vec::new();
    let mut current_is_array = false;
    let mut skipping_section = false;
    let mut section_remove_start: Option<usize> = None;
    let mut last_content_end = 0usize;
    let mut has_sweepspot = false;
    let mut removals: Vec<Removal> = Vec::new();
    let mut inline_mcp_servers: Option<InlineTableSpan> = None;

    while !p.eof() {
        let line_start = p.pos;
        p.skip_ws();
        if p.eof() {
            break;
        }
        if p.consume_newline() {
            continue;
        }
        if p.peek() == Some(b'#') {
            p.skip_comment()?;
            let _ = p.consume_newline();
            // Leave last_content_end unchanged so comments before the next table stay attached to it.
            continue;
        }
        if p.peek() == Some(b'[') {
            if let Some(start) = section_remove_start.take() {
                removals.push(Removal::Span(start, last_content_end));
            }
            let (is_array, path) = p.parse_table_header()?;
            p.skip_ws_and_comment()?;
            p.expect_eol()?;
            define_table_path(&mut root, &path, is_array)?;
            current_path = path;
            current_is_array = is_array;
            skipping_section = is_sweepspot_path(&current_path);
            if skipping_section {
                has_sweepspot = true;
                section_remove_start = Some(line_start);
                last_content_end = p.pos;
            }
            continue;
        }

        let keys = p.parse_key_path()?;
        p.skip_ws();
        p.expect_byte(b'=')?;
        p.skip_ws();
        let mut full_path = current_path.clone();
        full_path.extend(keys.iter().cloned());
        let (val, inline_span) = p.parse_value_with_span(&full_path, &mut removals, &mut has_sweepspot)?;
        p.skip_ws_and_comment()?;
        p.expect_eol()?;
        let stmt_end = p.pos;

        if full_path.len() == 1 && full_path[0] == "mcp_servers" {
            if let Some(span) = inline_span {
                inline_mcp_servers = Some(span);
            }
        }
        insert_dotted_value(current_table_mut(&mut root, &current_path, current_is_array)?, &keys, val)?;
        if skipping_section {
            last_content_end = stmt_end;
        } else if is_sweepspot_path(&full_path) {
            has_sweepspot = true;
            removals.push(Removal::Span(line_start, stmt_end));
        }
    }
    if let Some(start) = section_remove_start.take() {
        removals.push(Removal::Span(start, last_content_end));
    }
    Ok(Document { root, has_sweepspot, sweepspot_removals: removals, inline_mcp_servers })
}

fn define_table_path(root: &mut Table, path: &[String], is_array: bool) -> Result<(), String> {
    if path.is_empty() {
        return Err("empty table header".into());
    }
    let mut cur = root;
    for (idx, seg) in path.iter().enumerate() {
        if idx + 1 < path.len() {
            let entry = cur.children.entry(seg.clone()).or_insert_with(|| Node::Table(Table::new(TableKind::Implicit)));
            cur = match entry {
                Node::Table(t) if t.kind != TableKind::Inline => t,
                Node::Table(_) => return Err(format!("cannot reopen inline table '{seg}'")),
                Node::ArrayOfTables(arr) => arr.last_mut().ok_or_else(|| format!("empty array table '{seg}'"))?,
                Node::Value(_) => return Err(format!("'{seg}' is already defined as a value")),
            };
        } else if is_array {
            let entry = cur.children.entry(seg.clone()).or_insert_with(|| Node::ArrayOfTables(Vec::new()));
            match entry {
                Node::ArrayOfTables(arr) => arr.push(Table::new(TableKind::Header)),
                _ => return Err(format!("cannot redefine '{seg}' as array of tables")),
            }
        } else {
            match cur.children.get_mut(seg) {
                None => {
                    cur.children.insert(seg.clone(), Node::Table(Table::new(TableKind::Header)));
                }
                Some(Node::Table(t)) if t.kind == TableKind::Implicit => t.kind = TableKind::Header,
                Some(_) => return Err(format!("duplicate or conflicting table '[{}]'", path.join("."))),
            }
        }
    }
    Ok(())
}

fn current_table_mut<'a>(root: &'a mut Table, path: &[String], is_array: bool) -> Result<&'a mut Table, String> {
    let mut cur = root;
    for (idx, seg) in path.iter().enumerate() {
        match cur.children.get_mut(seg) {
            Some(Node::Table(t)) => cur = t,
            Some(Node::ArrayOfTables(arr)) if idx + 1 < path.len() || is_array => {
                cur = arr.last_mut().ok_or_else(|| format!("empty array table '{seg}'"))?;
            }
            _ => return Err(format!("internal error resolving table '[{}]'", path.join("."))),
        }
    }
    Ok(cur)
}

fn insert_dotted_value(table: &mut Table, keys: &[String], node: Node) -> Result<(), String> {
    let mut cur = table;
    for seg in &keys[..keys.len() - 1] {
        let entry = cur.children.entry(seg.clone()).or_insert_with(|| Node::Table(Table::new(TableKind::Dotted)));
        cur = match entry {
            Node::Table(t) if !matches!(t.kind, TableKind::Inline | TableKind::Header) => t,
            Node::Table(_) => return Err(format!("cannot extend table '{seg}' with dotted keys")),
            _ => return Err(format!("'{seg}' is already defined and is not a table")),
        };
    }
    let leaf = &keys[keys.len() - 1];
    if cur.children.contains_key(leaf) {
        return Err(format!("duplicate key '{leaf}'"));
    }
    cur.children.insert(leaf.clone(), node);
    Ok(())
}

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    pos: usize,
    line: usize,
}

impl<'a> Parser<'a> {
    fn eof(&self) -> bool {
        self.pos >= self.b.len()
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }
    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.b.get(self.pos + offset).copied()
    }
    fn err(&self, msg: impl Into<String>) -> String {
        format!("line {}: {}", self.line, msg.into())
    }
    fn starts_with(&self, pat: &str) -> bool {
        self.s[self.pos..].starts_with(pat)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    fn skip_ws_and_newlines(&mut self) -> Result<(), String> {
        while !self.eof() {
            match self.peek() {
                Some(b' ' | b'\t') => self.pos += 1,
                Some(b'\n' | b'\r') if !self.consume_newline() => {
                    return Err(self.err("bare carriage return is not allowed"));
                }
                Some(b'\n' | b'\r') => {}
                Some(b'#') => self.skip_comment()?,
                _ => break,
            }
        }
        Ok(())
    }

    fn skip_ws_and_comment(&mut self) -> Result<(), String> {
        self.skip_ws();
        if self.peek() == Some(b'#') {
            self.skip_comment()?;
        }
        Ok(())
    }

    fn skip_comment(&mut self) -> Result<(), String> {
        self.expect_byte(b'#')?;
        while let Some(ch) = self.s[self.pos..].chars().next() {
            if ch == '\n' || ch == '\r' {
                break;
            }
            if ((ch as u32) < 0x20 && ch != '\t') || ch == '\u{7F}' {
                return Err(self.err("control character in comment"));
            }
            self.pos += ch.len_utf8();
        }
        Ok(())
    }

    fn consume_newline(&mut self) -> bool {
        if self.peek() == Some(b'\n') {
            self.pos += 1;
            self.line += 1;
            true
        } else if self.peek() == Some(b'\r') && self.peek_at(1) == Some(b'\n') {
            self.pos += 2;
            self.line += 1;
            true
        } else {
            false
        }
    }

    fn expect_eol(&mut self) -> Result<(), String> {
        if self.eof() || self.consume_newline() {
            Ok(())
        } else {
            Err(self.err("expected end of line"))
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        if self.peek() == Some(expected) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.err(format!("expected '{}'", expected as char)))
        }
    }

    fn parse_table_header(&mut self) -> Result<(bool, Vec<String>), String> {
        self.expect_byte(b'[')?;
        let is_array = self.peek() == Some(b'[');
        if is_array {
            self.pos += 1;
        }
        let path = self.parse_key_path()?;
        self.skip_ws();
        self.expect_byte(b']')?;
        if is_array {
            self.expect_byte(b']')?;
        }
        Ok((is_array, path))
    }

    fn parse_key_path(&mut self) -> Result<Vec<String>, String> {
        let mut keys = Vec::new();
        loop {
            self.skip_ws();
            keys.push(self.parse_single_key()?);
            self.skip_ws();
            if self.peek() == Some(b'.') {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(keys)
    }

    fn parse_single_key(&mut self) -> Result<String, String> {
        match self.peek() {
            Some(b'"') => self.parse_basic_string(),
            Some(b'\'') => self.parse_literal_string(),
            Some(b) if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' => {
                let start = self.pos;
                while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
                    self.pos += 1;
                }
                Ok(self.s[start..self.pos].to_string())
            }
            _ => Err(self.err("expected key")),
        }
    }

    fn parse_value_with_span(
        &mut self,
        path: &[String],
        removals: &mut Vec<Removal>,
        has_sweepspot: &mut bool,
    ) -> Result<(Node, Option<InlineTableSpan>), String> {
        match self.peek() {
            Some(b'"') => {
                let s = if self.starts_with("\"\"\"") {
                    self.parse_multiline_string(b'"')?
                } else {
                    self.parse_basic_string()?
                };
                Ok((Node::Value(TomlVal::Str(s)), None))
            }
            Some(b'\'') => {
                let s = if self.starts_with("'''") {
                    self.parse_multiline_string(b'\'')?
                } else {
                    self.parse_literal_string()?
                };
                Ok((Node::Value(TomlVal::Str(s)), None))
            }
            Some(b'[') => Ok((Node::Value(TomlVal::Array(self.parse_array()?)), None)),
            Some(b'{') => {
                let (tbl, span) = self.parse_inline_table(path, removals, has_sweepspot)?;
                let ret = (path.len() == 1 && path[0] == "mcp_servers").then_some(span);
                Ok((Node::Table(tbl), ret))
            }
            Some(_) => {
                self.parse_scalar()?;
                Ok((Node::Value(TomlVal::Other), None))
            }
            None => Err(self.err("expected value")),
        }
    }

    fn parse_basic_string(&mut self) -> Result<String, String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        while !self.eof() {
            let ch = self.s[self.pos..].chars().next().unwrap();
            match ch {
                '"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                '\\' => {
                    self.pos += 1;
                    out.push(self.parse_escape()?);
                }
                '\n' | '\r' => return Err(self.err("unescaped newline in basic string")),
                c if ((c as u32) < 0x20 && c != '\t') || c == '\u{7F}' => {
                    return Err(self.err("invalid control character in string"));
                }
                c => {
                    out.push(c);
                    self.pos += c.len_utf8();
                }
            }
        }
        Err(self.err("unterminated basic string"))
    }

    fn parse_literal_string(&mut self) -> Result<String, String> {
        self.expect_byte(b'\'')?;
        let start = self.pos;
        while !self.eof() {
            let ch = self.s[self.pos..].chars().next().unwrap();
            match ch {
                '\'' => {
                    let s = self.s[start..self.pos].to_string();
                    self.pos += 1;
                    return Ok(s);
                }
                '\n' | '\r' => return Err(self.err("unescaped newline in literal string")),
                c if ((c as u32) < 0x20 && c != '\t') || c == '\u{7F}' => {
                    return Err(self.err("invalid control character in literal string"));
                }
                c => self.pos += c.len_utf8(),
            }
        }
        Err(self.err("unterminated literal string"))
    }

    fn parse_multiline_string(&mut self, quote: u8) -> Result<String, String> {
        let delim = if quote == b'"' { "\"\"\"" } else { "'''" };
        self.pos += 3;
        let _ = self.consume_newline();
        let mut out = String::new();
        while !self.eof() {
            if self.starts_with(delim) {
                let count = (0..).take_while(|&i| self.peek_at(i) == Some(quote)).count();
                if count > 5 {
                    return Err(self.err("too many consecutive quotes in multiline string"));
                }
                out.extend(std::iter::repeat_n(quote as char, count - 3));
                self.pos += count;
                return Ok(out);
            }
            let ch = self.s[self.pos..].chars().next().unwrap();
            if quote == b'"' && ch == '\\' {
                self.pos += 1;
                let ws_start = self.pos;
                self.skip_ws();
                if self.consume_newline() {
                    while !self.eof() {
                        match self.peek() {
                            Some(b' ' | b'\t') => self.pos += 1,
                            Some(b'\n' | b'\r') if self.consume_newline() => {}
                            _ => break,
                        }
                    }
                    continue;
                }
                self.pos = ws_start;
                out.push(self.parse_escape()?);
            } else if ch == '\n' || ch == '\r' {
                if !self.consume_newline() {
                    return Err(self.err("bare carriage return in multiline string"));
                }
                out.push('\n');
            } else if ((ch as u32) < 0x20 && ch != '\t') || ch == '\u{7F}' {
                return Err(self.err("invalid control character in multiline string"));
            } else {
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err(self.err("unterminated multiline string"))
    }

    fn parse_escape(&mut self) -> Result<char, String> {
        let Some(b) = self.peek() else { return Err(self.err("unterminated escape sequence")) };
        self.pos += 1;
        match b {
            b'b' => Ok('\u{08}'),
            b't' => Ok('\t'),
            b'n' => Ok('\n'),
            b'f' => Ok('\u{0C}'),
            b'r' => Ok('\r'),
            b'"' => Ok('"'),
            b'\\' => Ok('\\'),
            b'u' => self.parse_unicode_escape(4),
            b'U' => self.parse_unicode_escape(8),
            _ => Err(self.err(format!("invalid escape '\\{}'", b as char))),
        }
    }

    fn parse_unicode_escape(&mut self, digits: usize) -> Result<char, String> {
        let end = self.pos + digits;
        if end > self.b.len() {
            return Err(self.err("incomplete unicode escape"));
        }
        let hex = &self.s[self.pos..end];
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(self.err("invalid hex digit in unicode escape"));
        }
        let code = u32::from_str_radix(hex, 16).map_err(|_| self.err("invalid unicode scalar"))?;
        self.pos = end;
        char::from_u32(code).ok_or_else(|| self.err("invalid unicode scalar value"))
    }

    fn parse_array(&mut self) -> Result<Vec<TomlVal>, String> {
        self.expect_byte(b'[')?;
        let mut items = Vec::new();
        let (mut dummy_rem, mut dummy_flag) = (Vec::new(), false);
        loop {
            self.skip_ws_and_newlines()?;
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(items);
            }
            if self.eof() {
                return Err(self.err("unterminated array"));
            }
            let (node, _) = self.parse_value_with_span(&[], &mut dummy_rem, &mut dummy_flag)?;
            items.push(match node {
                Node::Value(v) => v,
                _ => TomlVal::Other,
            });
            self.skip_ws_and_newlines()?;
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(items);
                }
                _ => return Err(self.err("expected ',' or ']' in array")),
            }
        }
    }

    fn parse_inline_table(
        &mut self,
        parent_path: &[String],
        removals: &mut Vec<Removal>,
        has_sweepspot: &mut bool,
    ) -> Result<(Table, InlineTableSpan), String> {
        self.expect_byte(b'{')?;
        let open_end = self.pos;
        let mut tbl = Table::new(TableKind::Inline);
        let mut entries = Vec::new();
        let mut dotted_entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            let close_start = self.pos;
            self.pos += 1;
            return Ok((tbl, InlineTableSpan { close_start, entries }));
        }
        let close_start = loop {
            self.skip_ws();
            let entry_start = self.pos;
            let keys = self.parse_key_path()?;
            self.skip_ws();
            self.expect_byte(b'=')?;
            self.skip_ws();
            let mut full_path = parent_path.to_vec();
            full_path.extend(keys.iter().cloned());
            let (val, _) = self.parse_value_with_span(&full_path, removals, has_sweepspot)?;
            let entry_end = self.pos;
            if parent_path.len() == 1 && parent_path[0] == "mcp_servers" {
                if keys.len() == 1 {
                    entries.push((keys[0].clone(), entry_start, entry_end));
                } else {
                    dotted_entries.push((full_path, entry_start, entry_end));
                }
            }
            insert_dotted_value(&mut tbl, &keys, val)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        return Err(self.err("trailing comma is not allowed in TOML 1.0 inline table"));
                    }
                }
                Some(b'}') => {
                    let close = self.pos;
                    self.pos += 1;
                    break close;
                }
                _ => return Err(self.err("expected ',' or '}' in inline table")),
            }
        };
        for (k, s, e) in &entries {
            if k == "sweepspot" {
                *has_sweepspot = true;
                removals.push(Removal::InlineEntry {
                    entry_start: *s,
                    entry_end: *e,
                    table_open_end: open_end,
                    table_close_start: close_start,
                });
            }
        }
        for (fp, s, e) in dotted_entries {
            if is_sweepspot_path(&fp) {
                *has_sweepspot = true;
                removals.push(Removal::InlineEntry {
                    entry_start: s,
                    entry_end: e,
                    table_open_end: open_end,
                    table_close_start: close_start,
                });
            }
        }
        Ok((tbl, InlineTableSpan { close_start, entries }))
    }

    fn parse_scalar(&mut self) -> Result<(), String> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if matches!(b, b',' | b']' | b'}' | b'#' | b'\n' | b'\r' | b'\t') {
                break;
            }
            if b == b' ' {
                let rest = &self.s[self.pos + 1..];
                if looks_like_date(&self.s[start..self.pos]) && rest.bytes().next().is_some_and(|c| c.is_ascii_digit())
                {
                    self.pos += 1;
                    continue;
                }
                break;
            }
            self.pos += 1;
        }
        let tok = &self.s[start..self.pos];
        if tok.is_empty() {
            return Err(self.err("expected scalar value"));
        }
        if is_valid_toml_scalar(tok) {
            Ok(())
        } else {
            Err(self.err(format!("invalid TOML value '{tok}'")))
        }
    }
}
