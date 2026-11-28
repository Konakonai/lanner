//! Live plan limits, only when the user turns them on.
//!
//! Claude Code and Codex keep their sign-in on disk. Lanner reads it, never
//! renews or stores it, and asks Anthropic and OpenAI how much of each limit
//! window is used, the same requests the agents' own usage screens make.
//! Renewing a sign-in would replace the agent's saved one and could log it
//! out, so an expired sign-in is reported and left for the agent to renew.
//!
//! Without this, Codex limits come from its logs, which only move when Codex
//! runs on this computer and miss use from other devices.

use std::fs;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::analytics;
use crate::format;
use crate::i18n::{fill, tr};
use crate::model::{Agent, QuotaWindow, window_label};
use crate::sources::Locations;

/// How often the app asks again.
pub const INTERVAL: Duration = Duration::from_secs(300);

/// Logs this much newer than the last answer win over it: the check has been
/// failing while the agent kept running here.
const STALE_MS: i64 = 15 * 60 * 1000;

const CLAUDE_USAGE: &str = "https://api.anthropic.com/api/oauth/usage";
const CHATGPT_BACKEND: &str = "https://chatgpt.com/backend-api";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    /// No saved sign-in with a plan, for example an API key.
    NotSignedIn,
    /// The saved sign-in ran out, at this time (Unix milliseconds) when the
    /// file says so, or the provider turned it down. The agent renews it on
    /// its next start.
    Expired(Option<i64>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub agent: Agent,
    pub outcome: Outcome,
}

/// One round of checks. Holds no secrets, so it is cached for the CLI.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Unix milliseconds.
    pub at: i64,
    pub windows: Vec<QuotaWindow>,
    pub checks: Vec<Check>,
}

impl Snapshot {
    pub fn check(&self, agent: Agent) -> Option<&Outcome> {
        self.checks.iter().find(|c| c.agent == agent).map(|c| &c.outcome)
    }

    /// Keeps the previous answer for agents whose check failed this time, so
    /// a network hiccup or an expired sign-in does not swap good numbers for
    /// older ones from the logs. Each window keeps its own `observed_at`.
    pub fn carry_over(&mut self, prev: &Snapshot) {
        for c in &self.checks {
            if matches!(c.outcome, Outcome::Expired(_) | Outcome::Failed(_)) {
                self.windows.extend(prev.windows.iter().filter(|w| w.agent == c.agent).cloned());
            }
        }
    }
}

/// Asks both providers at once. Blocking; run it off the UI thread.
pub fn fetch(loc: &Locations, claude_plan: Option<String>) -> Snapshot {
    let now = chrono::Utc::now().timestamp_millis();
    let http = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).build().new_agent();
    let (claude, codex) = std::thread::scope(|s| {
        let a = s.spawn(|| claude(&http, loc, now, claude_plan));
        let b = s.spawn(|| codex(&http, loc, now));
        let failed = || Err(Outcome::Failed("check crashed".into()));
        (a.join().unwrap_or_else(|_| failed()), b.join().unwrap_or_else(|_| failed()))
    });
    let mut snap = Snapshot { at: now, ..Default::default() };
    for (agent, result) in [(Agent::Claude, claude), (Agent::Codex, codex)] {
        let outcome = match result {
            Ok(windows) => {
                snap.windows.extend(windows);
                Outcome::Ok
            }
            Err(o) => o,
        };
        snap.checks.push(Check { agent, outcome });
    }
    snap
}

/// What to tell the user about a check that did not work. None when it
/// worked, or when there is no sign-in with a plan to check.
pub fn problem(agent: Agent, outcome: &Outcome) -> Option<String> {
    let command = match agent {
        Agent::Codex => "codex",
        _ => "claude",
    };
    let date = |ms: i64| format::date_short(analytics::local(ms).date_naive());
    Some(match outcome {
        Outcome::Ok | Outcome::NotSignedIn => return None,
        // Claude Code inside Claude Desktop signs in through the app, which
        // leaves the claude command's sign-in to run out.
        Outcome::Expired(Some(at)) if agent == Agent::Claude => fill(
            tr("The sign-in saved by the claude command expired on {date}. Running claude renews it; Claude Desktop keeps its own \
                sign-in, which Lanner can't use."),
            &[("date", &date(*at))],
        ),
        Outcome::Expired(Some(at)) => fill(
            tr("The sign-in saved by {command} expired on {date}. Running {command} renews it."),
            &[("command", &command), ("date", &date(*at))],
        ),
        Outcome::Expired(None) => fill(tr("The saved sign-in no longer works. Run {command} to sign in again."), &[("command", &command)]),
        Outcome::Failed(e) => fill(tr("The check failed: {error}"), &[("error", e)]),
    })
}

/// Uses what a provider said about an agent's limits in place of what the
/// agent's logs last said, unless the logs are clearly newer.
pub fn merge(quotas: &mut Vec<QuotaWindow>, online: &[QuotaWindow]) {
    let newest = |list: &[QuotaWindow], agent: Agent| list.iter().filter(|q| q.agent == agent).map(|q| q.observed_at).max();
    let mut agents: Vec<Agent> = online.iter().map(|q| q.agent).collect();
    agents.sort();
    agents.dedup();
    for agent in agents {
        let asked = newest(online, agent).unwrap_or(0);
        if newest(quotas, agent).is_some_and(|logged| logged > asked + STALE_MS) {
            continue;
        }
        quotas.retain(|q| q.agent != agent);
        quotas.extend(online.iter().filter(|q| q.agent == agent).cloned());
    }
}

fn cache_file(cache_dir: &Path) -> std::path::PathBuf {
    cache_dir.join("limits.json")
}

pub fn load(cache_dir: &Path) -> Option<Snapshot> {
    serde_json::from_slice(&fs::read(cache_file(cache_dir)).ok()?).ok()
}

/// The app and the command line both write this, so replace it atomically.
pub fn save(cache_dir: &Path, snap: &Snapshot) {
    let _ = fs::create_dir_all(cache_dir);
    let Ok(bytes) = serde_json::to_vec(snap) else { return };
    let tmp = cache_dir.join(format!("limits.json.{}", std::process::id()));
    if fs::write(&tmp, bytes).is_ok() && fs::rename(&tmp, cache_file(cache_dir)).is_err() {
        let _ = fs::remove_file(tmp);
    }
}

/// Forgets the last answer when checks are turned off.
pub fn clear(cache_dir: &Path) {
    let _ = fs::remove_file(cache_file(cache_dir));
}

/// The cached answer if it is recent enough, else a fresh one, for the
/// command line.
pub fn current(loc: &Locations, cache_dir: &Path, claude_plan: Option<String>) -> Snapshot {
    let prev = load(cache_dir);
    let now = chrono::Utc::now().timestamp_millis();
    if let Some(p) = &prev
        && (0..INTERVAL.as_millis() as i64).contains(&(now - p.at))
    {
        return p.clone();
    }
    let mut snap = fetch(loc, claude_plan);
    if let Some(p) = &prev {
        snap.carry_over(p);
    }
    save(cache_dir, &snap);
    snap
}

fn claude(http: &ureq::Agent, loc: &Locations, now: i64, plan: Option<String>) -> Result<Vec<QuotaWindow>, Outcome> {
    // The newest sign-in wins when several config folders have one.
    let mut best: Option<(i64, String)> = None;
    for dir in &loc.claude {
        let Ok(text) = fs::read_to_string(dir.join(".credentials.json")) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        let o = &v["claudeAiOauth"];
        if let Some(token) = o["accessToken"].as_str() {
            let expires = o["expiresAt"].as_i64().unwrap_or(i64::MAX);
            if best.as_ref().is_none_or(|(e, _)| expires > *e) {
                best = Some((expires, token.to_string()));
            }
        }
    }
    let Some((expires, token)) = best else { return Err(Outcome::NotSignedIn) };
    if expires <= now + 30_000 {
        return Err(Outcome::Expired(Some(expires)));
    }
    let v = get(http, CLAUDE_USAGE, &[("Authorization", format!("Bearer {token}")), ("anthropic-beta", "oauth-2025-04-20".into())])?;
    let out = claude_windows(&v, now, plan);
    if out.is_empty() {
        return Err(Outcome::Failed("no limits in the reply".into()));
    }
    Ok(out)
}

fn claude_windows(v: &Value, now: i64, plan: Option<String>) -> Vec<QuotaWindow> {
    let mut out = Vec::new();
    for (key, minutes, model) in
        [("five_hour", 300, ""), ("seven_day", 10080, ""), ("seven_day_opus", 10080, "Opus"), ("seven_day_sonnet", 10080, "Sonnet")]
    {
        let w = &v[key];
        let Some(used) = w["utilization"].as_f64() else { continue };
        // Per-model weekly windows only matter once that model was used.
        if !model.is_empty() && used <= 0.0 {
            continue;
        }
        // A window with no reset time has not started: it starts on the next request.
        let resets_at = w["resets_at"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp())
            .unwrap_or(now / 1000 + minutes as i64 * 60);
        let mut label = window_label(minutes);
        if !model.is_empty() {
            label = format!("{label} · {model}");
        }
        out.push(QuotaWindow {
            agent: Agent::Claude,
            label,
            window_minutes: minutes,
            used_percent: used,
            resets_at,
            observed_at: now,
            plan: plan.clone(),
            online: true,
        });
    }
    out
}

fn codex(http: &ureq::Agent, loc: &Locations, now: i64) -> Result<Vec<QuotaWindow>, Outcome> {
    let found = loc.codex.iter().find_map(|home| {
        let text = fs::read_to_string(home.join("auth.json")).ok()?;
        Some((home, serde_json::from_str::<Value>(&text).ok()?))
    });
    let Some((home, auth)) = found else { return Err(Outcome::NotSignedIn) };
    // API-key sign-ins have no plan and so no plan limits.
    let Some(token) = auth["tokens"]["access_token"].as_str() else { return Err(Outcome::NotSignedIn) };
    let base = fs::read_to_string(home.join("config.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("chatgpt_base_url")?.as_str().map(str::to_string))
        .unwrap_or_else(|| CHATGPT_BACKEND.to_string());
    let base = base.trim_end_matches('/');
    // Codex itself uses the second path when pointed at a non-ChatGPT backend.
    let url = if base.contains("/backend-api") { format!("{base}/wham/usage") } else { format!("{base}/api/codex/usage") };
    let mut headers = vec![("Authorization", format!("Bearer {token}"))];
    if let Some(id) = auth["tokens"]["account_id"].as_str() {
        headers.push(("ChatGPT-Account-Id", id.to_string()));
    }
    let v = get(http, &url, &headers)?;
    let plan = v["plan_type"].as_str().map(str::to_string);
    let mut out = Vec::new();
    codex_windows(&mut out, &v["rate_limit"], "", &plan, now);
    for extra in v["additional_rate_limits"].as_array().into_iter().flatten() {
        let name = extra["limit_name"].as_str().or_else(|| extra["metered_feature"].as_str()).unwrap_or("other");
        codex_windows(&mut out, &extra["rate_limit"], name, &plan, now);
    }
    if out.is_empty() {
        return Err(Outcome::Failed("no limits in the reply".into()));
    }
    Ok(out)
}

fn codex_windows(out: &mut Vec<QuotaWindow>, rl: &Value, name: &str, plan: &Option<String>, now: i64) {
    for key in ["primary_window", "secondary_window"] {
        let w = &rl[key];
        let Some(used) = w["used_percent"].as_f64() else { continue };
        let minutes = (w["limit_window_seconds"].as_i64().unwrap_or(0) / 60) as u32;
        let resets_at = w["reset_at"]
            .as_i64()
            .or_else(|| w["reset_after_seconds"].as_i64().map(|s| now / 1000 + s))
            .unwrap_or(now / 1000 + minutes as i64 * 60);
        let mut label = window_label(minutes);
        if !name.is_empty() {
            label = format!("{label} · {name}");
        }
        out.push(QuotaWindow {
            agent: Agent::Codex,
            label,
            window_minutes: minutes,
            used_percent: used,
            resets_at,
            observed_at: now,
            plan: plan.clone(),
            online: true,
        });
    }
}

fn get(http: &ureq::Agent, url: &str, headers: &[(&str, String)]) -> Result<Value, Outcome> {
    let mut req = http.get(url).header("User-Agent", concat!("lanner/", env!("CARGO_PKG_VERSION"))).header("Accept", "application/json");
    for (k, v) in headers {
        req = req.header(*k, v.as_str());
    }
    match req.call() {
        Ok(mut resp) => {
            let bytes = resp.body_mut().with_config().limit(1 << 20).read_to_vec().map_err(|e| Outcome::Failed(e.to_string()))?;
            serde_json::from_slice(&bytes).map_err(|e| Outcome::Failed(format!("unexpected reply: {e}")))
        }
        // 403 is not treated as expired: chatgpt.com answers it for blocked
        // requests too.
        Err(ureq::Error::StatusCode(401)) => Err(Outcome::Expired(None)),
        Err(ureq::Error::StatusCode(code)) => Err(Outcome::Failed(format!("HTTP {code}"))),
        Err(e) => Err(Outcome::Failed(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_reply_becomes_windows() {
        let v: Value = serde_json::from_str(
            r#"{"five_hour":{"utilization":12.0,"resets_at":"2026-11-28T10:00:00.123+00:00"},
                "seven_day":{"utilization":64.5,"resets_at":"2026-12-01T08:00:00+00:00"},
                "seven_day_opus":{"utilization":0.0,"resets_at":null},
                "seven_day_sonnet":{"utilization":3.0,"resets_at":null},
                "extra_usage":{"is_enabled":false}}"#,
        )
        .unwrap();
        let now = 1_795_000_000_000;
        let out = claude_windows(&v, now, Some("Max 5x".into()));
        let labels: Vec<&str> = out.iter().map(|q| q.label.as_str()).collect();
        assert_eq!(labels, ["5-hour", "Weekly", "Weekly · Sonnet"]);
        assert_eq!(out[0].resets_at, 1_795_860_000);
        assert_eq!(out[1].used_percent, 64.5);
        // Not started yet: resets a full window from now.
        assert_eq!(out[2].resets_at, now / 1000 + 7 * 86400);
        assert!(out.iter().all(|q| q.online && q.agent == Agent::Claude && q.plan.as_deref() == Some("Max 5x")));
    }

    #[test]
    fn codex_reply_becomes_windows() {
        let v: Value = serde_json::from_str(
            r#"{"plan_type":"plus","rate_limit":{"allowed":true,"limit_reached":false,
                "primary_window":{"used_percent":0,"limit_window_seconds":18000,"reset_after_seconds":18000,"reset_at":1795900000},
                "secondary_window":{"used_percent":99,"limit_window_seconds":604800,"reset_after_seconds":58000,"reset_at":1795950000}},
                "credits":{"has_credits":false,"unlimited":false,"balance":"0"}}"#,
        )
        .unwrap();
        let mut out = Vec::new();
        codex_windows(&mut out, &v["rate_limit"], "", &Some("plus".into()), 1_795_890_000_000);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].label.as_str(), out[0].used_percent, out[0].resets_at), ("5-hour", 0.0, 1795900000));
        assert_eq!((out[1].label.as_str(), out[1].used_percent, out[1].window_minutes), ("Weekly", 99.0, 10080));
        assert!(out.iter().all(|q| q.online && q.plan.as_deref() == Some("plus")));
    }

    #[test]
    fn online_windows_replace_log_windows() {
        let w = |agent, label: &str, online| QuotaWindow {
            agent,
            label: label.into(),
            window_minutes: 10080,
            used_percent: 1.0,
            resets_at: 0,
            observed_at: 0,
            plan: None,
            online,
        };
        let mut q = vec![w(Agent::Codex, "Weekly", false), w(Agent::Codex, "Weekly · premium", false), w(Agent::Grok, "Weekly", false)];
        merge(&mut q, &[w(Agent::Codex, "Weekly", true)]);
        assert_eq!(q.len(), 2);
        assert!(q.iter().any(|x| x.agent == Agent::Grok));
        assert!(q.iter().filter(|x| x.agent == Agent::Codex).all(|x| x.online));

        // Logs well past the last answer win.
        let mut logged = w(Agent::Codex, "Weekly", false);
        logged.observed_at = STALE_MS + 1;
        let mut q = vec![logged];
        merge(&mut q, &[w(Agent::Codex, "Weekly", true)]);
        assert!(!q[0].online);
    }

    #[test]
    fn failed_checks_keep_the_last_answer() {
        let prev = Snapshot {
            at: 1,
            windows: vec![QuotaWindow {
                agent: Agent::Claude,
                label: "5-hour".into(),
                window_minutes: 300,
                used_percent: 40.0,
                resets_at: 0,
                observed_at: 1,
                plan: None,
                online: true,
            }],
            checks: vec![],
        };
        let mut snap = Snapshot { at: 2, windows: vec![], checks: vec![Check { agent: Agent::Claude, outcome: Outcome::Expired(None) }] };
        snap.carry_over(&prev);
        assert_eq!(snap.windows.len(), 1);
        snap.checks[0].outcome = Outcome::NotSignedIn;
        snap.windows.clear();
        snap.carry_over(&prev);
        assert!(snap.windows.is_empty());
    }
}
