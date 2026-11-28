//! The prices dialog: catalog status and fixes for models without a price.

use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gio;

use super::today::now_ms;
use super::{Ctx, ToWorker};
use crate::format;
use crate::i18n::{fill, tr, trn};
use crate::model::Agent;
use crate::pricing::Match;

const TEMPLATE: &str = "# Lanner price overrides.\n\
# [alias] maps a model id to a catalog id; [model.\"id\"] sets USD per million tokens.\n\
#\n\
# [alias]\n\
# \"gemini-pro-default\" = \"gemini-3-pro-preview\"\n\
#\n\
# [model.\"my-local-model\"]\n\
# input = 0.0\n\
# output = 0.0\n";

/// Models that had requests but no price, most used first.
pub fn unpriced(ctx: &Ctx) -> Vec<(String, Agent, u64, u64)> {
    let ds = ctx.ds();
    let mut map: HashMap<&str, (Agent, u64, u64)> = HashMap::new();
    for c in ds.calls.iter().filter(|c| c.priced == Match::None) {
        let e = map.entry(c.model.as_str()).or_insert((c.agent, 0, 0));
        e.1 += c.calls as u64;
        e.2 += c.tokens.total();
    }
    let mut v: Vec<_> = map.into_iter().map(|(m, (a, n, t))| (m.to_string(), a, n, t)).collect();
    v.sort_by_key(|m| std::cmp::Reverse(m.2));
    v
}

pub fn present(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title(tr("Prices"));
    dialog.set_search_enabled(false);
    let page = adw::PreferencesPage::new();
    dialog.add(&page);

    let catalog = adw::PreferencesGroup::builder().title(tr("Price List")).description(tr("From models.dev and OpenRouter.")).build();
    let (count, fetched, error) = ctx.catalog.status();
    let mut sub = if fetched > 0 {
        fill(
            trn("{n} model · updated {time}", "{n} models · updated {time}", count as u64),
            &[("n", &format::count(count as u64)), ("time", &format::ago(fetched * 1000, now_ms()))],
        )
    } else {
        tr("Not downloaded yet").to_string()
    };
    if let Some(e) = error {
        sub.push('\n');
        sub.push_str(&fill(tr("Last update failed: {error}"), &[("error", &e)]));
    }
    let status = adw::ActionRow::builder().title(tr("Catalog")).subtitle(&sub).build();
    let update = gtk::Button::builder().label(tr("Update")).valign(gtk::Align::Center).build();
    let c = Rc::downgrade(ctx);
    update.connect_clicked(move |b| {
        if let Some(c) = c.upgrade() {
            c.send(ToWorker::RefreshPrices);
            b.set_sensitive(false);
            b.set_label(tr("Updating…"));
        }
    });
    status.add_suffix(&update);
    catalog.add(&status);

    let path = ctx.catalog.override_path().to_path_buf();
    let file_row = adw::ActionRow::builder().title(tr("Overrides")).subtitle(path.display().to_string()).subtitle_selectable(true).build();
    let open = gtk::Button::builder().label(tr("Open")).valign(gtk::Align::Center).build();
    let c = Rc::downgrade(ctx);
    open.connect_clicked(move |b| {
        if !path.exists() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(&path, TEMPLATE) {
                if let Some(c) = c.upgrade() {
                    c.toast(&fill(tr("Could not create {path}: {error}"), &[("path", &path.display()), ("error", &e)]));
                }
                return;
            }
        }
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&path)));
        let root = b.root().and_downcast::<gtk::Window>();
        let c = c.clone();
        launcher.launch(root.as_ref(), None::<&gio::Cancellable>, move |res| {
            if let (Err(e), Some(c)) = (res, c.upgrade()) {
                c.toast(&fill(tr("Could not open the file: {error}"), &[("error", &e)]));
            }
        });
    });
    file_row.add_suffix(&open);
    let reload = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text(tr("Reload after editing"))
        .valign(gtk::Align::Center)
        .build();
    reload.add_css_class("flat");
    let c = Rc::downgrade(ctx);
    reload.connect_clicked(move |_| {
        if let Some(c) = c.upgrade() {
            c.send(ToWorker::Rebuild);
            c.toast(tr("Overrides reloaded"));
        }
    });
    file_row.add_suffix(&reload);
    catalog.add(&file_row);
    page.add(&catalog);

    let missing = unpriced(ctx);
    let group = adw::PreferencesGroup::builder().title(tr("Unpriced Models")).build();
    if missing.is_empty() {
        group.set_description(Some(tr("Every model in your logs has a price.")));
    } else {
        group.set_description(Some(tr("Counted as $0 until mapped to a catalog model (e.g. gemini-3-pro-preview).")));
    }
    for (model, agent, requests, tokens) in missing {
        let row = adw::EntryRow::builder()
            .title(format!(
                "{model}  ·  {}  ·  {}",
                agent.label(),
                fill(
                    trn("{n} request, {tokens} tokens", "{n} requests, {tokens} tokens", requests),
                    &[("n", &format::count(requests)), ("tokens", &format::tokens(tokens))]
                )
            ))
            .show_apply_button(true)
            .build();
        let c = Rc::downgrade(ctx);
        row.connect_apply(move |row| {
            let Some(c) = c.upgrade() else { return };
            let target = row.text().trim().to_string();
            if target.is_empty() {
                return;
            }
            if c.catalog.resolve(&target).price.is_none() {
                let hints: Vec<String> = c.catalog.search(&target, 3).into_iter().map(|p| p.id).collect();
                let mut msg = fill(tr("No price found for “{model}”."), &[("model", &target)]);
                if !hints.is_empty() {
                    msg.push(' ');
                    msg.push_str(&fill(tr("Try {list}."), &[("list", &hints.join(", "))]));
                }
                c.toast(&msg);
                row.add_css_class("error");
                return;
            }
            match c.catalog.add_alias(&model, &target) {
                Ok(()) => {
                    row.remove_css_class("error");
                    row.set_editable(false);
                    row.set_show_apply_button(false);
                    row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
                    c.send(ToWorker::Rebuild);
                    c.toast(&fill(tr("{model} is now priced as {target}"), &[("model", &model), ("target", &target)]));
                }
                Err(e) => c.toast(&fill(tr("Could not save: {error}"), &[("error", &e)])),
            }
        });
        group.add(&row);
    }
    page.add(&group);
    dialog.present(Some(parent));
}
