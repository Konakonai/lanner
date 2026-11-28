//! User settings, kept in `~/.config/lanner/settings.toml`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::Agent;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Interface language override: `"en"` for English, a catalog code such as
    /// `"zh_CN"`, or `None` to follow the system locale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Ask Anthropic and OpenAI how much of the Claude and Codex plan limits
    /// is used, with the sign-ins those agents saved.
    #[serde(default)]
    pub online_limits: bool,
    /// How each agent is paid for, by agent slug. Agents missing here use
    /// the plan Lanner detected, if any.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plans: BTreeMap<String, PlanChoice>,
}

/// A plan picked in Preferences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanChoice {
    /// A preset id from [`crate::plans::presets`], `custom`, `api` (pays per
    /// token) or `none`.
    pub plan: String,
    /// US dollars per month, for subscriptions.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub usd_per_month: f64,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

impl Settings {
    pub fn path(config_dir: &Path) -> PathBuf {
        config_dir.join("settings.toml")
    }

    pub fn load(config_dir: &Path) -> Settings {
        fs::read_to_string(Self::path(config_dir)).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self, config_dir: &Path) -> anyhow::Result<()> {
        fs::create_dir_all(config_dir)?;
        let body = toml::to_string_pretty(self)?;
        let path = Self::path(config_dir);
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, format!("# Lanner settings, written by Preferences. Safe to edit by hand.\n\n{body}"))?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn plan(&self, agent: Agent) -> Option<&PlanChoice> {
        self.plans.get(agent.slug())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("lanner-settings-{}", std::process::id()));
        let mut s = Settings { online_limits: true, ..Default::default() };
        s.plans.insert("claude".into(), PlanChoice { plan: "max-5x".into(), usd_per_month: 100.0 });
        s.plans.insert("pi".into(), PlanChoice { plan: "api".into(), usd_per_month: 0.0 });
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        let text = fs::read_to_string(Settings::path(&dir)).unwrap();
        assert!(text.starts_with("# Lanner settings"), "{text}");
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
    }
}
