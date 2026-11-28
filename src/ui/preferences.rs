//! Preferences: online limit checks, and what each agent's plan costs.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use super::{Ctx, widgets};
use crate::analytics;
use crate::format;
use crate::i18n::{fill, tr};
use crate::limits::{self, Outcome};
use crate::model::Agent;
use crate::plans::{self, Billing};
use crate::settings::PlanChoice;

pub struct Preferences {
    dialog: adw::PreferencesDialog,
    language: adw::ComboRow,
    lang_codes: Vec<Option<&'static str>>,
    lang_loading: Cell<bool>,
    online: adw::SwitchRow,
    check: gtk::Button,
    status: Vec<(Agent, adw::ActionRow)>,
    plans: Vec<PlanRow>,
    summary: adw::ActionRow,
}

struct PlanRow {
    agent: Agent,
    combo: adw::ComboRow,
    price: adw::SpinRow,
    /// What each combo entry stands for, in order: "auto", preset ids,
    /// "custom", "api".
    ids: Vec<&'static str>,
    /// Set while the rows are filled in from settings, so the change
    /// handlers do not write them back.
    loading: Cell<bool>,
}

/// The app name to tell people to start, for an expired sign-in.
fn app_name(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "Claude Code",
        Agent::Grok => "Grok Build",
        other => other.label(),
    }
}

pub fn present(ctx: &Rc<Ctx>) {
    let Some(win) = ctx.window() else { return };
    if ctx.prefs.borrow().upgrade().is_some() {
        return;
    }
    let p = Rc::new(build(ctx));
    *ctx.prefs.borrow_mut() = Rc::downgrade(&p);
    p.load(ctx);
    p.refresh(ctx);
    // The dialog holds the only strong reference until it closes.
    let keep = RefCell::new(Some(p.clone()));
    p.dialog.connect_closed(move |_| {
        keep.borrow_mut().take();
    });
    p.dialog.present(Some(&win.win));
}

fn build(ctx: &Rc<Ctx>) -> Preferences {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title(tr("Preferences"));
    dialog.set_search_enabled(false);
    let page = adw::PreferencesPage::new();
    dialog.add(&page);

    let limits = adw::PreferencesGroup::builder().title(tr("Plan Limits")).build();
    let limits_suffix = widgets::hbox(4);
    let check = gtk::Button::with_label(tr("Check Now"));
    check.add_css_class("flat");
    check.set_valign(gtk::Align::Center);
    limits_suffix.append(&check);
    limits_suffix.append(&widgets::info_button(tr(
        "Queries Anthropic and OpenAI directly so limits include other devices. Reads local claude and codex CLI sign-ins only — never stored, renewed, or sent elsewhere. Claude Desktop keeps its sign-in inside the app and cannot be read.",
    )));
    limits.set_header_suffix(Some(&limits_suffix));
    let online = adw::SwitchRow::builder().title(tr("Check limits online")).subtitle(tr("Every 5 minutes using local CLI sign-in")).build();
    limits.add(&online);
    let mut status = Vec::new();
    for agent in [Agent::Claude, Agent::Codex] {
        let row = adw::ActionRow::builder().title(app_name(agent)).build();
        row.add_css_class("property");
        limits.add(&row);
        status.push((agent, row));
    }
    page.add(&limits);

    let group =
        adw::PreferencesGroup::builder().title(tr("Plans")).description(tr("Compare your subscription cost with API value.")).build();
    let ds = ctx.ds();
    let used: Vec<Agent> = Agent::ALL.into_iter().filter(|a| ds.calls.iter().any(|c| c.agent == *a)).collect();
    let shown = if used.is_empty() { Agent::ALL.to_vec() } else { used };
    let mut plans = Vec::new();
    for agent in shown {
        let mut ids = vec!["auto"];
        ids.extend(plans::presets(agent).iter().map(|p| p.id));
        ids.extend(["custom", "api"]);
        let combo = adw::ComboRow::builder().title(agent.label()).use_subtitle(false).build();
        let price = adw::SpinRow::with_range(0.0, 100_000.0, 1.0);
        price.set_digits(2);
        price.set_title(tr("Price per month"));
        price.set_subtitle(tr("US dollars"));
        group.add(&combo);
        group.add(&price);
        plans.push(PlanRow { agent, combo, price, ids, loading: Cell::new(false) });
    }
    let summary = adw::ActionRow::builder().title(tr("Last 30 days")).build();
    summary.add_css_class("property");
    group.add(&summary);
    page.add(&group);

    let general = adw::PreferencesGroup::builder().title(tr("General")).build();
    let mut lang_codes = vec![None];
    let mut lang_labels = vec![tr("System default")];
    for (code, name) in crate::i18n::available() {
        lang_codes.push(Some(code));
        lang_labels.push(name);
    }
    let language = adw::ComboRow::builder().title(tr("Language")).model(&gtk::StringList::new(&lang_labels)).build();
    general.add(&language);
    page.add(&general);

    let p = Preferences { dialog, language, lang_codes, lang_loading: Cell::new(false), online, check, status, plans, summary };
    p.connect(ctx);
    p
}

impl Preferences {
    pub fn close(&self) {
        self.dialog.force_close();
    }

    fn connect(&self, ctx: &Rc<Ctx>) {
        let c = Rc::downgrade(ctx);
        self.language.connect_selected_notify(move |_| {
            if let Some(c) = c.upgrade()
                && let Some(p) = c.prefs.borrow().upgrade()
            {
                p.language_changed(&c);
            }
        });
        let c = Rc::downgrade(ctx);
        self.online.connect_active_notify(move |row| {
            if let Some(c) = c.upgrade() {
                c.set_online_limits(row.is_active());
                c.refresh_views();
            }
        });
        let c = Rc::downgrade(ctx);
        self.check.connect_clicked(move |_| {
            if let Some(c) = c.upgrade() {
                c.check_limits_now();
                c.refresh_views();
            }
        });
        for i in 0..self.plans.len() {
            let c = Rc::downgrade(ctx);
            self.plans[i].combo.connect_selected_notify(move |_| {
                if let Some(c) = c.upgrade()
                    && let Some(p) = c.prefs.borrow().upgrade()
                {
                    p.plan_changed(&c, i, false);
                }
            });
            let c = Rc::downgrade(ctx);
            self.plans[i].price.connect_value_notify(move |_| {
                if let Some(c) = c.upgrade()
                    && let Some(p) = c.prefs.borrow().upgrade()
                {
                    p.plan_changed(&c, i, true);
                }
            });
        }
    }

    /// Fills the rows in from settings and detection.
    fn load(&self, ctx: &Ctx) {
        self.lang_loading.set(true);
        let saved_lang = ctx.settings.borrow().language.clone();
        let lang_idx = self.lang_codes.iter().position(|c| *c == saved_lang.as_deref()).unwrap_or(0);
        self.language.set_selected(lang_idx as u32);
        self.lang_loading.set(false);

        self.online.set_active(ctx.settings.borrow().online_limits);
        let detected = ctx.detected();
        for row in &self.plans {
            row.loading.set(true);
            let found = detected.iter().find(|d| d.agent == row.agent);
            let mut labels: Vec<String> = vec![match found {
                Some(d) => fill(tr("Detected: {plan}"), &[("plan", &d.name)]),
                None => tr("Not set").into(),
            }];
            labels.extend(plans::presets(row.agent).iter().map(|p| p.name.to_string()));
            labels.extend([tr("Other plan").to_string(), tr("Pay per token").to_string()]);
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            row.combo.set_model(Some(&gtk::StringList::new(&refs)));
            let settings = ctx.settings.borrow();
            let (id, usd) = match settings.plan(row.agent) {
                Some(c) => (plans::canonical_id(row.agent, c.plan.as_str()), c.usd_per_month),
                None => ("auto", 0.0),
            };
            let idx = row.ids.iter().position(|x| *x == id).unwrap_or(0);
            row.combo.set_selected(idx as u32);
            row.price.set_value(usd);
            row.loading.set(false);
            self.describe(ctx, row);
        }
    }

    fn language_changed(&self, ctx: &Rc<Ctx>) {
        if self.lang_loading.get() {
            return;
        }
        let code = self.lang_codes.get(self.language.selected() as usize).copied().flatten().map(str::to_string);
        ctx.set_language(code);
    }

    fn plan_changed(&self, ctx: &Ctx, i: usize, price_only: bool) {
        let row = &self.plans[i];
        if row.loading.get() {
            return;
        }
        let id = row.ids.get(row.combo.selected() as usize).copied().unwrap_or("auto");
        {
            let mut settings = ctx.settings.borrow_mut();
            let slug = row.agent.slug().to_string();
            match id {
                "auto" => {
                    settings.plans.remove(&slug);
                }
                "api" => {
                    settings.plans.insert(slug, PlanChoice { plan: id.into(), usd_per_month: 0.0 });
                }
                _ => {
                    // A newly picked preset starts at its list price; "Other
                    // plan" keeps whatever price was there.
                    let usd = match plans::preset(row.agent, id) {
                        Some(p) if !price_only => p.usd,
                        _ => row.price.value(),
                    };
                    settings.plans.insert(slug, PlanChoice { plan: id.into(), usd_per_month: usd });
                    if !price_only {
                        row.loading.set(true);
                        row.price.set_value(usd);
                        row.loading.set(false);
                    }
                }
            }
        }
        ctx.save_settings();
        self.describe(ctx, row);
        self.refresh(ctx);
        ctx.refresh_views();
    }

    /// Updates a plan row's subtitle and whether its price row shows.
    fn describe(&self, ctx: &Ctx, row: &PlanRow) {
        let id = row.ids.get(row.combo.selected() as usize).copied().unwrap_or("auto");
        row.price.set_visible(!matches!(id, "auto" | "api"));
        let detected = ctx.detected();
        let found = detected.iter().find(|d| d.agent == row.agent);
        let text = match (id, found) {
            ("auto", Some(d)) => match d.preset.and_then(|p| plans::preset(row.agent, p)) {
                Some(p) => {
                    fill(tr("From {app}'s settings · {amount} a month at list price"), &[("app", &d.from), ("amount", &format::usd(p.usd))])
                }
                None => fill(tr("From {app}'s settings (no list price — pick Other plan to set one)"), &[("app", &d.from)]),
            },
            ("auto", None) => tr("Excluded from plan comparison").into(),
            ("api", _) => tr("Billed at API prices").into(),
            _ => String::new(),
        };
        row.combo.set_subtitle(&text);
    }

    /// New data, or settings changed.
    pub fn refresh(&self, ctx: &Ctx) {
        let ds = ctx.ds();
        let on = ctx.settings.borrow().online_limits;
        let now = chrono::Utc::now().timestamp_millis();
        let snap = ds.online.as_ref().filter(|_| on);
        let pending = snap.is_none_or(|s| s.at < ctx.limits_asked.get());
        self.check.set_visible(on);
        self.check.set_sensitive(!pending);
        for (agent, row) in &self.status {
            row.set_visible(on);
            let text = match snap.and_then(|s| s.check(*agent)) {
                _ if pending => tr("Checking…").to_string(),
                Some(Outcome::Ok) => {
                    let plan = ds.quotas.iter().find(|q| q.agent == *agent && q.online).and_then(|q| q.plan.as_deref());
                    let at = snap.map_or(now, |s| s.at);
                    match plan {
                        Some(p) => format!(
                            "{} · {}",
                            fill(tr("{name} plan"), &[("name", &plans::display_name(*agent, p))]),
                            fill(tr("checked {time}"), &[("time", &format::ago(at, now))])
                        ),
                        None => fill(tr("Checked {time}"), &[("time", &format::ago(at, now))]),
                    }
                }
                Some(Outcome::NotSignedIn) => match agent {
                    Agent::Codex => tr("Not signed in with a ChatGPT account").into(),
                    _ => tr("Not signed in with a Claude account").into(),
                },
                Some(other) => limits::problem(*agent, other).unwrap_or_default(),
                None => tr("Not checked yet").into(),
            };
            row.set_subtitle(&text);
        }

        let last = analytics::today();
        let first = last - chrono::Duration::days(29);
        let (a, b) = (analytics::local_midnight(first), analytics::day_bounds(last).1);
        let billing = ctx.billings();
        let s = plans::summarize(&ds, ds.between(a, b), first, last, &billing);
        let text = match s.multiple() {
            Some(m) => fill(
                tr("Plans cost {plans}; the work done on them is worth {value} at API prices ({times})"),
                &[("plans", &format::usd(s.plans_usd)), ("value", &format::usd(s.covered_usd)), ("times", &format::multiple(m))],
            ),
            None if billing.values().any(|b| *b == Billing::PerToken) => tr("Only pay-per-token agents: the API value is the bill").into(),
            None => tr("Pick a plan above to compare its price with the API value").into(),
        };
        self.summary.set_subtitle(&text);
    }
}
