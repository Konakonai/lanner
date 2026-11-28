//! Compiles the translations in `po/` into the binary, so that no package
//! format needs a step to build and install message catalogs.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=po");
    // A source tree without po/ would build an English-only app without a
    // word of warning.
    let dir = fs::read_dir("po").expect("po/ is missing from the source tree");
    let mut paths: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    paths.sort();
    let mut out = String::from("pub(crate) static CATALOGS: &[Catalog] = &[\n");
    for path in paths {
        if path.extension().is_none_or(|e| e != "po") {
            continue;
        }
        let lang = path.file_stem().unwrap().to_string_lossy().into_owned();
        let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let (plural, mut messages) = parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        messages.sort_by(|a, b| a.0.cmp(&b.0));
        messages.dedup_by(|a, b| a.0 == b.0);
        writeln!(out, "    Catalog {{ lang: {lang:?}, plural: {plural:?}, messages: &[").unwrap();
        for (id, strs) in &messages {
            writeln!(out, "        ({id:?}, &{strs:?}),").unwrap();
        }
        out.push_str("    ] },\n");
    }
    out.push_str("];\n");
    fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("catalogs.rs"), out).unwrap();
}

#[derive(Default)]
struct Entry {
    ctxt: Option<String>,
    id: Option<String>,
    strs: Vec<(usize, String)>,
    fuzzy: bool,
}

enum Field {
    Ctxt,
    Id,
    Plural,
    Str(usize),
}

type Messages = Vec<(String, Vec<String>)>;

/// Reads a PO file: the Plural-Forms header and every translated message,
/// keyed gettext style (`context\u{4}id`). Fuzzy and untranslated entries
/// are left out, as msgfmt does.
fn parse(text: &str) -> Result<(String, Messages), String> {
    let mut plural = String::from("nplurals=2; plural=(n != 1);");
    let mut messages = Vec::new();
    let mut cur = Entry::default();
    let mut field: Option<Field> = None;
    let mut finish = |cur: &mut Entry, plural: &mut String| {
        let e = std::mem::take(cur);
        let Some(id) = e.id else { return };
        if e.fuzzy {
            return;
        }
        let mut strs = e.strs;
        strs.sort_by_key(|s| s.0);
        if id.is_empty() {
            if let Some(p) = strs.first().and_then(|s| s.1.lines().find_map(|l| l.strip_prefix("Plural-Forms:"))) {
                *plural = p.trim().to_string();
            }
            return;
        }
        if strs.is_empty() || strs.iter().any(|s| s.1.is_empty()) {
            return;
        }
        let key = match e.ctxt {
            Some(c) => format!("{c}\u{4}{id}"),
            None => id,
        };
        messages.push((key, strs.into_iter().map(|s| s.1).collect()));
    };
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let err = |m: &str| format!("line {}: {m}", n + 1);
        if line.is_empty() || line.starts_with("#~") {
            continue;
        }
        if let Some(rest) = line.strip_prefix('#') {
            if !cur.strs.is_empty() {
                finish(&mut cur, &mut plural);
            }
            if let Some(flags) = rest.strip_prefix(',') {
                cur.fuzzy |= flags.split(',').any(|f| f.trim() == "fuzzy");
            }
            continue;
        }
        if line.starts_with('"') {
            let s = unquote(line).ok_or_else(|| err("bad string"))?;
            match field {
                Some(Field::Ctxt) => cur.ctxt.get_or_insert_default().push_str(&s),
                Some(Field::Id) => cur.id.get_or_insert_default().push_str(&s),
                Some(Field::Plural) => {}
                Some(Field::Str(i)) => {
                    if let Some(x) = cur.strs.iter_mut().find(|x| x.0 == i) {
                        x.1.push_str(&s);
                    }
                }
                None => return Err(err("string outside an entry")),
            }
            continue;
        }
        let (kw, rest) = line.split_once(char::is_whitespace).ok_or_else(|| err("expected a keyword"))?;
        let s = unquote(rest.trim()).ok_or_else(|| err("bad string"))?;
        if matches!(kw, "msgctxt" | "msgid") && !cur.strs.is_empty() {
            finish(&mut cur, &mut plural);
        }
        field = Some(match kw {
            "msgctxt" => {
                cur.ctxt = Some(s);
                Field::Ctxt
            }
            "msgid" => {
                cur.id = Some(s);
                Field::Id
            }
            "msgid_plural" => Field::Plural,
            "msgstr" => {
                cur.strs.push((0, s));
                Field::Str(0)
            }
            _ => {
                let i = kw
                    .strip_prefix("msgstr[")
                    .and_then(|k| k.strip_suffix(']'))
                    .and_then(|k| k.parse().ok())
                    .ok_or_else(|| err("unknown keyword"))?;
                cur.strs.push((i, s));
                Field::Str(i)
            }
        });
    }
    finish(&mut cur, &mut plural);
    Ok((plural, messages))
}

fn unquote(s: &str) -> Option<String> {
    let inner = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next()? {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            other => other,
        });
    }
    Some(out)
}
