//! The session dialog: one conversation request by request.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::Ctx;
use super::charts::context::{self, ContextChart};
use super::today::one_line;
use super::widgets;
use crate::analytics;
use crate::format;
use crate::i18n::{fill, tr, trn};
use crate::model::{Agent, Call};

/// The command that reopens a session in its agent, where one exists.
fn resume_command(agent: Agent, id: &str) -> Option<String> {
    match agent {
        Agent::Claude => Some(format!("claude --resume {id}")),
        Agent::Codex => Some(format!("codex resume {id}")),
        _ => None,
    }
}

pub fn present(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, agent: Agent, id: &str) {
    let ds = ctx.ds();
    // A session includes the subagent conversations it spawned.
    let calls: Vec<Call> =
        ds.calls.iter().filter(|c| c.agent == agent && analytics::root_session(&ds, agent, &c.session) == id).cloned().collect();
    if calls.is_empty() {
        ctx.toast(tr("No requests recorded for this session"));
        return;
    }
    let meta = ds.session(agent, id);
    let rows = analytics::sessions(&ds, &calls);
    let Some(row) = rows.first() else { return };
    let title = one_line(&row.title);
    let mut subtitle = vec![agent.label().to_string()];
    if let Some(p) = &row.project {
        subtitle.push(p.clone());
    }
    // TRANSLATORS: a chrono date format, like "Fri, Nov 27 2026".
    subtitle.push(format::date(analytics::date_of(row.start), tr("%a, %b %-d %Y")));

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(&title, &subtitle.join(" · "))));
    let copy_id = gtk::Button::from_icon_name("edit-copy-symbolic");
    copy_id.set_tooltip_text(Some(tr("Copy session ID")));
    header.pack_end(&copy_id);
    let id_owned = id.to_string();
    let c = Rc::downgrade(ctx);
    copy_id.connect_clicked(move |b| {
        b.clipboard().set_text(&id_owned);
        if let Some(c) = c.upgrade() {
            c.toast(tr("Session ID copied"));
        }
    });
    if let Some(cmd) = resume_command(agent, id) {
        let resume = gtk::Button::with_label(tr("Copy Resume Command"));
        resume.set_tooltip_text(Some(&cmd));
        header.pack_end(&resume);
        let c = Rc::downgrade(ctx);
        resume.connect_clicked(move |b| {
            b.clipboard().set_text(&cmd);
            if let Some(c) = c.upgrade() {
                c.toast(tr("Resume command copied"));
            }
        });
    }

    let body = widgets::vbox(16);
    body.add_css_class("dialog-body");

    let t = &row.totals;
    let sp = analytics::speed(&calls);
    let cost = widgets::stat(tr("API value"));
    cost.root.set_tooltip_text(Some(widgets::api_value_tip()));
    let mut cost_detail = Vec::new();
    if t.saved >= 0.01 {
        cost_detail.push(fill(tr("{amount} saved by caching"), &[("amount", &format::usd(t.saved))]));
    }
    if t.unpriced > 0 {
        cost_detail.push(fill(trn("{n} unpriced", "{n} unpriced", t.unpriced), &[("n", &format::count(t.unpriced))]));
    }
    cost.set(&format::usd(t.usd), "", &cost_detail.join(" · "));
    let requests = widgets::stat(tr("Requests"));
    requests.set(&format::count(t.requests), "", &fill(tr("over {time}"), &[("time", &format::span(row.end - row.start))]));
    let tokens = widgets::stat(tr("Tokens"));
    tokens.set(
        &format::tokens(t.tokens.total()),
        "",
        &t.cache_hit().map(|h| fill(tr("{percent} cache hit"), &[("percent", &format::percent(h))])).unwrap_or_default(),
    );
    let context_stat = widgets::stat(tr("Peak context"));
    context_stat.set(
        &format::tokens(row.peak_context),
        "",
        &fill(tr("{tokens} output in total"), &[("tokens", &format::tokens(t.tokens.output))]),
    );
    let speed = widgets::stat(tr("Output speed"));
    let ttft = sp.ttft.map(|q| fill(tr("first token in {time}"), &[("time", &format::ms(q.p50))])).unwrap_or_default();
    match sp.tps {
        Some(q) => speed.set(&format::tps(q.p50), format::tps_unit(), &ttft),
        None => speed.set("—", "", &ttft),
    }
    let stats = widgets::stat_row(&[&cost, &requests, &tokens, &context_stat, &speed]);
    for s in [&cost, &requests, &tokens, &context_stat, &speed] {
        s.value.remove_css_class("stat-value");
        s.value.add_css_class("stat-value-sm");
    }
    body.append(&stats);

    let info = widgets::hbox(8);
    let mut facts = vec![format!("{}–{}", format::clock(row.start), format::clock(row.end))];
    if row.models.len() > 1 {
        facts.push(fill(tr("Models: {list}"), &[("list", &row.models.join(", "))]));
    } else {
        facts.push(row.model.clone());
    }
    if let Some(cwd) = meta.and_then(|m| m.cwd.as_deref()) {
        facts.push(cwd.to_string());
    }
    if row.subagents > 0 {
        let n = row.subagents as u64;
        facts.push(fill(trn("{n} subagent conversation", "{n} subagent conversations", n), &[("n", &n)]));
    }
    let facts_label = widgets::label(&facts.join("  ·  "), &["stat-detail"]);
    facts_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    facts_label.set_selectable(true);
    info.append(&facts_label);
    body.append(&info);

    let chart_card = widgets::card();
    let (h, _) = widgets::panel_header(tr("Context per request"));
    chart_card.append(&h);
    let chart = ContextChart::new(context::Data { calls: calls.clone() });
    chart_card.append(&chart.area);
    body.append(&chart_card);

    // Name subagent conversations in the table so their requests can be told apart.
    let mut names: std::collections::HashMap<String, String> = Default::default();
    if row.subagents > 0 {
        for c in &calls {
            names.entry(c.session.clone()).or_insert_with(|| {
                if c.session == id {
                    // TRANSLATORS: the main conversation of a session, as opposed to its subagents.
                    tr("main").to_string()
                } else {
                    ds.session(agent, &c.session)
                        .and_then(|m| m.title.clone())
                        .filter(|t| !t.is_empty())
                        .map(|t| one_line(&t))
                        .unwrap_or_else(|| fill(tr("subagent {id}"), &[("id", &analytics::short_id(&c.session))]))
                }
            });
        }
    }
    let table = requests_table(&calls, names);
    let frame = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .min_content_height(200)
        .child(&table)
        .build();
    frame.add_css_class("card");
    frame.add_css_class("requests-frame");
    body.append(&frame);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&body));

    let dialog = adw::Dialog::builder().title(&title).content_width(1040).content_height(780).child(&toolbar).build();
    dialog.present(Some(parent));
}

/// Title, x-alignment, whether it takes spare width, and the cell text.
type Column = (&'static str, f32, bool, fn(&Call) -> String);

fn requests_table(calls: &[Call], names: std::collections::HashMap<String, String>) -> gtk::ColumnView {
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let items: Vec<glib::BoxedAnyObject> = calls.iter().cloned().map(glib::BoxedAnyObject::new).collect();
    store.extend_from_slice(&items);
    let view = gtk::ColumnView::new(Some(gtk::NoSelection::new(Some(store))));
    view.add_css_class("data-table");
    view.set_reorderable(false);

    type Cell = Rc<dyn Fn(&Call) -> String>;
    let mut columns: Vec<(&str, f32, bool, Cell)> =
        vec![(tr("Time"), 0.0, false, Rc::new(|c: &Call| analytics::local(c.ts).format("%H:%M:%S").to_string()))];
    if !names.is_empty() {
        columns.push((tr("Conversation"), 0.0, true, Rc::new(move |c: &Call| names.get(&c.session).cloned().unwrap_or_default())));
    }
    let rest: [Column; 9] = [
        (tr("Model"), 0.0, true, |c| match &c.effort {
            Some(e) => format!("{} · {e}", c.model),
            None => c.model.clone(),
        }),
        (tr("Context"), 1.0, false, |c| format::tokens(c.tokens.prompt())),
        (tr("Cached"), 1.0, false, |c| {
            let p = c.tokens.prompt();
            if p == 0 { "—".into() } else { format::percent(c.tokens.cache_read as f64 / p as f64) }
        }),
        // TRANSLATORS: a table column: cache tokens written by a request.
        (tr("Written"), 1.0, false, |c| format::tokens(c.tokens.cache_write + c.tokens.cache_write_1h)),
        // TRANSLATORS: a table column: input tokens that were not cached.
        (tr("New"), 1.0, false, |c| format::tokens(c.tokens.input)),
        (tr("Output"), 1.0, false, |c| format::tokens(c.tokens.output)),
        (tr("First token"), 1.0, false, |c| c.ttft_ms.map(|v| format::ms(v as f64)).unwrap_or_else(|| "—".into())),
        (format::tps_unit(), 1.0, false, |c| c.tps().map(format::tps).unwrap_or_else(|| "—".into())),
        (tr("API value"), 1.0, false, |c| {
            if c.calls > 1 {
                let n = c.calls as u64;
                fill(trn("{amount} · {n} call", "{amount} · {n} calls", n), &[("amount", &format::usd_exact(c.usd)), ("n", &n)])
            } else {
                format::usd_exact(c.usd)
            }
        }),
    ];
    columns.extend(rest.into_iter().map(|(t, x, e, f)| (t, x, e, Rc::new(f) as Cell)));
    for (title, xalign, expand, cell) in columns {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
            let l = gtk::Label::new(None);
            l.set_xalign(xalign);
            l.add_css_class("numeric");
            if expand {
                l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            }
            item.set_child(Some(&l));
        });
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
            let (Some(obj), Some(l)) = (item.item().and_downcast::<glib::BoxedAnyObject>(), item.child().and_downcast::<gtk::Label>())
            else {
                return;
            };
            let c = obj.borrow::<Call>();
            let text = cell(&c);
            if expand {
                l.set_tooltip_text(Some(&text));
            }
            l.set_label(&text);
        });
        let col = gtk::ColumnViewColumn::new(Some(title), Some(factory));
        col.set_expand(expand);
        col.set_resizable(true);
        view.append_column(&col);
    }
    view
}
