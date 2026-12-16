//! Antigravity conversations (`~/.gemini/antigravity*/conversations/<id>.db`).
//!
//! Each conversation is a SQLite database whose `steps.metadata` column holds an
//! undocumented protobuf (CortexStepMetadata). Field numbers were mapped by hand:
//!
//! ```text
//! 1  created_at            Timestamp   request sent
//! 6  viewable_at           Timestamp   first visible (non-thinking) token
//! 7  finished_generating   Timestamp
//! 9  usage                 { 1 model enum, 2 input (uncached), 3 output (= 9 + 10),
//!                            4 cache write, 5 cache read, 9 thinking, 10 visible,
//!                            11 response id }
//! 20 location              { 3 gen_metadata idx, absent (0) on the first request }
//! ```
//!
//! `gen_metadata` has one row per model request. Field 1.19 of its `data` is
//! the model that actually answered, 1.21 the picker label (`Gemini 4 Neon
//! (High)`), and 3.28 the requested id with its effort suffix
//! (`gemini-4-neon-high`), though only the latest row keeps 3.28.
//!
//! The served model can change from one request to the next in the same
//! conversation (Antigravity A/B-routes a tier to variants such as
//! `gemini-4-neon-b`), while the usage model enum stays the same for all of
//! them. So every request takes its model from its own gen_metadata row.
//! Context summary steps have usage but no row of their own; their field 20.3
//! points at the next request's row, the nearest one in time.
//!
//! Antigravity only timestamps the first *visible* token, after thinking. The
//! visible phase gives the decode rate, which also estimates how long the
//! thinking tokens took, so TTFT = viewable - created - thinking / rate.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use super::proto::{self, Field};
use super::{clamp_ms, file_stem};
use crate::model::{Agent, Call, FileParse, SessionMeta, Tokens};

struct Step {
    created: i64,
    viewable: Option<i64>,
    finished: Option<i64>,
    model_enum: u64,
    gen_idx: Option<i64>,
    tokens: Tokens,
    visible: u64,
    response_id: Option<String>,
}

fn parse_step(b: &[u8]) -> Option<Step> {
    let mut created = None;
    let mut viewable = None;
    let mut finished = None;
    let mut usage: Option<&[u8]> = None;
    let mut gen_idx = None;
    let ok = proto::walk(b, |n, v| {
        if let Field::Bytes(d) = v {
            match n {
                1 => created = proto::timestamp_ms(d),
                6 => viewable = proto::timestamp_ms(d),
                7 => finished = proto::timestamp_ms(d),
                9 => usage = Some(d),
                20 => {
                    // Protobuf leaves out a zero, so the first request has no field 3.
                    let mut gi = 0;
                    proto::walk(d, |n, v| {
                        if let (3, Field::Varint(x)) = (n, v) {
                            gi = x as i64;
                        }
                    });
                    gen_idx = Some(gi);
                }
                _ => {}
            }
        }
    });
    if !ok {
        return None;
    }
    let usage = usage?;
    let mut t = Tokens::default();
    let mut visible = 0;
    let mut model_enum = 0;
    let mut response_id = None;
    proto::walk(usage, |n, v| match v {
        Field::Varint(x) => match n {
            1 => model_enum = x,
            2 => t.input = x,
            3 => t.output = x,
            4 => t.cache_write = x,
            5 => t.cache_read = x,
            9 => t.reasoning = x,
            10 => visible = x,
            _ => {}
        },
        Field::Bytes(d) => {
            if n == 11 {
                response_id = std::str::from_utf8(d).ok().map(str::to_string);
            }
        }
    });
    if t.is_empty() {
        return None;
    }
    if visible == 0 && t.output >= t.reasoning {
        visible = t.output - t.reasoning;
    }
    Some(Step { created: created?, viewable, finished, model_enum, gen_idx, tokens: t, visible, response_id })
}

/// Model name and effort.
type Name = (String, Option<String>);

/// What one gen_metadata row says about its request.
struct GenRow {
    /// The model that answered, with the effort.
    served: Option<Name>,
    /// The requested id split into model and effort, for rows that lack a served model.
    requested: Option<Name>,
}

fn gen_row(b: &[u8]) -> GenRow {
    let text = |d: Option<&[u8]>, n: u32| {
        let s = std::str::from_utf8(proto::bytes(d?, n)?).ok()?.trim();
        (!s.is_empty() && s.len() < 120).then(|| s.to_string())
    };
    let one = proto::bytes(b, 1);
    let served = text(one, 19);
    let label_effort = text(one, 21).as_deref().and_then(effort_of_label);
    let requested = text(proto::bytes(b, 3), 28);
    let effort =
        served.as_deref().zip(requested.as_deref()).and_then(|(s, r)| r.strip_prefix(s)?.strip_prefix('-').filter(|e| is_effort(e)));
    let effort = effort.map(str::to_string).or_else(|| label_effort.clone());
    GenRow {
        served: served.map(|s| (s, effort)),
        requested: requested.map(|r| {
            let (base, e) = split_effort(&r);
            (base, e.or(label_effort))
        }),
    }
}

/// `Gemini 4 Neon (XHigh)` -> `xhigh`.
fn effort_of_label(label: &str) -> Option<String> {
    let inner = label.strip_suffix(')')?.rsplit_once('(')?.1.trim().to_ascii_lowercase();
    is_effort(&inner).then_some(inner)
}

fn is_effort(s: &str) -> bool {
    matches!(s, "minimal" | "low" | "medium" | "high" | "xhigh" | "max")
}

fn split_effort(name: &str) -> (String, Option<String>) {
    if let Some((base, last)) = name.rsplit_once('-')
        && is_effort(last)
    {
        return (base.to_string(), Some(last.to_string()));
    }
    (name.to_string(), None)
}

/// The model of each step, from the gen_metadata row it points at.
///
/// A step whose row is missing or names no served model takes the model of
/// the nearest step with the same enum, earlier ones first, and failing that
/// the id its own row requested.
fn resolve_models(steps: &[(i64, Step)], rows: &HashMap<i64, GenRow>) -> Vec<Option<Name>> {
    let row = |s: &Step| s.gen_idx.and_then(|i| rows.get(&i));
    let mut names: Vec<Option<Name>> = steps.iter().map(|(_, s)| row(s).and_then(|r| r.served.clone())).collect();
    for order in [(0..steps.len()).collect::<Vec<_>>(), (0..steps.len()).rev().collect()] {
        let mut near: HashMap<u64, Name> = HashMap::new();
        for i in order {
            let e = steps[i].1.model_enum;
            match &names[i] {
                Some(n) => {
                    near.insert(e, n.clone());
                }
                None => names[i] = near.get(&e).cloned(),
            }
        }
    }
    for (n, (_, s)) in names.iter_mut().zip(steps) {
        if n.is_none() {
            *n = row(s).and_then(|r| r.requested.clone());
        }
    }
    names
}

pub fn parse(path: &Path) -> anyhow::Result<FileParse> {
    let db = open(path)?;
    db.busy_timeout(std::time::Duration::from_millis(1500))?;
    let conversation = file_stem(path);

    let mut steps: Vec<(i64, Step)> = Vec::new();
    {
        let mut stmt = db.prepare("SELECT idx, metadata FROM steps WHERE metadata IS NOT NULL ORDER BY idx")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let idx: i64 = row.get(0)?;
            let blob = row.get_ref(1)?.as_blob().unwrap_or_default();
            if let Some(s) = parse_step(blob) {
                steps.push((idx, s));
            }
        }
    }

    // Rows are small (a few KB) apart from the latest, which embeds the prompt.
    let mut rows: HashMap<i64, GenRow> = HashMap::new();
    {
        let mut stmt = db.prepare("SELECT idx, data FROM gen_metadata")?;
        let mut q = stmt.query([])?;
        while let Some(row) = q.next()? {
            if let Ok(blob) = row.get_ref(1)?.as_blob() {
                rows.insert(row.get(0)?, gen_row(blob));
            }
        }
    }
    let names = resolve_models(&steps, &rows);

    // The model enum is shared by A/B variants, so a placeholder can only be
    // guessed: take the model that served it last here.
    let mut latest: HashMap<u64, &str> = HashMap::new();
    for ((_, s), n) in steps.iter().zip(&names) {
        if let Some((m, _)) = n {
            latest.insert(s.model_enum, m);
        }
    }
    let mut out = FileParse { model_names: latest.iter().map(|(e, m)| (placeholder(*e), m.to_string())).collect(), ..Default::default() };
    let mut by_response: HashMap<String, usize> = HashMap::new();
    for ((idx, s), name) in steps.into_iter().zip(names) {
        // Unresolved enums get a placeholder that `ingest` maps using other conversations.
        let (model, effort) = name.unwrap_or_else(|| (placeholder(s.model_enum), None));
        let duration = s.finished.and_then(|f| clamp_ms(f - s.created));
        let mut ttft = None;
        let mut decode = None;
        if let (Some(v), Some(f)) = (s.viewable, s.finished) {
            let visible_ms = f - v;
            if s.visible >= 16 && visible_ms >= 250 {
                let rate = s.visible as f64 / visible_ms as f64; // tokens per ms
                decode = Some((s.visible as u32, visible_ms as u32));
                let thinking_ms = (s.tokens.reasoning as f64 / rate) as i64;
                // A non-positive estimate means thinking ran faster than the
                // visible decode suggests; better unknown than a fake 0 ms.
                let est = v - s.created - thinking_ms;
                ttft = if est > 0 { clamp_ms(est) } else { None };
            } else if s.tokens.reasoning == 0 {
                ttft = clamp_ms(v - s.created);
            }
        }
        let call = Call {
            key: match &s.response_id {
                Some(r) => format!("antigravity:{r}"),
                None => format!("antigravity:{conversation}:{idx}"),
            },
            agent: Agent::Antigravity,
            ts: s.created,
            session: conversation.clone(),
            model,
            effort,
            tokens: s.tokens,
            ttft_ms: ttft,
            duration_ms: duration,
            decode,
            reported_usd: None,
            calls: 1,
            ..Default::default()
        };
        // Several steps can come from one model response and repeat its usage.
        if let Some(r) = s.response_id {
            if let Some(&pos) = by_response.get(&r) {
                let prev = &mut out.calls[pos];
                let start = prev.ts.min(call.ts);
                if call.tokens.total() >= prev.tokens.total() {
                    *prev = call;
                }
                prev.ts = start;
                continue;
            }
            by_response.insert(r, out.calls.len());
        }
        out.calls.push(call);
    }
    Ok(out)
}

pub const PLACEHOLDER_PREFIX: &str = "antigravity-model-";

fn placeholder(e: u64) -> String {
    format!("{PLACEHOLDER_PREFIX}{e}")
}

/// Opens an Antigravity database for reading.
///
/// They are WAL databases, and a WAL reader needs the `-shm` file. When
/// Antigravity is closed that file is gone, and a reader on a read-only mount
/// (a Flatpak sandbox) cannot create it. Immutable mode reads the main file
/// without WAL or locks instead; it misses only frames not yet checkpointed.
fn open(path: &Path) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags)?;
    // Opening is lazy: touch the schema to learn whether reads work.
    if db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(())).is_ok() {
        return Ok(db);
    }
    let mut uri = String::from("file:");
    for c in path.to_string_lossy().chars() {
        match c {
            '%' => uri.push_str("%25"),
            '?' => uri.push_str("%3f"),
            '#' => uri.push_str("%23"),
            c => uri.push(c),
        }
    }
    uri.push_str("?immutable=1");
    Connection::open_with_flags(uri, flags | OpenFlags::SQLITE_OPEN_URI)
}

/// Titles, workspaces and parent links from Antigravity's summary index.
pub fn summaries(roots: &[PathBuf]) -> Vec<SessionMeta> {
    let mut out = Vec::new();
    for root in roots {
        let Ok(db) = open(&root.join("conversation_summaries.db")) else { continue };
        let _ = db.busy_timeout(std::time::Duration::from_millis(1000));
        let Ok(mut stmt) = db.prepare("SELECT conversation_id, title, workspace_uris, parent_conversation_id FROM conversation_summaries")
        else {
            continue;
        };
        let rows =
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)));
        let Ok(rows) = rows else { continue };
        for (id, title, uris, parent) in rows.flatten() {
            let cwd = first_workspace(&uris);
            out.push(SessionMeta {
                agent: Some(Agent::Antigravity),
                id,
                title: (!title.trim().is_empty()).then_some(title),
                cwd,
                parent: (!parent.is_empty()).then_some(parent),
            });
        }
    }
    out
}

fn first_workspace(uris: &str) -> Option<String> {
    // Stored as a JSON array or a comma separated list of file:// URIs.
    let s = uris.trim().trim_start_matches('[').trim_end_matches(']');
    let first = s.split(',').next()?.trim().trim_matches('"');
    let path = first.strip_prefix("file://").unwrap_or(first);
    (!path.is_empty()).then(|| percent_decode(path))
}

pub(crate) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h << 4 | l);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
