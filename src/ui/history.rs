//! History: trends over days and weeks, a year heatmap, and what stood out.

use std::collections::HashMap;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use chrono::{Datelike, Duration, NaiveDate, Timelike};

use super::Ctx;
use super::charts::bars::{self, Bars};
use super::charts::heatmap::{self, Heatmap};
use super::charts::ranked::{self, Ranked};
use super::today::one_line;
use super::widgets::{self, Stat};
use crate::analytics::{self, DayRow, Metric, Totals};
use crate::format;
use crate::i18n::{fill, tr, trn};
use crate::model::{Agent, project_name};
use crate::plans;

pub struct HistoryPage {
    pub root: gtk::ScrolledWindow,
    ctx: Weak<Ctx>,
    range: adw::ToggleGroup,
    metric: adw::ToggleGroup,
    value: Stat,
    tokens: Stat,
    requests: Stat,
    active: Stat,
    chart_title: gtk::Label,
    legend: gtk::Box,
    bars: Bars,
    heat_note: gtk::Label,
    heatmap: Heatmap,
    insights: gtk::Box,
    projects: Ranked,
    models: Ranked,
}

fn fmt_for(m: Metric) -> fn(f64) -> String {
    match m {
        Metric::Cost => format::usd,
        Metric::Tokens => |v| format::tokens(v as u64),
        Metric::Requests => |v| format::count(v as u64),
    }
}

fn chart_title(m: Metric, weekly: bool) -> &'static str {
    match (m, weekly) {
        (Metric::Cost, false) => tr("Daily API value"),
        (Metric::Cost, true) => tr("Weekly API value"),
        (Metric::Tokens, false) => tr("Daily tokens"),
        (Metric::Tokens, true) => tr("Weekly tokens"),
        (Metric::Requests, false) => tr("Daily requests"),
        (Metric::Requests, true) => tr("Weekly requests"),
    }
}

/// "$3.40 · 1.2M tokens · 12 requests"
fn usage(t: &Totals) -> String {
    fill(
        trn("{amount} · {tokens} tokens · {n} request", "{amount} · {tokens} tokens · {n} requests", t.requests),
        &[("amount", &format::usd(t.usd)), ("tokens", &format::tokens(t.tokens.total())), ("n", &format::count(t.requests))],
    )
}

impl HistoryPage {
    pub fn new(ctx: &Rc<Ctx>) -> Rc<HistoryPage> {
        let content = widgets::vbox(18);

        let header = widgets::hbox(12);
        header.append(&widgets::label(tr("History"), &["day-title"]));
        header.append(&widgets::spacer());
        // The range applies to the whole page; the metric only to the chart,
        // so its switch lives in the chart's own header.
        let range = widgets::toggles(&[("7d", tr("7 days")), ("30d", tr("30 days")), ("90d", tr("90 days")), ("1y", tr("Year"))], "30d");
        header.append(&range);
        content.append(&header);

        let summary = widgets::card();
        summary.add_css_class("hero");
        let value = widgets::stat_with_info(tr("API value"), widgets::api_value_tip());
        let tokens = widgets::stat(tr("Tokens"));
        let requests = widgets::stat(tr("Requests"));
        let active = widgets::stat(tr("Active days"));
        summary.append(&widgets::stat_row(&[&value, &tokens, &requests, &active]));
        content.append(&summary);

        let chart = widgets::card();
        let (h, end) = widgets::panel_header(tr("Daily API value"));
        let chart_title = h.first_child().and_downcast::<gtk::Label>().expect("title label");
        let metric = widgets::toggles(&[("cost", tr("API value")), ("tokens", tr("Tokens")), ("requests", tr("Requests"))], "cost");
        end.append(&metric);
        chart.append(&h);
        let legend = widgets::hbox(14);
        legend.add_css_class("chart-legend");
        chart.append(&legend);
        let bars = Bars::new(250);
        chart.append(&bars.area);
        content.append(&chart);

        let insights = widgets::hbox(12);
        insights.set_homogeneous(true);
        content.append(&insights);

        let heat = widgets::card();
        let (h, end) = widgets::panel_header(tr("Past year"));
        let heat_note = widgets::label("", &["dim", "numeric"]);
        end.append(&heat_note);
        heat.append(&h);
        let heatmap = Heatmap::new();
        heat.append(&heatmap.area);
        content.append(&heat);

        let lists = widgets::hbox(18);
        lists.set_homogeneous(true);
        let pcard = widgets::card();
        let (h, _) = widgets::panel_header(tr("Projects by API value"));
        pcard.append(&h);
        let projects = Ranked::new();
        pcard.append(&projects.area);
        let mcard = widgets::card();
        let (h, _) = widgets::panel_header(tr("Models by API value"));
        mcard.append(&h);
        let models = Ranked::new();
        mcard.append(&models.area);
        lists.append(&pcard);
        lists.append(&mcard);
        content.append(&lists);

        let page = Rc::new(HistoryPage {
            root: widgets::page(&content),
            ctx: Rc::downgrade(ctx),
            range: range.clone(),
            metric: metric.clone(),
            value,
            tokens,
            requests,
            active,
            chart_title,
            legend,
            bars,
            heat_note,
            heatmap,
            insights,
            projects,
            models,
        });
        for g in [&range, &metric] {
            let w = Rc::downgrade(&page);
            g.connect_active_name_notify(move |_| {
                if let Some(p) = w.upgrade() {
                    p.refresh();
                }
            });
        }
        let c = Rc::downgrade(ctx);
        *page.bars.pick.borrow_mut() = Some(Box::new(move |d| {
            if let Some(c) = c.upgrade() {
                c.show_day(d);
            }
        }));
        let c = Rc::downgrade(ctx);
        *page.heatmap.pick.borrow_mut() = Some(Box::new(move |d| {
            if let Some(c) = c.upgrade() {
                c.show_day(d);
            }
        }));
        page
    }

    fn metric(&self) -> Metric {
        match widgets::active(&self.metric).as_str() {
            "tokens" => Metric::Tokens,
            "requests" => Metric::Requests,
            _ => Metric::Cost,
        }
    }

    pub fn refresh(&self) {
        let Some(ctx) = self.ctx.upgrade() else { return };
        let ds = ctx.ds();
        let metric = self.metric();
        let fmt = fmt_for(metric);
        let today = analytics::today();
        let range = widgets::active(&self.range);
        let weekly = range == "1y";
        let first = match range.as_str() {
            "7d" => today - Duration::days(6),
            "90d" => today - Duration::days(89),
            "1y" => analytics::week_start(today) - Duration::weeks(51),
            _ => today - Duration::days(29),
        };
        let days = analytics::daily(&ds, first, today);
        let (a, _) = analytics::day_bounds(first);
        let (_, b) = analytics::day_bounds(today);
        let calls = ds.between(a, b);
        let t = analytics::totals(calls);
        let n_days = days.len().max(1) as f64;
        let active_days: Vec<&DayRow> = days.iter().filter(|d| d.totals.requests > 0).collect();

        // Summary: every headline at once, whatever the chart shows.
        let mut value = vec![fill(tr("{amount} per day"), &[("amount", &format::usd(t.usd / n_days))])];
        let billing = ctx.billings();
        let plan = plans::summarize(&ds, calls, first, today, &billing);
        let tip = plan.multiple().map(|m| {
            value.push(fill(tr("{times} plan cost"), &[("times", &format::multiple(m))]));
            fill(
                tr("Plans: {list} ({amount}). Each counts from the day its agent first shows up in the logs. Change them in Preferences."),
                &[("list", &plans::describe(&billing)), ("amount", &format::usd(plan.plans_usd))],
            )
        });
        self.value.root.set_tooltip_text(tip.as_deref());
        self.value.set(&format::usd(t.usd), "", &value.join(" · "));
        let mut tokens = Vec::new();
        if let Some(h) = t.cache_hit() {
            tokens.push(fill(tr("{percent} cache hit"), &[("percent", &format::percent(h))]));
        }
        if t.tokens.output > 0 {
            tokens.push(fill(tr("{tokens} output"), &[("tokens", &format::tokens(t.tokens.output))]));
        }
        self.tokens.set(&format::tokens(t.tokens.total()), "", &tokens.join(" · "));
        let sessions = analytics::sessions(&ds, calls).len();
        let n = sessions as u64;
        let mut requests = vec![fill(trn("{n} session", "{n} sessions", n), &[("n", &n)])];
        if !active_days.is_empty() {
            requests.push(fill(tr("{n} per active day"), &[("n", &format::count(t.requests / active_days.len() as u64))]));
        }
        self.requests.set(&format::count(t.requests), "", &requests.join(" · "));
        let streak = analytics::streak(&ds, today);
        let best = best_streak(&ds).max(streak);
        let runs = if streak > 1 && streak == best {
            fill(tr("On a {n}-day streak, your longest"), &[("n", &streak)])
        } else if streak > 1 {
            fill(tr("On a {n}-day streak · best {best}"), &[("n", &streak), ("best", &best)])
        } else {
            fill(trn("Longest streak {n} day", "Longest streak {n} days", best as u64), &[("n", &best)])
        };
        // TRANSLATORS: after the number of active days, like "23 of 30".
        self.active.set(&format!("{}", active_days.len()), &fill(tr("of {n}"), &[("n", &days.len())]), &runs);

        // Bars.
        self.chart_title.set_label(chart_title(metric, weekly));
        let (bars, labels) = if weekly { weekly_bars(&days, metric) } else { daily_bars(&days, metric) };
        let shown = ctx.window().map(|w| w.today.day());
        let mark = if weekly { None } else { shown.and_then(|d| days.iter().position(|r| r.date == d)) };
        self.bars.set(bars::Data { bars, labels, fmt, mark });
        widgets::clear(&self.legend);
        let mut per_agent: HashMap<Agent, f64> = HashMap::new();
        for c in calls {
            *per_agent.entry(c.agent).or_default() += metric.of(c);
        }
        for agent in Agent::ALL {
            if let Some(v) = per_agent.get(&agent).filter(|v| **v > 0.0) {
                self.legend.append(&widgets::legend_chip(agent, &format!("{} {}", agent.label(), fmt(*v))));
            }
        }

        // Insights.
        widgets::clear(&self.insights);
        for w in insights(&ctx, calls, &days) {
            self.insights.append(&w);
        }

        // Heatmap: always the past year, by API value.
        let (metric, fmt) = (Metric::Cost, fmt_for(Metric::Cost));
        let hfirst = analytics::week_start(today) - Duration::weeks(52);
        let year = analytics::daily(&ds, hfirst, today);
        let mut vals: Vec<f64> = year.iter().map(|d| metric.of_totals(&d.totals)).filter(|v| *v > 0.0).collect();
        vals.sort_by(|a, b| a.total_cmp(b));
        let q = |p: f64| vals.get(((vals.len() as f64 - 1.0) * p).round().max(0.0) as usize).copied().unwrap_or(0.0);
        let levels = [q(0.25), q(0.5), q(0.75)];
        let year_total: f64 = year.iter().map(|d| metric.of_totals(&d.totals)).sum();
        let year_active = year.iter().filter(|d| d.totals.requests > 0).count();
        let n = year_active as u64;
        self.heat_note.set_label(&format!("{} · {}", fmt(year_total), fill(trn("{n} active day", "{n} active days", n), &[("n", &n)])));
        let days_out = year
            .iter()
            .map(|d| heatmap::Day { date: d.date, value: metric.of_totals(&d.totals), tip: day_tip(d.date, &d.totals) })
            .collect();
        self.heatmap.set(heatmap::Data { days: days_out, levels, today: Some(today), mark: shown });

        // Projects and models.
        let groups = analytics::group_by(calls, |c| {
            ds.session(c.agent, &c.session).and_then(|m| m.cwd.as_deref()).map(project_name).unwrap_or_else(|| tr("No project").into())
        });
        self.projects.set(ranked_items(groups, metric, fmt, 8));
        let groups = analytics::group_by(calls, |c| c.model.clone());
        self.models.set(ranked_items(groups, metric, fmt, 8));
    }
}

/// Longest run of consecutive active days in the whole history.
fn best_streak(ds: &crate::ingest::Dataset) -> u32 {
    let days: std::collections::BTreeSet<NaiveDate> = ds.calls.iter().map(|c| analytics::date_of(c.ts)).collect();
    let (mut best, mut cur, mut prev) = (0, 0, None::<NaiveDate>);
    for d in days {
        cur = if prev.is_some_and(|p| d - p == Duration::days(1)) { cur + 1 } else { 1 };
        best = best.max(cur);
        prev = Some(d);
    }
    best
}

fn day_tip(d: NaiveDate, t: &Totals) -> String {
    let head = format!("<b>{}</b>", format::date(d, tr("%a, %b %-d %Y")));
    if t.requests == 0 {
        return format!("{head}\n{}", tr("No activity"));
    }
    format!("{head}\n{}", usage(t))
}

fn segments(t: &[(Agent, Totals)], metric: Metric) -> Vec<(Agent, f64)> {
    t.iter().map(|(a, t)| (*a, metric.of_totals(t))).filter(|(_, v)| *v > 0.0).collect()
}

fn daily_bars(days: &[DayRow], metric: Metric) -> (Vec<bars::Bar>, Vec<(usize, String)>) {
    let n = days.len();
    let bars = days
        .iter()
        .map(|d| bars::Bar {
            // TRANSLATORS: a chrono date format, like "Fri, Nov 27".
            title: format::date(d.date, tr("%a, %b %-d")),
            day: Some(d.date),
            segments: segments(&d.by_agent, metric),
            total: metric.of_totals(&d.totals),
            note: if d.totals.requests > 0 { format!("<small>{}</small>", tr("Click to open the day")) } else { String::new() },
        })
        .collect();
    let labels = days
        .iter()
        .enumerate()
        .filter(|(i, d)| match n {
            0..=10 => true,
            11..=40 => d.date.weekday() == chrono::Weekday::Mon || *i == 0,
            _ => d.date.day() == 1 || (d.date.weekday() == chrono::Weekday::Mon && d.date.iso_week().week() % 2 == 0),
        })
        // TRANSLATORS: a chrono date format for short chart labels, like "Fri 27".
        .map(|(i, d)| (i, if n <= 10 { format::date(d.date, tr("%a %-d")) } else { format::date_short(d.date) }))
        .collect();
    (bars, labels)
}

fn weekly_bars(days: &[DayRow], metric: Metric) -> (Vec<bars::Bar>, Vec<(usize, String)>) {
    let mut bars = Vec::new();
    let mut labels = Vec::new();
    let mut prev_month = None;
    for (i, week) in days.chunks(7).enumerate() {
        let mut per: HashMap<Agent, Totals> = HashMap::new();
        let mut total = Totals::default();
        for d in week {
            for (a, t) in &d.by_agent {
                per.entry(*a).or_default().merge(t);
            }
            total.merge(&d.totals);
        }
        let mut by_agent: Vec<(Agent, Totals)> = per.into_iter().collect();
        by_agent.sort_by_key(|(a, _)| Agent::ALL.iter().position(|x| x == a));
        let start = week[0].date;
        let end = week[week.len() - 1].date;
        bars.push(bars::Bar {
            title: format!("{} – {}", format::date_short(start), format::date_short(end)),
            day: None,
            segments: segments(&by_agent, metric),
            total: metric.of_totals(&total),
            note: {
                let n = week.iter().filter(|d| d.totals.requests > 0).count() as u64;
                format!("<small>{}</small>", fill(trn("{n} active day", "{n} active days", n), &[("n", &n)]))
            },
        });
        if prev_month != Some(start.month()) {
            if prev_month.is_some() {
                labels.push((i, format::date(start, "%b")));
            }
            prev_month = Some(start.month());
        }
    }
    (bars, labels)
}

fn ranked_items(groups: Vec<analytics::Group>, metric: Metric, fmt: fn(f64) -> String, n: usize) -> Vec<ranked::Item> {
    let mut groups: Vec<_> = groups.into_iter().filter(|g| metric.of_totals(&g.totals) > 0.0).collect();
    groups.sort_by(|a, b| metric.of_totals(&b.totals).total_cmp(&metric.of_totals(&a.totals)));
    groups
        .into_iter()
        .take(n)
        .map(|g| {
            let v = metric.of_totals(&g.totals);
            ranked::Item {
                detail: format!(
                    "{}\n{}",
                    usage(&g.totals),
                    fill(
                        trn("{n} session · mostly {agent}", "{n} sessions · mostly {agent}", g.sessions as u64),
                        &[("n", &g.sessions), ("agent", &g.agent.label())]
                    )
                ),
                label: g.key,
                value: v,
                text: fmt(v),
                agent: g.agent,
            }
        })
        .collect()
}

fn insights(ctx: &Rc<Ctx>, calls: &[crate::model::Call], days: &[DayRow]) -> Vec<gtk::Widget> {
    let mut out = Vec::new();

    let busiest = days.iter().max_by_key(|d| d.totals.requests);
    match busiest.filter(|d| d.totals.requests > 0) {
        Some(d) => {
            let (c, date) = (Rc::downgrade(ctx), d.date);
            out.push(widgets::insight(
                tr("Busiest day"),
                &format::date(d.date, tr("%a, %b %-d")),
                &fill(
                    trn("{n} request · {amount}", "{n} requests · {amount}", d.totals.requests),
                    &[("n", &format::count(d.totals.requests)), ("amount", &format::usd(d.totals.usd))],
                ),
                Some(Box::new(move || {
                    if let Some(c) = c.upgrade() {
                        c.show_day(date);
                    }
                })),
            ));
        }
        None => out.push(widgets::insight(tr("Busiest day"), "—", tr("No activity yet"), None)),
    }

    let mut hours = [0u64; 24];
    for c in calls {
        hours[analytics::local(c.ts).hour() as usize] += c.calls as u64;
    }
    let total: u64 = hours.iter().sum();
    if let Some((h, n)) = hours.iter().enumerate().max_by_key(|(_, n)| **n).filter(|(_, n)| **n > 0) {
        out.push(widgets::insight(
            tr("Peak hour"),
            &format!("{h:02}:00 – {:02}:00", (h + 1) % 24),
            &fill(tr("{percent} of requests start in this hour"), &[("percent", &format::percent(*n as f64 / total as f64))]),
            None,
        ));
    }

    let ds = ctx.ds();
    let sessions = analytics::sessions(&ds, calls);
    if let Some(s) = sessions
        .iter()
        .max_by(|a, b| a.totals.requests.cmp(&b.totals.requests).then_with(|| a.totals.tokens.total().cmp(&b.totals.tokens.total())))
        .filter(|s| s.totals.requests > 0)
    {
        let (c, agent, id) = (Rc::downgrade(ctx), s.agent, s.id.clone());
        out.push(widgets::insight(
            tr("Busiest session"),
            &one_line(&s.title),
            &format!(
                "{} · {}",
                fill(
                    trn("{n} request · {amount}", "{n} requests · {amount}", s.totals.requests),
                    &[("n", &format::count(s.totals.requests)), ("amount", &format::usd(s.totals.usd))],
                ),
                s.agent.label(),
            ),
            Some(Box::new(move || {
                if let Some(c) = c.upgrade() {
                    c.open_session(agent, &id);
                }
            })),
        ));
    }

    let groups = analytics::group_by(calls, |c| c.model.clone());
    if let Some((g, q)) =
        groups.iter().filter_map(|g| g.speed.tps.filter(|q| q.n >= 20).map(|q| (g, q))).max_by(|a, b| a.1.p50.total_cmp(&b.1.p50))
    {
        out.push(widgets::insight(
            tr("Fastest model"),
            &g.key,
            &fill(
                trn("{speed} tok/s median over {n} request", "{speed} tok/s median over {n} requests", q.n as u64),
                &[("speed", &format::tps(q.p50)), ("n", &format::count(q.n as u64))],
            ),
            None,
        ));
    }
    out
}
