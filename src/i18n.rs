//! Translations for the app. The binary carries them (see `build.rs`).
//!
//! Strings are looked up by their English text, gettext style, so `po/*.po`
//! works with the usual tools: `po/update.sh` extracts the strings, then
//! msgmerge, Poedit or Weblate. The command line stays in English, since
//! scripts read its output.

use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) struct Catalog {
    lang: &'static str,
    /// The Plural-Forms header.
    plural: &'static str,
    /// Sorted by id.
    messages: &'static [(&'static str, &'static [&'static str])],
}

include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));

struct Active {
    catalog: &'static Catalog,
    plural: Plural,
}

static BUILT: OnceLock<Vec<Active>> = OnceLock::new();
/// 0 for English; otherwise 1-based index into `BUILT`.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

fn built() -> &'static [Active] {
    BUILT.get_or_init(|| CATALOGS.iter().map(|catalog| Active { catalog, plural: Plural::parse(catalog.plural) }).collect())
}

/// Picks the translation from a saved preference (`None` follows the system
/// locale, `Some("en")` selects English, or a catalog code such as `"zh_CN"`).
pub fn init(pref: Option<&str>) {
    set(pref);
}

/// Switches the active translation at runtime.
pub fn set(pref: Option<&str>) {
    let idx = match pref {
        Some(code) => pick_index([code]),
        None => {
            let names = gtk::glib::language_names();
            pick_index(names.iter().map(|s| s.as_str()))
        }
    };
    CURRENT.store(idx, Ordering::Relaxed);
}

/// Available language overrides as `(code, native_name)`.
pub fn available() -> Vec<(&'static str, &'static str)> {
    let mut out = vec![("en", "English")];
    for c in CATALOGS {
        out.push((c.lang, native_name(c.lang)));
    }
    out
}

fn native_name(code: &'static str) -> &'static str {
    match code {
        "zh_CN" => "简体中文",
        "zh_TW" => "繁體中文",
        "ja" => "日本語",
        "ko" => "한국어",
        "de" => "Deutsch",
        "fr" => "Français",
        "es" => "Español",
        "pt_BR" => "Português (Brasil)",
        "ru" => "Русский",
        _ => code,
    }
}

/// 1-based catalog index for the first of `names` that has a catalog, or 0 for English.
fn pick_index<'a>(names: impl IntoIterator<Item = &'a str>) -> usize {
    for name in names {
        let base = name.split(['.', '@']).next().unwrap_or(name);
        if matches!(base, "C" | "POSIX" | "en") || base.starts_with("en_") {
            return 0;
        }
        if let Some(pos) = built().iter().position(|a| a.catalog.lang == base) {
            return pos + 1;
        }
    }
    0
}

/// The language of the translation in use, such as "zh_CN"; None for English.
pub fn language() -> Option<&'static str> {
    active().map(|a| a.catalog.lang)
}

fn active() -> Option<&'static Active> {
    CURRENT.load(Ordering::Relaxed).checked_sub(1).and_then(|i| built().get(i))
}

fn lookup(a: &Active, id: &str) -> Option<&'static [&'static str]> {
    let m = a.catalog.messages;
    m.binary_search_by(|(k, _)| (*k).cmp(id)).ok().map(|i| m[i].1)
}

/// Translates a message.
pub fn tr(id: &'static str) -> &'static str {
    active().and_then(|a| lookup(a, id)).and_then(|s| s.first().copied()).unwrap_or(id)
}

/// Translates a message that needs a context to tell it from another with
/// the same English text, such as the month "May" and its short form.
pub fn trc(context: &'static str, id: &'static str) -> &'static str {
    active().and_then(|a| lookup(a, &format!("{context}\u{4}{id}"))).and_then(|s| s.first().copied()).unwrap_or(id)
}

/// Translates a message that depends on a count.
pub fn trn(one: &'static str, many: &'static str, n: u64) -> &'static str {
    let english = if n == 1 { one } else { many };
    let Some(a) = active() else { return english };
    match lookup(a, one) {
        Some(forms) => forms.get(a.plural.index(n)).or(forms.last()).copied().unwrap_or(english),
        None => english,
    }
}

/// Fills `{name}` placeholders, which translations may reorder.
pub fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = template.to_string();
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), &value.to_string());
    }
    out
}

/// A gettext plural rule such as `nplurals=3; plural=(n%10==1 ? 0 : ...);`.
struct Plural(Option<Expr>);

#[derive(Debug)]
enum Expr {
    N,
    Num(u64),
    Not(Box<Expr>),
    Bin(Box<Expr>, &'static str, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
}

impl Plural {
    fn parse(header: &str) -> Plural {
        let expr = header.split(';').find_map(|p| p.trim().strip_prefix("plural=")).and_then(|e| {
            let mut p = Parser { toks: tokens(e)?, at: 0 };
            let x = p.ternary()?;
            (p.at == p.toks.len()).then_some(x)
        });
        Plural(expr)
    }

    fn index(&self, n: u64) -> usize {
        match &self.0 {
            Some(e) => e.eval(n) as usize,
            None => usize::from(n != 1),
        }
    }
}

impl Expr {
    fn eval(&self, n: u64) -> u64 {
        match self {
            Expr::N => n,
            Expr::Num(v) => *v,
            Expr::Not(e) => u64::from(e.eval(n) == 0),
            Expr::If(c, a, b) => {
                if c.eval(n) != 0 {
                    a.eval(n)
                } else {
                    b.eval(n)
                }
            }
            Expr::Bin(a, op, b) => {
                let (x, y) = (a.eval(n), b.eval(n));
                match *op {
                    "||" => u64::from(x != 0 || y != 0),
                    "&&" => u64::from(x != 0 && y != 0),
                    "==" => u64::from(x == y),
                    "!=" => u64::from(x != y),
                    "<" => u64::from(x < y),
                    "<=" => u64::from(x <= y),
                    ">" => u64::from(x > y),
                    ">=" => u64::from(x >= y),
                    "+" => x.wrapping_add(y),
                    "-" => x.wrapping_sub(y),
                    "*" => x.wrapping_mul(y),
                    "/" => x.checked_div(y).unwrap_or(0),
                    _ => x.checked_rem(y).unwrap_or(0),
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    N,
    Num(u64),
    Op(&'static str),
}

fn tokens(s: &str) -> Option<Vec<Tok>> {
    const OPS: [&str; 18] = ["||", "&&", "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "!", "?", ":", "(", ")"];
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('n') {
            out.push(Tok::N);
            rest = r;
        } else if rest.starts_with(|c: char| c.is_ascii_digit()) {
            let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            out.push(Tok::Num(rest[..end].parse().ok()?));
            rest = &rest[end..];
        } else {
            let op = OPS.into_iter().find(|op| rest.starts_with(op))?;
            out.push(Tok::Op(op));
            rest = &rest[op.len()..];
        }
        rest = rest.trim_start();
    }
    Some(out)
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
}

impl Parser {
    fn eat(&mut self, op: &str) -> bool {
        let hit = matches!(self.toks.get(self.at), Some(Tok::Op(o)) if *o == op);
        self.at += usize::from(hit);
        hit
    }

    fn ternary(&mut self) -> Option<Expr> {
        let c = self.binary(0)?;
        if !self.eat("?") {
            return Some(c);
        }
        let a = self.ternary()?;
        if !self.eat(":") {
            return None;
        }
        let b = self.ternary()?;
        Some(Expr::If(Box::new(c), Box::new(a), Box::new(b)))
    }

    /// Binary operators by precedence, loosest first.
    fn binary(&mut self, level: usize) -> Option<Expr> {
        const LEVELS: [&[&str]; 6] = [&["||"], &["&&"], &["==", "!="], &["<=", ">=", "<", ">"], &["+", "-"], &["*", "/", "%"]];
        let Some(ops) = LEVELS.get(level) else { return self.unary() };
        let mut left = self.binary(level + 1)?;
        while let Some(Tok::Op(op)) = self.toks.get(self.at).cloned() {
            if !ops.contains(&op) {
                break;
            }
            self.at += 1;
            let right = self.binary(level + 1)?;
            left = Expr::Bin(Box::new(left), op, Box::new(right));
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<Expr> {
        let tok = self.toks.get(self.at).cloned()?;
        self.at += 1;
        match tok {
            Tok::N => Some(Expr::N),
            Tok::Num(v) => Some(Expr::Num(v)),
            Tok::Op("!") => Some(Expr::Not(Box::new(self.unary()?))),
            Tok::Op("(") => {
                let e = self.ternary()?;
                self.eat(")").then_some(e)
            }
            Tok::Op(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_rules() {
        let one = Plural::parse("nplurals=1; plural=0;");
        assert_eq!((one.index(1), one.index(5)), (0, 0));
        let two = Plural::parse("nplurals=2; plural=(n != 1);");
        assert_eq!((two.index(1), two.index(0), two.index(2)), (0, 1, 1));
        let ru = Plural::parse("nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);");
        let got: Vec<usize> = [1, 2, 5, 11, 21, 22, 25, 111].into_iter().map(|n| ru.index(n)).collect();
        assert_eq!(got, [0, 1, 2, 2, 0, 1, 2, 2]);
        assert_eq!(Plural::parse("nplurals=2; plural=n >;").index(3), 1);
    }

    #[test]
    fn language_choice() {
        assert_eq!(pick_index(["en_US.UTF-8", "zh_CN"]), 0);
        assert_eq!(pick_index(["C"]), 0);
        let idx = pick_index(["zh_CN.UTF-8", "zh_CN", "zh", "C"]);
        assert_eq!(built()[idx - 1].catalog.lang, "zh_CN");
        assert_eq!(pick_index(["zh_TW.UTF-8", "zh_TW", "zh", "C"]), 0);
    }

    #[test]
    fn every_translation_keeps_its_placeholders() {
        let names = |s: &str| {
            let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|x| x.0.to_string())).collect();
            v.sort();
            v
        };
        for c in CATALOGS {
            for (id, strs) in c.messages {
                let id = id.rsplit('\u{4}').next().unwrap_or(id);
                for s in *strs {
                    assert_eq!(names(id), names(s), "{}: {id:?} -> {s:?}", c.lang);
                }
            }
        }
    }

    #[test]
    fn fills_named_placeholders() {
        assert_eq!(fill("{a} of {b}", &[("b", &2), ("a", &"one")]), "one of 2");
    }
}
