//! Subscription plans: which plan an agent is on, what it lists for, and what
//! it costs over a stretch of days, to set against the API value of the work.
//!
//! Prices are US list prices as of November 2026. Providers change them often
//! and charge differently by country and billing cycle, so Preferences lets
//! the user correct every one.

use std::collections::HashMap;

use chrono::NaiveDate;
use serde_json::Value;

use crate::analytics;
use crate::i18n::{fill, tr};
use crate::ingest::Dataset;
use crate::model::{Agent, Call};
use crate::settings::Settings;
use crate::sources::Locations;

pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    /// US dollars per month.
    pub usd: f64,
}

const fn p(id: &'static str, name: &'static str, usd: f64) -> Preset {
    Preset { id, name, usd }
}

const CLAUDE: &[Preset] = &[
    p("pro", "Pro", 20.0),
    p("max", "Max", 100.0),
    p("ultra", "Ultra", 200.0),
    p("team", "Team", 25.0),
    p("team-premium", "Team Premium", 125.0),
];
const CODEX: &[Preset] = &[
    p("go", "Go", 8.0),
    p("plus", "Plus", 20.0),
    p("pro-100", "Pro 100", 100.0),
    p("pro-200", "Pro 200", 200.0),
    p("pro-500", "Pro 500", 500.0),
    p("business", "Business", 25.0),
    p("business-premium", "Business Premium", 125.0),
];
const ANTIGRAVITY: &[Preset] = &[
    p("ai-plus", "Google AI Plus", 4.99),
    p("ai-pro", "Google AI Pro", 19.99),
    p("ai-ultra-5x", "Google AI Ultra 5x", 99.99),
    p("ai-ultra-20x", "Google AI Ultra 20x", 199.99),
];
// The X Subscription (replaced standalone SuperGrok tiers in October 2026).
const GROK: &[Preset] =
    &[p("plus", "X Plus", 8.0), p("premium", "X Premium", 30.0), p("super", "X Super", 100.0), p("ultra", "X Ultra", 200.0)];

pub fn presets(agent: Agent) -> &'static [Preset] {
    match agent {
        Agent::Claude => CLAUDE,
        Agent::Codex => CODEX,
        Agent::Antigravity => ANTIGRAVITY,
        Agent::Grok => GROK,
        Agent::Pi => &[],
    }
}

/// Maps retired preset ids from older settings files to their current equivalents.
pub fn canonical_id(agent: Agent, id: &str) -> &str {
    match (agent, id) {
        (Agent::Claude, "max-5x") => "max",
        (Agent::Claude, "max-20x") => "ultra",
        (Agent::Codex, "pro-5x") => "pro-100",
        (Agent::Codex, "pro-20x") => "pro-200",
        (Agent::Grok, "supergrok") => "premium",
        _ => id,
    }
}

pub fn preset(agent: Agent, id: &str) -> Option<&'static Preset> {
    let id = canonical_id(agent, id);
    presets(agent).iter().find(|p| p.id == id)
}

/// How an agent's usage is paid for.
#[derive(Clone, Debug, PartialEq)]
pub enum Billing {
    /// Not known; left out of plan totals.
    Unknown,
    /// Pays the API price per token, so the API value is the bill.
    PerToken,
    /// A flat monthly subscription.
    Plan { name: String, usd_per_month: f64 },
}

/// A plan found in an agent's own files.
#[derive(Clone, Debug, PartialEq)]
pub struct Detected {
    pub agent: Agent,
    /// The matching preset, when the plan has a list price.
    pub preset: Option<&'static str>,
    pub name: String,
    /// The program whose files told us, for "Detected from …".
    pub from: &'static str,
}

/// Claude Code records the account's plan and rate-limit tier in
/// `.claude.json`, in `CLAUDE_CONFIG_DIR` when set and otherwise in the home
/// folder. Only those fields are read.
pub fn detect_claude(loc: &Locations) -> Option<Detected> {
    let candidates = loc.claude.iter().map(|d| d.join(".claude.json")).chain([loc.home.join(".claude.json")]);
    for path in candidates {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        let Some(acct) = v.get("oauthAccount").filter(|a| a.is_object()) else { continue };
        let field = |k: &str| acct.get(k).and_then(Value::as_str).unwrap_or("");
        let tier = format!("{} {}", field("userRateLimitTier"), field("organizationRateLimitTier"));
        let (preset, name) = match field("organizationType") {
            _ if tier.contains("ultra") || tier.contains("max_20x") => (Some("ultra"), "Ultra"),
            _ if tier.contains("max_5x") => (Some("max"), "Max"),
            "claude_ultra" => (Some("ultra"), "Ultra"),
            "claude_max" => (Some("max"), "Max"),
            "claude_pro" => (Some("pro"), "Pro"),
            "claude_team" => (Some("team"), "Team"),
            "claude_enterprise" => (None, "Enterprise"),
            _ => continue,
        };
        return Some(Detected { agent: Agent::Claude, preset, name: name.to_string(), from: "Claude Code" });
    }
    None
}

/// Codex reports a plan type with its rate limits.
pub fn detect_codex(plan_type: &str) -> Option<Detected> {
    let (preset, name) = match plan_type.to_ascii_lowercase().as_str() {
        "free" | "" => return None,
        "go" => (Some("go"), "Go".to_string()),
        "plus" => (Some("plus"), "Plus".to_string()),
        "pro" | "pro200" | "pro_200" | "pro-200" => (Some("pro-200"), "Pro 200".to_string()),
        "prolite" | "pro_lite" | "pro-lite" | "pro100" | "pro_100" | "pro-100" => (Some("pro-100"), "Pro 100".to_string()),
        "pro500" | "pro_500" | "pro-500" => (Some("pro-500"), "Pro 500".to_string()),
        "team" | "business" => (Some("business"), "Business".to_string()),
        other => (None, capitalize(other)),
    };
    Some(Detected { agent: Agent::Codex, preset, name, from: "Codex" })
}

/// A plan name as the agent reports it, made readable: Codex says "prolite".
pub fn display_name(agent: Agent, raw: &str) -> String {
    match agent {
        Agent::Codex => detect_codex(raw).map(|d| d.name).unwrap_or_else(|| capitalize(raw)),
        _ => raw.to_string(),
    }
}

/// The plan type in the newest Codex limit report, online or from the logs.
pub fn codex_plan(ds: &Dataset) -> Option<String> {
    ds.quotas.iter().filter(|q| q.agent == Agent::Codex && q.plan.is_some()).max_by_key(|q| q.observed_at).and_then(|q| q.plan.clone())
}

/// Every plan Lanner can tell on its own.
pub fn detect(loc: &Locations, ds: &Dataset) -> Vec<Detected> {
    detect_claude(loc).into_iter().chain(codex_plan(ds).as_deref().and_then(detect_codex)).collect()
}

/// The user's choice where there is one, else the detected plan at its list price.
pub fn billing(agent: Agent, settings: &Settings, detected: &[Detected]) -> Billing {
    if let Some(c) = settings.plan(agent) {
        return match c.plan.as_str() {
            "none" => Billing::Unknown,
            "api" => Billing::PerToken,
            "custom" => Billing::Plan { name: "Custom".into(), usd_per_month: c.usd_per_month },
            id => Billing::Plan {
                name: preset(agent, id).map(|p| p.name.to_string()).unwrap_or_else(|| capitalize(id)),
                usd_per_month: c.usd_per_month,
            },
        };
    }
    match detected.iter().find(|d| d.agent == agent).and_then(|d| d.preset).and_then(|id| preset(agent, id)) {
        Some(p) => Billing::Plan { name: p.name.to_string(), usd_per_month: p.usd },
        None => Billing::Unknown,
    }
}

pub fn billings(settings: &Settings, detected: &[Detected]) -> HashMap<Agent, Billing> {
    Agent::ALL.into_iter().map(|a| (a, billing(a, settings, detected))).collect()
}

/// "Claude Max 5x ($100 a month), Codex Plus ($20 a month)"
pub fn describe(billing: &HashMap<Agent, Billing>) -> String {
    Agent::ALL
        .into_iter()
        .filter_map(|a| match billing.get(&a) {
            Some(Billing::Plan { name, usd_per_month }) => Some(fill(
                // TRANSLATORS: a plan and its price, like "Claude Pro ($20.00 a month)".
                tr("{agent} {plan} ({amount} a month)"),
                &[("agent", &a.label()), ("plan", name), ("amount", &crate::format::usd(*usd_per_month))],
            )),
            _ => None,
        })
        .collect::<Vec<_>>()
        // TRANSLATORS: what separates the items of a list.
        .join(tr(", "))
}

/// A monthly price spread over the days of a year.
pub fn daily(usd_per_month: f64) -> f64 {
    usd_per_month * 12.0 / 365.0
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    /// Plan prices over the period.
    pub plans_usd: f64,
    /// API value of the agents on those plans over the same period.
    pub covered_usd: f64,
}

impl Summary {
    /// How many times its price the work on plans was worth.
    pub fn multiple(&self) -> Option<f64> {
        (self.plans_usd >= 0.01).then(|| self.covered_usd / self.plans_usd)
    }
}

/// Plan prices over `first..=last` against the API value of the agents on
/// those plans. A plan counts from the first day its agent appears in the
/// logs, so a year view does not charge for months before it was used.
pub fn summarize(ds: &Dataset, calls: &[Call], first: NaiveDate, last: NaiveDate, billing: &HashMap<Agent, Billing>) -> Summary {
    let mut s = Summary::default();
    for (agent, b) in billing {
        let Billing::Plan { usd_per_month, .. } = b else { continue };
        let Some(seen) = ds.calls.iter().find(|c| c.agent == *agent).map(|c| analytics::date_of(c.ts)) else { continue };
        let from = first.max(seen);
        if from > last {
            continue;
        }
        s.plans_usd += daily(*usd_per_month) * ((last - from).num_days() + 1) as f64;
        s.covered_usd += calls.iter().filter(|c| c.agent == *agent).map(|c| c.usd).sum::<f64>();
    }
    s
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tokens;
    use crate::settings::PlanChoice;

    fn locations(dir: &std::path::Path) -> Locations {
        Locations {
            home: dir.to_path_buf(),
            claude: vec![dir.join(".claude")],
            codex: vec![],
            antigravity: vec![],
            pi: vec![],
            grok: vec![],
        }
    }

    #[test]
    fn claude_plan_from_settings_file() {
        let dir = std::env::temp_dir().join(format!("lanner-plans-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(".claude.json");
        for (account, want) in [
            (r#"{"organizationType":"claude_max","userRateLimitTier":"default_claude_max_20x"}"#, Some("ultra")),
            (r#"{"organizationType":"claude_max","organizationRateLimitTier":"default_claude_max_5x"}"#, Some("max")),
            (r#"{"organizationType":"claude_pro"}"#, Some("pro")),
            (r#"{"organizationType":"claude_team"}"#, Some("team")),
            (r#"{"organizationType":"claude_enterprise"}"#, None),
        ] {
            std::fs::write(&file, format!(r#"{{"numStartups":3,"oauthAccount":{account}}}"#)).unwrap();
            let d = detect_claude(&locations(&dir)).expect("detected");
            assert_eq!(d.preset, want, "{account}");
        }
        std::fs::write(&file, r#"{"numStartups":3}"#).unwrap();
        assert!(detect_claude(&locations(&dir)).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn codex_plan_types() {
        assert_eq!(detect_codex("plus").and_then(|d| d.preset), Some("plus"));
        assert_eq!(detect_codex("prolite").map(|d| d.name), Some("Pro 100".into()));
        assert_eq!(detect_codex("pro500").and_then(|d| d.preset), Some("pro-500"));
        assert!(detect_codex("free").is_none());
        assert_eq!(display_name(Agent::Codex, "edu"), "Edu");
    }

    #[test]
    fn user_choice_beats_detection() {
        let detected = detect_codex("plus").into_iter().collect::<Vec<_>>();
        let mut s = Settings::default();
        assert_eq!(billing(Agent::Codex, &s, &detected), Billing::Plan { name: "Plus".into(), usd_per_month: 20.0 });
        // Legacy preset id still resolves cleanly.
        s.plans.insert("codex".into(), PlanChoice { plan: "pro-5x".into(), usd_per_month: 90.0 });
        assert_eq!(billing(Agent::Codex, &s, &detected), Billing::Plan { name: "Pro 100".into(), usd_per_month: 90.0 });
        s.plans.insert("codex".into(), PlanChoice { plan: "api".into(), usd_per_month: 0.0 });
        assert_eq!(billing(Agent::Codex, &s, &detected), Billing::PerToken);
        assert_eq!(billing(Agent::Grok, &s, &detected), Billing::Unknown);
    }

    #[test]
    fn plans_count_from_first_use() {
        let day = |d: u32| NaiveDate::from_ymd_opt(2026, 11, d).unwrap();
        let call = |d: u32, usd: f64| Call {
            agent: Agent::Claude,
            ts: crate::analytics::local_midnight(day(d)) + 3_600_000,
            usd,
            tokens: Tokens { input: 1, ..Default::default() },
            ..Default::default()
        };
        let ds = Dataset { calls: vec![call(21, 30.0), call(28, 50.0)], ..Default::default() };
        let billing = HashMap::from([(Agent::Claude, Billing::Plan { name: "Max 5x".into(), usd_per_month: 100.0 })]);
        // November 1 to 28, but Claude first appears on the 21st: 8 days.
        let s = summarize(&ds, &ds.calls, day(1), day(28), &billing);
        assert!((s.plans_usd - daily(100.0) * 8.0).abs() < 1e-9);
        assert_eq!(s.covered_usd, 80.0);
        assert!((s.multiple().unwrap() - 80.0 / (daily(100.0) * 8.0)).abs() < 1e-9);
        assert!(summarize(&ds, &[], day(1), day(20), &billing).multiple().is_none());
    }
}
