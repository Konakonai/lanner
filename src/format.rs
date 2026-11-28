//! Number and time formatting shared by the CLI and the UI.

use chrono::{Datelike, Local, NaiveDate, Weekday};

use crate::i18n::{self, fill, tr, trc};

/// The units for 10⁴ and 10⁸ in languages that group large numbers by
/// myriads, where "4412万" reads better than "44.1M". Only token counts use
/// them: other units stay as developers write them everywhere.
fn myriads() -> Option<(&'static str, &'static str)> {
    let lang = i18n::language()?;
    if lang.starts_with("zh_TW") || lang.starts_with("zh_HK") {
        Some(("萬", "億"))
    } else if lang.starts_with("zh") {
        Some(("万", "亿"))
    } else if lang.starts_with("ja") {
        Some(("万", "億"))
    } else {
        None
    }
}

/// 10⁴ ≤ n: "1.2万", "4412万", "1.35亿".
fn in_myriads(f: f64, (wan, yi): (&str, &str)) -> String {
    if f < 1e6 {
        trim(format!("{:.1}", f / 1e4)) + wan
    } else if f < 1e8 {
        format!("{:.0}{wan}", f / 1e4)
    } else {
        trim(format!("{:.2}", f / 1e8)) + yi
    }
}

pub fn usd(v: f64) -> String {
    let a = v.abs();
    if a == 0.0 {
        "$0".into()
    } else if a < 0.01 {
        "<$0.01".into()
    } else if a < 100.0 {
        format!("${v:.2}")
    } else if a < 10_000.0 {
        format!("${}", group(v.round() as i64))
    } else {
        format!("${:.1}k", v / 1000.0)
    }
}

/// USD always with cents, for tables.
pub fn usd_exact(v: f64) -> String {
    if v != 0.0 && v.abs() < 0.01 {
        return format!("${v:.4}");
    }
    let cents = (v * 100.0).round() as i64;
    format!("${}.{:02}", group(cents / 100), (cents % 100).abs())
}

pub fn group(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

pub fn tokens(n: u64) -> String {
    let f = n as f64;
    if let Some(units) = myriads() {
        return if n < 10_000 { n.to_string() } else { in_myriads(f, units) };
    }
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => trim(format!("{:.1}", f / 1e3)) + "K",
        1_000_000..=999_999_999 => trim(format!("{:.1}", f / 1e6)) + "M",
        _ => trim(format!("{:.2}", f / 1e9)) + "B",
    }
}

fn trim(s: String) -> String {
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

pub fn count(n: u64) -> String {
    group(n as i64)
}

pub fn ms(v: f64) -> String {
    if v < 1000.0 {
        fill(tr("{n} ms"), &[("n", &format!("{v:.0}"))])
    } else if v < 60_000.0 {
        fill(tr("{n} s"), &[("n", &format!("{:.1}", v / 1000.0))])
    } else {
        fill(tr("{n} min"), &[("n", &format!("{:.1}", v / 60_000.0))])
    }
}

pub fn tps(v: f64) -> String {
    if v >= 100.0 { format!("{v:.0}") } else { format!("{v:.1}") }
}

/// The unit of output speed, next to a number from [`tps`].
pub fn tps_unit() -> &'static str {
    // TRANSLATORS: tokens per second, a compact unit after a number.
    tr("tok/s")
}

/// "128 tok/s"
pub fn speed(v: f64) -> String {
    format!("{} {}", tps(v), tps_unit())
}

pub fn percent(v: f64) -> String {
    if v >= 0.995 {
        "100%".into()
    } else if v < 0.001 && v > 0.0 {
        "<0.1%".into()
    } else {
        format!("{:.1}%", v * 100.0)
    }
}

/// How many times something: "4.2×", "37×".
pub fn multiple(v: f64) -> String {
    let n = if v < 10.0 { format!("{v:.1}") } else { format!("{v:.0}") };
    // TRANSLATORS: how many times as much, like "4.2×".
    fill(tr("{n}×"), &[("n", &n)])
}

/// "2h 14m", "45m", "30s"
pub fn span(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    let (d, h, m) = (s / 86400, (s % 86400) / 3600, (s % 3600) / 60);
    if d > 0 {
        // TRANSLATORS: a compact duration, days and hours.
        fill(tr("{d}d {h}h"), &[("d", &d), ("h", &h)])
    } else if h > 0 {
        // TRANSLATORS: a compact duration, hours and minutes.
        fill(tr("{h}h {m}m"), &[("h", &h), ("m", &format!("{m:02}"))])
    } else if m > 0 {
        // TRANSLATORS: a compact duration in minutes.
        fill(tr("{m}m"), &[("m", &m)])
    } else {
        // TRANSLATORS: a compact duration in seconds.
        fill(tr("{s}s"), &[("s", &s)])
    }
}

pub fn clock(ms: i64) -> String {
    crate::analytics::local(ms).format("%H:%M").to_string()
}

pub fn ago(ms: i64, now: i64) -> String {
    let d = now - ms;
    if d < 60_000 {
        tr("just now").into()
    } else if d < 3_600_000 {
        fill(tr("{n} min ago"), &[("n", &(d / 60_000))])
    } else if d < 86_400_000 {
        fill(tr("{n} h ago"), &[("n", &(d / 3_600_000))])
    } else {
        fill(tr("{n} d ago"), &[("n", &(d / 86_400_000))])
    }
}

pub fn day_title(d: NaiveDate) -> String {
    let today = Local::now().date_naive();
    match (today - d).num_days() {
        0 => tr("Today").into(),
        1 => tr("Yesterday").into(),
        _ => weekday(d.weekday()).into(),
    }
}

fn weekday(w: Weekday) -> &'static str {
    match w {
        Weekday::Mon => tr("Monday"),
        Weekday::Tue => tr("Tuesday"),
        Weekday::Wed => tr("Wednesday"),
        Weekday::Thu => tr("Thursday"),
        Weekday::Fri => tr("Friday"),
        Weekday::Sat => tr("Saturday"),
        Weekday::Sun => tr("Sunday"),
    }
}

fn weekday_short(w: Weekday) -> &'static str {
    match w {
        Weekday::Mon => trc("short weekday", "Mon"),
        Weekday::Tue => trc("short weekday", "Tue"),
        Weekday::Wed => trc("short weekday", "Wed"),
        Weekday::Thu => trc("short weekday", "Thu"),
        Weekday::Fri => trc("short weekday", "Fri"),
        Weekday::Sat => trc("short weekday", "Sat"),
        Weekday::Sun => trc("short weekday", "Sun"),
    }
}

fn month(m: u32) -> &'static str {
    [
        tr("January"),
        tr("February"),
        tr("March"),
        tr("April"),
        tr("May"),
        tr("June"),
        tr("July"),
        tr("August"),
        tr("September"),
        tr("October"),
        tr("November"),
        tr("December"),
    ][(m as usize + 11) % 12]
}

fn month_short(m: u32) -> &'static str {
    [
        trc("short month", "Jan"),
        trc("short month", "Feb"),
        trc("short month", "Mar"),
        trc("short month", "Apr"),
        trc("short month", "May"),
        trc("short month", "Jun"),
        trc("short month", "Jul"),
        trc("short month", "Aug"),
        trc("short month", "Sep"),
        trc("short month", "Oct"),
        trc("short month", "Nov"),
        trc("short month", "Dec"),
    ][(m as usize + 11) % 12]
}

/// Formats a date with a chrono format, taking the names for %A, %a, %B and
/// %b from the translation. A broken format falls back to ISO dates rather
/// than failing.
pub fn date(d: NaiveDate, template: &str) -> String {
    use std::fmt::Write;
    let t = template
        .replace("%A", weekday(d.weekday()))
        .replace("%a", weekday_short(d.weekday()))
        .replace("%B", month(d.month()))
        .replace("%b", month_short(d.month()));
    let mut out = String::new();
    match write!(out, "{}", d.format(&t)) {
        Ok(()) => out,
        Err(_) => d.format("%Y-%m-%d").to_string(),
    }
}

pub fn date_long(d: NaiveDate) -> String {
    // TRANSLATORS: a chrono date format, like "November 27, 2026". %B and
    // %b are month names, %A and %a weekday names, all translated here too.
    date(d, tr("%B %-d, %Y"))
}

pub fn date_short(d: NaiveDate) -> String {
    // TRANSLATORS: a chrono date format for chart labels, like "Nov 27".
    date(d, tr("%b %-d"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_in_myriads() {
        let zh = ("万", "亿");
        let got: Vec<String> =
            [12_345.0, 72_000.0, 999_999.0, 51_260_000.0, 172_000_000.0, 1_000_000_000.0].into_iter().map(|f| in_myriads(f, zh)).collect();
        assert_eq!(got, ["1.2万", "7.2万", "100万", "5126万", "1.72亿", "10亿"]);
        // The command line and untranslated runs stay in thousands.
        assert_eq!(tokens(51_260_000), "51.3M");
    }
}
