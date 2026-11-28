//! GTK4 / libadwaita interface.
//!
//! A worker thread owns the [`Engine`]: it scans once, then follows the log
//! folders with inotify and sends a fresh [`Dataset`] whenever something
//! changes. The UI thread only renders snapshots.

mod charts;
mod history;
mod models;
mod preferences;
mod prices;
mod session;
mod sessions;
mod theme;
mod today;
mod widgets;
mod window;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, glib};
use notify::Watcher;

use crate::Paths;
use crate::i18n::{fill, tr};
use crate::ingest::{Dataset, Engine};
use crate::limits::{self, Snapshot};
use crate::model::Agent;
use crate::plans;
use crate::pricing::Catalog;
use crate::settings::Settings;

pub const APP_ID: &str = "io.github.konakonai.Lanner";

pub enum ToWorker {
    Files(Vec<PathBuf>),
    Rescan,
    RefreshPrices,
    Rebuild,
    /// A new online limit check, or none once checks are turned off.
    Limits(Option<Snapshot>),
}

pub enum ToLimits {
    /// Turns online limit checks on or off.
    Enable(bool),
    /// Checks again right away.
    Now,
}

pub enum ToUi {
    Data(Dataset),
    Busy(Option<String>),
    Toast(String),
}

/// State shared by all pages, owned by the UI thread.
pub struct Ctx {
    pub ds: RefCell<Rc<Dataset>>,
    pub catalog: Catalog,
    pub worker: mpsc::Sender<ToWorker>,
    pub limits: mpsc::Sender<ToLimits>,
    pub nav: RefCell<Option<Rc<window::Window>>>,
    pub settings: RefCell<Settings>,
    config_dir: PathBuf,
    /// Claude's plan, read once: `.claude.json` can be large.
    pub claude_plan: Option<plans::Detected>,
    /// When the user last asked for a limit check, unix ms.
    pub limits_asked: Cell<i64>,
    pub prefs: RefCell<Weak<preferences::Preferences>>,
}

impl Ctx {
    pub fn ds(&self) -> Rc<Dataset> {
        self.ds.borrow().clone()
    }

    pub fn send(&self, m: ToWorker) {
        let _ = self.worker.send(m);
    }

    pub fn check_limits_now(&self) {
        self.limits_asked.set(chrono::Utc::now().timestamp_millis());
        let _ = self.limits.send(ToLimits::Now);
    }

    pub fn set_online_limits(&self, on: bool) {
        if self.settings.borrow().online_limits == on {
            return;
        }
        self.settings.borrow_mut().online_limits = on;
        self.save_settings();
        if on {
            self.limits_asked.set(chrono::Utc::now().timestamp_millis());
        }
        let _ = self.limits.send(ToLimits::Enable(on));
    }

    pub fn set_language(self: &Rc<Self>, lang: Option<String>) {
        if self.settings.borrow().language == lang {
            return;
        }
        crate::i18n::set(lang.as_deref());
        self.settings.borrow_mut().language = lang;
        self.save_settings();
        let c = self.clone();
        glib::idle_add_local_once(move || c.rebuild_window());
    }

    /// Rebuilds the window after an interface language change, keeping the
    /// active page, selected day and Preferences dialog open.
    fn rebuild_window(self: &Rc<Self>) {
        let Some(old) = self.window() else { return };
        let Some(app) = old.win.application().and_then(|a| a.downcast::<adw::Application>().ok()) else { return };
        let page = old.stack.visible_child_name();
        let day = old.today.day();
        let (w, h) = (old.win.width(), old.win.height());
        if let Some(p) = self.prefs.borrow().upgrade() {
            p.close();
        }
        *self.prefs.borrow_mut() = Weak::new();
        let new_win = window::Window::new(&app, self);
        if w > 0 && h > 0 {
            new_win.win.set_default_size(w, h);
        }
        new_win.today.set_day(day);
        if let Some(p) = page {
            new_win.stack.set_visible_child_name(&p);
        }
        *self.nav.borrow_mut() = Some(new_win.clone());
        new_win.refresh(self);
        new_win.win.present();
        old.win.destroy();
        preferences::present(self);
    }

    pub fn save_settings(&self) {
        if let Err(e) = self.settings.borrow().save(&self.config_dir) {
            self.toast(&fill(tr("Could not save settings: {error}"), &[("error", &e)]));
        }
    }

    /// Plans found in the agents' own files.
    pub fn detected(&self) -> Vec<plans::Detected> {
        let codex = plans::codex_plan(&self.ds()).as_deref().and_then(plans::detect_codex);
        self.claude_plan.clone().into_iter().chain(codex).collect()
    }

    pub fn billings(&self) -> HashMap<Agent, plans::Billing> {
        plans::billings(&self.settings.borrow(), &self.detected())
    }

    /// Redraws everything after a settings change.
    pub fn refresh_views(&self) {
        if let Some(w) = self.window() {
            w.refresh(self);
        }
    }

    pub fn window(&self) -> Option<Rc<window::Window>> {
        self.nav.borrow().clone()
    }

    pub fn toast(&self, msg: &str) {
        if let Some(w) = self.window() {
            w.toasts.add_toast(adw::Toast::new(msg));
        }
    }

    pub fn show_day(&self, d: chrono::NaiveDate) {
        if let Some(w) = self.window() {
            w.today.set_day(d);
            w.stack.set_visible_child_name("today");
        }
    }

    pub fn open_session(self: &Rc<Self>, agent: Agent, id: &str) {
        if let Some(w) = self.window() {
            session::present(self, &w.win, agent, id);
        }
    }
}

pub fn run(paths: Paths, catalog: Catalog) -> std::process::ExitCode {
    let settings = Settings::load(&paths.config);
    crate::i18n::init(settings.language.as_deref());
    // Single instance: launching again raises the existing window instead of
    // starting a second log scanner.
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| load_css());
    app.connect_activate(move |app| match app.active_window() {
        Some(w) => w.present(),
        None => activate(app, &paths, catalog.clone()),
    });
    // Arguments were already parsed by clap.
    let code = app.run_with_args::<&str>(&[]);
    code.into()
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}

fn activate(app: &adw::Application, paths: &Paths, catalog: Catalog) {
    let (to_worker, worker_rx) = mpsc::channel::<ToWorker>();
    let (to_limits, limits_rx) = mpsc::channel::<ToLimits>();
    let (to_ui, ui_rx) = async_channel::unbounded::<ToUi>();
    let settings = Settings::load(&paths.config);
    let online = settings.online_limits;

    let ctx = Rc::new(Ctx {
        ds: RefCell::new(Rc::new(Dataset::default())),
        catalog: catalog.clone(),
        worker: to_worker.clone(),
        limits: to_limits,
        nav: RefCell::new(None),
        settings: RefCell::new(settings),
        config_dir: paths.config.clone(),
        claude_plan: plans::detect_claude(&paths.sources),
        limits_asked: Cell::new(0),
        prefs: RefCell::new(Weak::new()),
    });
    let win = window::Window::new(app, &ctx);
    *ctx.nav.borrow_mut() = Some(win.clone());
    win.win.present();

    // Show the last answer at once; a fresh check follows.
    let cached = if online { limits::load(&paths.cache) } else { None };
    spawn_limits(paths, online, cached.clone(), limits_rx, to_worker.clone());
    spawn_worker(paths, catalog, cached, to_worker, worker_rx, to_ui);

    let ctx2 = ctx.clone();
    glib::spawn_future_local(async move {
        let mut first = true;
        while let Ok(msg) = ui_rx.recv().await {
            let Some(w) = ctx2.window() else { break };
            match msg {
                ToUi::Data(ds) => {
                    *ctx2.ds.borrow_mut() = Rc::new(ds);
                    w.refresh(&ctx2);
                    if std::mem::take(&mut first) {
                        open_from_env(&ctx2);
                    }
                }
                ToUi::Busy(label) => w.set_busy(label.as_deref()),
                ToUi::Toast(t) => ctx2.toast(&t),
            }
        }
    });

    // Keep relative times and the "now" marker moving even when logs are quiet.
    let ctx3 = ctx.clone();
    glib::timeout_add_seconds_local(30, move || {
        if let Some(w) = ctx3.window() {
            w.tick(&ctx3);
        }
        glib::ControlFlow::Continue
    });
}

/// `LANNER_OPEN` jumps to a view once data is loaded, for screenshots and
/// testing: a page name, `day:YYYY-MM-DD`, `session:<agent>:<id>` or `prices`.
fn open_from_env(ctx: &Rc<Ctx>) {
    let Ok(target) = std::env::var("LANNER_OPEN") else { return };
    let Some(w) = ctx.window() else { return };
    match target.split_once(':') {
        Some(("day", d)) => {
            if let Ok(d) = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d") {
                ctx.show_day(d);
            }
        }
        Some(("session", rest)) => {
            if let Some((agent, id)) = rest.split_once(':').and_then(|(a, id)| Some((Agent::from_slug(a)?, id))) {
                ctx.open_session(agent, id);
            }
        }
        _ if target == "prices" => prices::present(ctx, &w.win),
        _ if target == "preferences" => preferences::present(ctx),
        _ => w.stack.set_visible_child_name(&target),
    }
}

/// Asks the providers for limits every few minutes while checks are on.
fn spawn_limits(paths: &Paths, enabled: bool, cached: Option<Snapshot>, rx: mpsc::Receiver<ToLimits>, worker: mpsc::Sender<ToWorker>) {
    let loc = paths.sources.clone();
    let cache = paths.cache.clone();
    std::thread::Builder::new()
        .name("lanner-limits".into())
        .spawn(move || {
            let mut enabled = enabled;
            let mut prev = cached.unwrap_or_default();
            // Reopening the app does not ask again if the last answer is recent.
            let age = Duration::from_millis((chrono::Utc::now().timestamp_millis() - prev.at).max(0) as u64);
            let mut due = Instant::now() + limits::INTERVAL.saturating_sub(age);
            loop {
                let wait = if enabled { due.saturating_duration_since(Instant::now()) } else { Duration::from_secs(3600) };
                match rx.recv_timeout(wait) {
                    Ok(ToLimits::Enable(on)) => {
                        enabled = on;
                        due = Instant::now();
                        if !on {
                            limits::clear(&cache);
                            prev = Snapshot::default();
                            if worker.send(ToWorker::Limits(None)).is_err() {
                                break;
                            }
                        }
                    }
                    Ok(ToLimits::Now) => due = Instant::now(),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
                if !enabled || Instant::now() < due {
                    continue;
                }
                let plan = plans::detect_claude(&loc).map(|d| d.name);
                let mut snap = limits::fetch(&loc, plan);
                snap.carry_over(&prev);
                limits::save(&cache, &snap);
                prev = snap.clone();
                if worker.send(ToWorker::Limits(Some(snap))).is_err() {
                    break;
                }
                due = Instant::now() + limits::INTERVAL;
            }
        })
        .expect("spawn limits thread");
}

fn spawn_worker(
    paths: &Paths,
    catalog: Catalog,
    online: Option<Snapshot>,
    to_self: mpsc::Sender<ToWorker>,
    rx: mpsc::Receiver<ToWorker>,
    ui: async_channel::Sender<ToUi>,
) {
    let loc = paths.sources.clone();
    let cache = paths.cache.clone();
    std::thread::Builder::new()
        .name("lanner-ingest".into())
        .spawn(move || {
            let send = |m: ToUi| {
                let _ = ui.send_blocking(m);
            };
            let mut engine = Engine::open(&loc, &cache);
            engine.set_online(online);
            send(ToUi::Busy(Some(tr("Reading agent logs…").into())));
            engine.full_scan();
            send(ToUi::Data(engine.build(&catalog)));
            send(ToUi::Busy(None));

            let stale = |c: &Catalog| c.is_stale(chrono::Utc::now().timestamp());
            if stale(&catalog) {
                send(ToUi::Busy(Some(tr("Updating prices…").into())));
                match catalog.refresh() {
                    Ok(_) => send(ToUi::Data(engine.build(&catalog))),
                    Err(e) => send(ToUi::Toast(fill(tr("Could not update prices: {error}"), &[("error", &e)]))),
                }
                send(ToUi::Busy(None));
            }

            // Follow the log folders. The watcher lives as long as this thread.
            let fs_tx = to_self.clone();
            let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(ev) = res
                    && !ev.paths.is_empty()
                {
                    let _ = fs_tx.send(ToWorker::Files(ev.paths));
                }
            })
            .ok();
            if let Some(w) = watcher.as_mut() {
                for (root, _) in loc.roots() {
                    if root.is_dir() {
                        let _ = w.watch(&root, notify::RecursiveMode::Recursive);
                    }
                }
            }

            loop {
                match rx.recv_timeout(Duration::from_secs(600)) {
                    Ok(ToWorker::Files(mut paths)) => {
                        // Agents write in bursts; settle before re-reading.
                        let until = Instant::now() + Duration::from_millis(600);
                        while let Some(left) = until.checked_duration_since(Instant::now()) {
                            match rx.recv_timeout(left) {
                                Ok(ToWorker::Files(more)) => paths.extend(more),
                                Ok(other) => {
                                    let _ = to_self.send(other);
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                        paths.sort();
                        paths.dedup();
                        if engine.update_paths(&paths) {
                            send(ToUi::Data(engine.build(&catalog)));
                        }
                    }
                    Ok(ToWorker::Rescan) => {
                        send(ToUi::Busy(Some(tr("Rescanning…").into())));
                        engine.full_scan();
                        send(ToUi::Data(engine.build(&catalog)));
                        send(ToUi::Busy(None));
                    }
                    Ok(ToWorker::RefreshPrices) => {
                        send(ToUi::Busy(Some(tr("Updating prices…").into())));
                        match catalog.refresh() {
                            Ok(n) => {
                                send(ToUi::Data(engine.build(&catalog)));
                                send(ToUi::Toast(fill(tr("Prices updated · {n} models"), &[("n", &n)])));
                            }
                            Err(e) => send(ToUi::Toast(fill(tr("Could not update prices: {error}"), &[("error", &e)]))),
                        }
                        send(ToUi::Busy(None));
                    }
                    Ok(ToWorker::Rebuild) => {
                        catalog.reload_overrides();
                        send(ToUi::Data(engine.build(&catalog)));
                    }
                    Ok(ToWorker::Limits(snap)) => {
                        engine.set_online(snap);
                        send(ToUi::Data(engine.build(&catalog)));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if stale(&catalog) && catalog.refresh().is_ok() {
                            send(ToUi::Data(engine.build(&catalog)));
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            drop(watcher);
        })
        .expect("spawn ingest thread");
}
