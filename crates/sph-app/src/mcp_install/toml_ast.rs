//! AST and span-tracking types for the strict TOML 1.0 parser in `toml_parse`.

use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub(super) enum TomlVal {
    Str(String),
    Array(Vec<TomlVal>),
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TableKind {
    Root,
    Header,
    Implicit,
    Dotted,
    Inline,
}

#[derive(Clone, Debug)]
pub(super) struct Table {
    pub children: BTreeMap<String, Node>,
    pub kind: TableKind,
}

impl Table {
    pub(super) fn new(kind: TableKind) -> Self {
        Self { children: BTreeMap::new(), kind }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Node {
    Table(Table),
    ArrayOfTables(Vec<Table>),
    Value(TomlVal),
}

#[derive(Clone, Debug)]
pub(super) enum Removal {
    Span(usize, usize),
    InlineEntry { entry_start: usize, entry_end: usize, table_open_end: usize, table_close_start: usize },
}

#[derive(Clone, Debug)]
pub(super) struct InlineTableSpan {
    pub close_start: usize,
    pub entries: Vec<(String, usize, usize)>,
}

pub(super) struct Document {
    pub root: Table,
    pub has_sweepspot: bool,
    pub sweepspot_removals: Vec<Removal>,
    pub inline_mcp_servers: Option<InlineTableSpan>,
}
