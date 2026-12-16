//! Parser and engine tests on synthetic logs.
//!
//! `tests/fixtures/home` holds a made-up home directory with one session per
//! agent. Antigravity keeps its conversations in SQLite, so those databases are
//! generated here instead of checked in.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};

use crate::ingest::Engine;
use crate::model::{Agent, Call, FileParse};
use crate::pricing::Catalog;
use crate::sources::{self, Locations};

const CODEX_ROLLOUT: &str = ".codex/sessions/2026/11/20/rollout-2026-11-20T11-00-00-0b5e5510-0000-4000-8000-000000000003.jsonl";

fn home() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/home")
}

fn ms(s: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis()
}

fn call<'a>(p: &'a FileParse, key: &str) -> &'a Call {
    p.calls.iter().find(|c| c.key == key).unwrap_or_else(|| panic!("no call {key}"))
}

/// A scratch directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let d = std::env::temp_dir().join(format!("lanner-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn claude_merges_blocks_and_times_requests() {
    let p = sources::claude::parse(&home().join(".claude/projects/-home-dev-demo/c0ffee00-0000-4000-8000-000000000001.jsonl")).unwrap();
    assert_eq!(p.calls.len(), 2, "one call per message id, synthetic messages skipped");

    let c = call(&p, "claude:msg_01");
    assert_eq!(c.ts, ms("2026-11-20T10:00:00.100Z"), "starts at its api-request line");
    let t = &c.tokens;
    assert_eq!((t.input, t.output, t.cache_read, t.cache_write, t.cache_write_1h), (5, 420, 40000, 0, 300));
    // First block ended at 3.0 s after streaming 1.5 s; the request went out at 0.1 s.
    assert_eq!(c.ttft_ms, Some(1400));
    assert_eq!(c.duration_ms, Some(6000));
    assert_eq!(c.decode, Some((420, 4600)));
    assert_eq!(c.effort.as_deref(), Some("high"));

    let old = call(&p, "claude:msg_02");
    assert_eq!(old.ts, ms("2026-11-20T10:01:00.000Z"), "without api-request lines it starts at the user line");
    assert_eq!(old.duration_ms, Some(4000));
    assert_eq!(old.ttft_ms, None, "text-only responses have no streaming time");
    assert_eq!(old.tokens.cache_write, 200);

    assert_eq!(p.sessions.len(), 1);
    assert_eq!(p.sessions[0].title.as_deref(), Some("Parser tests"));
    assert_eq!(p.sessions[0].cwd.as_deref(), Some("/home/dev/demo"));
}

#[test]
fn codex_reads_records_quotas_and_turn_ttft() {
    let p = sources::codex::parse(&home().join(CODEX_ROLLOUT)).unwrap();
    assert_eq!(p.calls.len(), 2, "usage records win over token_count events");

    let a = call(&p, "codex:resp_a1");
    assert_eq!(a.session, "0b5e5510-0000-4000-8000-000000000003");
    assert_eq!(a.ts, ms("2026-11-20T11:00:01.100Z"), "starts at the user message");
    let t = &a.tokens;
    assert_eq!((t.input, t.cache_read, t.output, t.reasoning), (2000, 10000, 500, 200));
    assert_eq!(a.duration_ms, Some(4000));
    assert_eq!(a.ttft_ms, Some(900), "task_complete's TTFT belongs to the turn's first response");
    assert_eq!(a.decode, Some((500, 3100)));
    assert_eq!(a.effort.as_deref(), Some("high"));

    let b = call(&p, "codex:resp_a2");
    assert_eq!(b.ts, ms("2026-11-20T11:00:07.000Z"), "starts at the tool output");
    assert_eq!((b.tokens.input, b.tokens.cache_read, b.tokens.output), (600, 12000, 80));
    assert_eq!(b.ttft_ms, None);

    let windows: Vec<(&str, f64)> = p.quotas.iter().map(|q| (q.label.as_str(), q.used_percent)).collect();
    assert_eq!(windows, [("5-hour", 12.5), ("Weekly", 40.0)]);
    assert_eq!(p.quotas[0].plan.as_deref(), Some("pro"));
    assert_eq!(p.sessions[0].cwd.as_deref(), Some("/home/dev/demo"));
}

#[test]
fn pi_recovers_the_start_from_the_duration() {
    let p = sources::pi::parse(
        &home().join(".pi/agent/sessions/--home-dev-demo--/2026-11-20T12-00-00-000Z_5e55a0b1-0000-4000-8000-000000000004.jsonl"),
    )
    .unwrap();
    assert_eq!(p.calls.len(), 1);
    let c = &p.calls[0];
    assert_eq!(c.key, "pi:resp_pi_1");
    assert_eq!(c.ts, ms("2026-11-20T12:00:01.000Z"));
    assert_eq!(c.model, "claude-sonnet-5", "provider prefix dropped");
    assert_eq!(c.effort.as_deref(), Some("medium"));
    assert_eq!(c.decode, Some((300, 4000)));
    assert_eq!(c.reported_usd, Some(0.0123));
    assert_eq!(p.sessions[0].id, "5e55a0b1-0000-4000-8000-000000000004");
}

#[test]
fn grok_takes_ttft_from_events() {
    let dir = home().join(".grok/sessions/%2Fhome%2Fdev%2Fdemo/9a0c0000-0000-4000-8000-000000000005");
    let p = sources::grok::parse(&dir.join("updates.jsonl")).unwrap();
    assert_eq!(p.calls.len(), 1);
    let c = &p.calls[0];
    assert_eq!(c.key, "grok:p1:grok-5");
    assert_eq!(c.ts, ms("2026-11-20T13:00:00.000Z"));
    assert_eq!((c.tokens.input, c.tokens.cache_read, c.tokens.output), (1000, 8000, 300));
    assert_eq!(c.ttft_ms, Some(800));
    assert_eq!(c.decode, Some((300, 11200)));
    assert_eq!(c.calls, 3);
    assert_eq!(c.reported_usd, Some(0.12345));
    assert_eq!(p.sessions[0].title.as_deref(), Some("Grok fixture"));
    assert_eq!(p.sessions[0].cwd.as_deref(), Some("/home/dev/demo"));
}

// Protobuf wire format, enough to write Antigravity step metadata.

fn pb_varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn pb_int(field: u32, v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    pb_varint((field as u64) << 3, &mut out);
    pb_varint(v, &mut out);
    out
}

fn pb_bytes(field: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    pb_varint(((field as u64) << 3) | 2, &mut out);
    pb_varint(data.len() as u64, &mut out);
    out.extend_from_slice(data);
    out
}

fn pb_time(field: u32, ms: i64) -> Vec<u8> {
    pb_bytes(field, &[pb_int(1, (ms / 1000) as u64), pb_int(2, (ms % 1000 * 1_000_000) as u64)].concat())
}

/// One step: 100 thinking tokens, then the rest visible between `t0 + 2 s` and `t0 + 4 s`.
fn antigravity_step(t0: i64, response: &str, output: u64) -> Vec<u8> {
    let usage = [
        pb_int(1, 7),
        pb_int(2, 1000),
        pb_int(3, output),
        pb_int(5, 20000),
        pb_int(9, 100),
        pb_int(10, output - 100),
        pb_bytes(11, response.as_bytes()),
    ]
    .concat();
    [pb_time(1, t0), pb_time(6, t0 + 2000), pb_time(7, t0 + 4000), pb_bytes(9, &usage), pb_bytes(20, &pb_int(3, 0))].concat()
}

/// Writes a conversation database laid out like Antigravity's, in WAL mode.
fn antigravity_db(dir: &Path, id: &str) -> PathBuf {
    let path = dir.join(format!("{id}.db"));
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE steps (idx INTEGER PRIMARY KEY, metadata BLOB);
         CREATE TABLE gen_metadata (idx INTEGER PRIMARY KEY, data BLOB);",
    )
    .unwrap();
    let t0 = ms("2026-11-20T14:00:00.000Z");
    // Two steps of one response repeat its usage; the later one has the final count.
    for (idx, output) in [(0, 300), (1, 600)] {
        db.execute("INSERT INTO steps VALUES (?1, ?2)", params![idx, antigravity_step(t0, "resp-ag-1", output)]).unwrap();
    }
    let model = [pb_bytes(1, &pb_bytes(19, b"gemini-4-pro")), pb_bytes(3, &pb_bytes(28, b"gemini-4-pro-high"))].concat();
    db.execute("INSERT INTO gen_metadata VALUES (0, ?1)", [model]).unwrap();
    path
}

fn antigravity_summaries(root: &Path, id: &str, title: &str) {
    let db = Connection::open(root.join("conversation_summaries.db")).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE conversation_summaries (
             conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT, parent_conversation_id TEXT);",
    )
    .unwrap();
    db.execute("INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, '')", [id, title, r#"["file:///home/dev/demo"]"#]).unwrap();
}

#[test]
fn antigravity_decodes_step_metadata() {
    let tmp = Scratch::new("antigravity");
    let p = sources::antigravity::parse(&antigravity_db(&tmp.0, "conv")).unwrap();
    assert_eq!(p.calls.len(), 1, "steps of one response merge");
    let c = &p.calls[0];
    assert_eq!(c.key, "antigravity:resp-ag-1");
    assert_eq!(c.session, "conv");
    assert_eq!((c.model.as_str(), c.effort.as_deref()), ("gemini-4-pro", Some("high")));
    let t = &c.tokens;
    assert_eq!((t.input, t.output, t.cache_read, t.reasoning), (1000, 600, 20000, 100));
    assert_eq!(c.duration_ms, Some(4000));
    // 500 visible tokens in 2 s is 0.25 tok/ms, so 100 thinking tokens took 400 ms.
    assert_eq!(c.decode, Some((500, 2000)));
    assert_eq!(c.ttft_ms, Some(1600));
}

#[test]
fn antigravity_reads_wal_databases_on_read_only_mounts() {
    let tmp = Scratch::new("antigravity-ro");
    let path = antigravity_db(&tmp.0, "conv");
    fs::set_permissions(&tmp.0, fs::Permissions::from_mode(0o555)).unwrap();
    // Unless permissions are bypassed (root), a plain reader cannot create the
    // -shm file, which is the case the immutable fallback exists for.
    if fs::write(tmp.0.join("probe"), b"").is_err() {
        let plain = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert!(plain.query_row("SELECT count(*) FROM steps", [], |r| r.get::<_, i64>(0)).is_err());
    }
    let parsed = sources::antigravity::parse(&path);
    fs::set_permissions(&tmp.0, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(parsed.unwrap().calls.len(), 1);
}

/// One request whose usage names `model_enum` and whose model is in gen_metadata row `row`.
fn antigravity_request(t0: i64, response: &str, model_enum: u64, row: u64) -> Vec<u8> {
    let usage = [
        pb_int(1, model_enum),
        pb_int(2, 1000),
        pb_int(3, 600),
        pb_int(5, 20000),
        pb_int(9, 100),
        pb_int(10, 500),
        pb_bytes(11, response.as_bytes()),
    ]
    .concat();
    // Like any protobuf writer, Antigravity leaves out a zero index.
    let location = if row == 0 { pb_bytes(1, b"trajectory") } else { pb_int(3, row) };
    [pb_time(1, t0), pb_time(6, t0 + 2000), pb_time(7, t0 + 4000), pb_bytes(9, &usage), pb_bytes(20, &location)].concat()
}

fn antigravity_gen_row(served: &str, label: &str, requested: Option<&str>) -> Vec<u8> {
    let mut row = pb_bytes(1, &[pb_bytes(19, served.as_bytes()), pb_bytes(21, label.as_bytes())].concat());
    if let Some(r) = requested {
        row.extend(pb_bytes(3, &pb_bytes(28, r.as_bytes())));
    }
    row
}

#[test]
fn antigravity_takes_the_model_of_each_request() {
    // Antigravity A/B-routes Neon (High) to gemini-4-neon-b request by request,
    // and the usage model enum (1532) is the same for both variants.
    let tmp = Scratch::new("antigravity-switch");
    let root = tmp.0.join("antigravity");
    fs::create_dir_all(root.join("conversations")).unwrap();
    let conv = "6b960000-0000-4000-8000-000000000007";
    let db = Connection::open(root.join(format!("conversations/{conv}.db"))).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE steps (idx INTEGER PRIMARY KEY, metadata BLOB);
         CREATE TABLE gen_metadata (idx INTEGER PRIMARY KEY, data BLOB);",
    )
    .unwrap();
    let t0 = ms("2026-12-15T21:34:00.000Z");
    let min = 60_000;
    // (minutes after t0, model enum, gen_metadata row); row 9 does not exist.
    let requests = [(0, 1532, 0), (1, 1532, 1), (2, 1532, 2), (3, 1532, 3), (600, 1532, 4), (601, 1532, 9), (602, 1427, 5)];
    for (i, (m, model_enum, row)) in requests.into_iter().enumerate() {
        // Tool steps sit between requests, so step and gen_metadata indexes differ.
        let step = antigravity_request(t0 + m * min, &format!("resp-{i}"), model_enum, row);
        db.execute("INSERT INTO steps VALUES (?1, ?2)", params![2 * i as i64 + 1, step]).unwrap();
    }
    let high = "Gemini 4 Neon (High)";
    let rows = [
        antigravity_gen_row("gemini-4-neon-b", high, None),
        antigravity_gen_row("gemini-4-neon-b", high, None),
        antigravity_gen_row("gemini-4-neon", high, None),
        antigravity_gen_row("gemini-4-neon-b", high, None),
        antigravity_gen_row("gemini-4-neon", high, None),
        antigravity_gen_row("gemini-4-carbon", "Gemini 4 Carbon (High)", Some("gemini-4-carbon-high")),
    ];
    for (i, row) in rows.into_iter().enumerate() {
        db.execute("INSERT INTO gen_metadata VALUES (?1, ?2)", params![i as i64, row]).unwrap();
    }
    drop(db);

    let p = sources::antigravity::parse(&root.join(format!("conversations/{conv}.db"))).unwrap();
    let got: Vec<(i64, &str, Option<&str>)> = p.calls.iter().map(|c| ((c.ts - t0) / min, c.model.as_str(), c.effort.as_deref())).collect();
    let high = Some("high");
    assert_eq!(
        got,
        [
            (0, "gemini-4-neon-b", high),
            (1, "gemini-4-neon-b", high),
            (2, "gemini-4-neon", high),
            (3, "gemini-4-neon-b", high),
            (600, "gemini-4-neon", high),
            (601, "gemini-4-neon", high), // missing row: the nearest request with the same enum
            (602, "gemini-4-carbon", high),
        ]
    );

    let mut loc = Locations::under(&tmp.0);
    loc.antigravity = vec![root];
    let mut engine = Engine::open(&loc, &tmp.0.join("cache"));
    engine.full_scan();
    let ds = engine.build(&Catalog::open(&tmp.0.join("cache"), &tmp.0.join("config")));
    let mut by_model: Vec<(String, u64)> =
        crate::analytics::group_by(&ds.calls, |c| c.model.clone()).into_iter().map(|g| (g.key, g.totals.requests)).collect();
    by_model.sort();
    assert_eq!(by_model, [("gemini-4-carbon".into(), 1), ("gemini-4-neon".into(), 3), ("gemini-4-neon-b".into(), 3)]);
    let sessions = crate::analytics::sessions(&ds, &ds.calls);
    let mut models = sessions[0].models.clone();
    models.sort();
    assert_eq!(models, ["gemini-4-carbon", "gemini-4-neon", "gemini-4-neon-b"]);
}

#[test]
fn engine_deduplicates_across_files() {
    let tmp = Scratch::new("engine");
    // Codex compresses older rollouts into archived_sessions; the copy must not count twice.
    let archive = tmp.0.join("codex/archived_sessions");
    fs::create_dir_all(&archive).unwrap();
    let rollout = home().join(CODEX_ROLLOUT);
    let zst = zstd::encode_all(fs::read(&rollout).unwrap().as_slice(), 3).unwrap();
    fs::write(archive.join(format!("{}.zst", rollout.file_name().unwrap().to_string_lossy())), zst).unwrap();

    let root = tmp.0.join("antigravity");
    fs::create_dir_all(root.join("conversations")).unwrap();
    let conv = "7d3f0000-0000-4000-8000-000000000006";
    antigravity_db(&root.join("conversations"), conv);
    antigravity_summaries(&root, conv, "Antigravity fixture");

    let mut loc = Locations::under(&home());
    loc.codex.push(tmp.0.join("codex"));
    loc.antigravity = vec![root];
    let mut engine = Engine::open(&loc, &tmp.0.join("cache"));
    engine.full_scan();
    let ds = engine.build(&Catalog::open(&tmp.0.join("cache"), &tmp.0.join("config")));

    let count = |a: Agent| ds.calls.iter().filter(|c| c.agent == a).count();
    assert_eq!(Agent::ALL.map(count), [3, 1, 2, 1, 1], "Claude, Antigravity, Codex, Grok, Pi");
    assert_eq!(ds.stats.duplicates, 3, "msg_01 replayed by the fork, two archived Codex responses");
    let fork: Vec<&str> = ds.calls.iter().filter(|c| c.session == "d00dfeed-0000-4000-8000-000000000002").map(|c| c.key.as_str()).collect();
    assert_eq!(fork, ["claude:msg_03"], "a replayed request stays with the session that made it");
    assert!(ds.calls.windows(2).all(|w| w[0].ts <= w[1].ts));

    let title = |a: Agent, id: &str| ds.session(a, id).and_then(|m| m.title.clone());
    assert_eq!(title(Agent::Codex, "0b5e5510-0000-4000-8000-000000000003").as_deref(), Some("Fix the build"));
    assert_eq!(title(Agent::Antigravity, conv).as_deref(), Some("Antigravity fixture"));
    assert_eq!(ds.session(Agent::Antigravity, conv).and_then(|m| m.cwd.as_deref()), Some("/home/dev/demo"));
}
