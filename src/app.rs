use crate::api::{AuditEvent, Client, Credentials, KeyKind, OpenError, Opened, ShareItem, Vault, open_share};
use crate::config::{self, Settings};
use crate::share::{self, Expiry, Outgoing, Record, Status};
use crate::theme::{self, Role, chip, dialog, field_label};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq)]
pub enum View {
    New,
    Sent(String),
    Open,
}

pub enum Msg {
    Connected(Result<(Client, Vec<Vault>), String>),
    Created(Record),
    Outbound(Vec<ShareItem>),
    Events { share: String, events: Vec<AuditEvent> },
    Opened(Result<Opened, OpenError>),
    Cleaned(String),
    Revoked(String),
    Info(String),
    Error(String),
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

pub struct Account {
    pub open: bool,
    pub key: String,
    pub error: Option<String>,
    pub busy: bool,
}

#[derive(Default)]
pub struct Receive {
    pub input: String,
    pub passphrase: String,
    pub need_pass: bool,
    pub busy: bool,
    pub result: Option<Result<Opened, OpenError>>,
    pub copied_at: Option<Instant>,
}

pub struct App {
    pub settings: Settings,
    pub client: Option<Arc<Mutex<Client>>>,
    pub account: Account,
    pub tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub ctx: egui::Context,
    pub busy: usize,

    pub vaults: Vec<Vault>,
    pub records: Vec<Record>,
    pub events: HashMap<String, Vec<AuditEvent>>,
    pub flash: HashMap<String, Instant>,
    last_poll: Option<Instant>,

    pub view: View,
    pub form: Outgoing,
    pub show_value: bool,
    pub just_made: Option<String>,
    pub receive: Receive,
    pub confirm_revoke: Option<String>,
    pub toast: Option<Toast>,
    sized: bool,
}

pub fn blank_form(cleanup: bool) -> Outgoing {
    Outgoing {
        label: String::new(),
        value: String::new(),
        email: String::new(),
        reads: 1,
        expiry: Expiry::Hour,
        passphrase: String::new(),
        ips: String::new(),
        cleanup,
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let settings = Settings::load();
        theme::apply(&cc.egui_ctx, settings.seed, settings.dark);
        let (tx, rx) = channel();
        let cleanup = settings.cleanup;
        let mut app = Self {
            settings,
            client: None,
            account: Account { open: false, key: String::new(), error: None, busy: false },
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            busy: 0,
            vaults: vec![],
            records: config::load_records(),
            events: HashMap::new(),
            flash: HashMap::new(),
            last_poll: None,
            view: View::New,
            form: blank_form(cleanup),
            show_value: false,
            just_made: None,
            receive: Receive::default(),
            confirm_revoke: None,
            toast: None,
            sized: false,
        };
        // a link on the command line (or from a .desktop handler) opens the receive page
        if let Some(arg) = std::env::args().nth(1).filter(|a| share::share_id(a).is_some()) {
            app.receive.input = arg;
            app.view = View::Open;
        }
        let env_key = std::env::var("ONECLAW_API_KEY").ok().filter(|k| !k.trim().is_empty());
        // no forced login: opening a link works without an account
        if let Some(k) = env_key.or_else(|| (app.settings.remember && !app.settings.api_key.is_empty()).then(|| app.settings.api_key.clone())) {
            app.connect(k, false);
        }
        app
    }

    pub fn info(&mut self, t: impl Into<String>) {
        self.toast = Some(Toast { text: t.into(), error: false, at: Instant::now() });
    }

    pub fn error(&mut self, t: impl Into<String>) {
        self.toast = Some(Toast { text: t.into(), error: true, at: Instant::now() });
    }

    pub fn base_url(&self) -> String {
        std::env::var("ONECLAW_BASE_URL").unwrap_or_else(|_| self.settings.base_url.trim().to_string())
    }

    pub fn record(&self, id: &str) -> Option<&Record> {
        self.records.iter().find(|r| r.share_id == id)
    }

    pub fn vault_name(&self, id: &str) -> String {
        self.vaults.iter().find(|v| v.id == id).map(|v| v.name.clone()).unwrap_or_else(|| id.chars().take(8).collect())
    }

    fn save(&self) {
        config::save_records(&self.records);
    }

    pub fn connect(&mut self, key: String, from_form: bool) {
        if from_form {
            self.settings.api_key = if self.settings.remember { key.trim().to_string() } else { String::new() };
            self.settings.save();
        }
        self.account.busy = true;
        self.account.error = None;
        let creds = Credentials {
            base_url: self.base_url(),
            kind: if key.trim().starts_with("ocv_") { KeyKind::Agent } else { self.settings.kind },
            api_key: key.trim().to_string(),
        };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let mut c = Client::new(creds);
            let r = c.login().and_then(|_| c.vaults());
            let _ = tx.send(Msg::Connected(r.map(|v| (c, v))));
            ctx.request_repaint();
        });
    }

    pub fn bg(&mut self, f: impl FnOnce(&mut Client) -> Vec<Msg> + Send + 'static) {
        let Some(c) = self.client.clone() else { return };
        self.busy += 1;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let msgs = f(&mut c.lock().unwrap());
            for m in msgs {
                let _ = tx.send(m);
            }
            let _ = tx.send(Msg::Info(String::new()));
            ctx.request_repaint();
        });
    }

    pub fn create(&mut self) {
        let vault = self.settings.vault.clone();
        let o = Outgoing {
            label: self.form.label.clone(),
            value: self.form.value.clone(),
            email: self.form.email.clone(),
            reads: self.form.reads,
            expiry: self.form.expiry,
            passphrase: self.form.passphrase.clone(),
            ips: self.form.ips.clone(),
            cleanup: self.form.cleanup,
        };
        self.bg(move |c| match share::create(c, &vault, &o) {
            Ok(r) => vec![Msg::Created(r)],
            Err(e) => vec![Msg::Error(e)],
        });
    }

    pub fn poll(&mut self) {
        self.last_poll = Some(Instant::now());
        self.bg(|c| match c.outbound() {
            Ok(s) => vec![Msg::Outbound(s)],
            Err(e) => vec![Msg::Error(format!("couldn't check your links: {e}"))],
        });
    }

    pub fn load_events(&mut self, r: &Record) {
        let (share, secret) = (r.share_id.clone(), r.secret_id.clone());
        self.bg(move |c| {
            // depending on the action the event points at the share or the secret
            let mut ev = c.audit(&share).unwrap_or_default();
            if let Ok(more) = c.audit(&secret) {
                ev.extend(more.into_iter().filter(|e| !e.action.starts_with("secret.write") && !e.action.starts_with("secret.create")));
            }
            ev.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            ev.dedup_by(|a, b| a.id == b.id);
            vec![Msg::Events { share, events: ev }]
        });
    }

    pub fn revoke(&mut self, id: String) {
        let Some(r) = self.record(&id).cloned() else { return };
        self.bg(move |c| {
            if let Err(e) = c.revoke(&r.share_id) {
                return vec![Msg::Error(e)];
            }
            let _ = c.delete_secret(&r.vault_id, &r.path);
            vec![Msg::Revoked(r.share_id.clone()), Msg::Cleaned(r.share_id)]
        });
    }

    pub fn forget(&mut self, id: &str) {
        self.records.retain(|r| r.share_id != id);
        self.events.remove(id);
        self.save();
        self.view = View::New;
    }

    pub fn open_link(&mut self) {
        let Some(id) = share::share_id(&self.receive.input) else {
            self.error("That doesn't look like a share link");
            return;
        };
        self.receive.busy = true;
        self.receive.result = None;
        let pass = self.receive.passphrase.clone();
        let base = self.base_url();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = open_share(&base, &id, Some(pass.as_str()).filter(|p| !p.is_empty()));
            let _ = tx.send(Msg::Opened(r));
            ctx.request_repaint();
        });
    }

    fn after_merge(&mut self, changed: Vec<String>) {
        let now = chrono::Utc::now();
        for id in changed {
            self.flash.insert(id.clone(), Instant::now());
            if let Some(r) = self.record(&id).cloned() {
                let msg = if r.status(now) == Status::UsedUp {
                    format!("🔥 \"{}\" was opened and is now burned", r.label)
                } else {
                    format!("👁 \"{}\" was opened ({}/{})", r.label, r.opened, r.reads)
                };
                self.info(msg);
                self.load_events(&r);
            }
        }
        // done links: take the value out of the vault too
        let todo: Vec<Record> = self.records.iter().filter(|r| r.cleanup && !r.cleaned && r.status(now).done()).cloned().collect();
        for r in todo {
            if let Some(x) = self.records.iter_mut().find(|x| x.share_id == r.share_id) {
                x.cleaned = true; // optimistic, stops a second delete next poll
            }
            self.bg(move |c| match c.delete_secret(&r.vault_id, &r.path) {
                Ok(_) => vec![Msg::Cleaned(r.share_id)],
                Err(e) => vec![Msg::Error(format!("couldn't delete {} from the vault: {e}", r.path))],
            });
        }
        self.save();
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Connected(Ok((client, vaults))) => {
                self.client = Some(Arc::new(Mutex::new(client)));
                self.vaults = vaults;
                if !self.vaults.iter().any(|v| v.id == self.settings.vault) {
                    self.settings.vault = self.vaults.first().map(|v| v.id.clone()).unwrap_or_default();
                }
                self.account = Account { open: false, key: String::new(), error: None, busy: false };
                self.info(format!("Connected · {} vaults", self.vaults.len()));
                self.poll();
            }
            Msg::Connected(Err(e)) => {
                self.account.busy = false;
                self.account.error = Some(e);
                self.account.open = true;
            }
            Msg::Created(r) => {
                self.just_made = Some(r.share_id.clone());
                self.view = View::Sent(r.share_id.clone());
                self.records.insert(0, r);
                self.form = blank_form(self.settings.cleanup);
                self.show_value = false;
                self.save();
            }
            Msg::Outbound(items) => {
                let now = chrono::Utc::now();
                let mut changed = vec![];
                for r in self.records.iter_mut().filter(|r| !r.status(now).done()) {
                    if r.merge(items.iter().find(|i| i.id == r.share_id)) {
                        changed.push(r.share_id.clone());
                    }
                }
                self.after_merge(changed);
            }
            Msg::Events { share, events } => {
                if let Some(r) = self.records.iter_mut().find(|r| r.share_id == share) {
                    let reads: Vec<&AuditEvent> = events.iter().filter(|e| e.action.contains("read") || e.action.contains("access")).collect();
                    if let Some(first) = reads.last() {
                        r.first_read = Some(first.created_at.clone());
                    }
                    if let Some(ip) = reads.first().and_then(|e| e.ip_address.clone()) {
                        r.last_ip = Some(ip);
                    }
                }
                self.events.insert(share, events);
                self.save();
            }
            Msg::Opened(r) => {
                self.receive.busy = false;
                self.receive.need_pass = matches!(r, Err(OpenError::NeedsPassphrase));
                self.receive.result = Some(r);
            }
            Msg::Cleaned(id) => {
                if let Some(r) = self.records.iter_mut().find(|r| r.share_id == id) {
                    r.cleaned = true;
                }
                self.save();
            }
            Msg::Revoked(id) => {
                if let Some(r) = self.records.iter_mut().find(|r| r.share_id == id) {
                    r.revoked = true;
                }
                self.info("Link revoked and the value deleted");
                self.save();
            }
            Msg::Info(s) if s.is_empty() => self.busy = self.busy.saturating_sub(1),
            Msg::Info(s) => self.info(s),
            Msg::Error(e) => self.error(e),
        }
    }

    // --- chrome ---

    fn top_bar(&mut self, ctx: &egui::Context) {
        let sc = theme::scheme(ctx);
        egui::TopBottomPanel::top("top")
            .show_separator_line(false)
            .exact_height(60.0)
            .frame(sc.panel(sc.surface_container_low).inner_margin(Margin::symmetric(16, 0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    theme::icon_tile(ui, &sc, "🔥", 36.0);
                    ui.label(RichText::new("Share Once").size(19.0).color(sc.on_surface));
                    ui.label(RichText::new("for 1Claw").color(sc.on_surface_variant));
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button(RichText::new("🎨").size(16.0).color(sc.on_surface_variant), |ui| self.palette_menu(ui, ctx));
                        if self.client.is_some() {
                            let b = egui::Button::new(RichText::new("✔  1Claw connected").color(sc.on_success_container))
                                .fill(sc.success_container)
                                .corner_radius(CornerRadius::same(18))
                                .min_size(egui::vec2(0.0, 34.0));
                            if ui.add(b).clicked() {
                                self.account.open = true;
                            }
                        } else if ui.add(sc.filled("🔑  Connect 1Claw").min_size(egui::vec2(0.0, 36.0))).clicked() {
                            self.account.open = true;
                        }
                        if self.busy > 0 || self.account.busy {
                            ui.add(egui::Spinner::new().color(sc.primary));
                        }
                    });
                });
            });
    }

    fn palette_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let sc = theme::scheme(ctx);
        ui.label(RichText::new("Color").small().color(sc.on_surface_variant));
        ui.horizontal(|ui| {
            for (seed, name) in theme::SEEDS {
                let c = Color32::from_rgb(seed[0], seed[1], seed[2]);
                if theme::swatch(ui, c, *seed == self.settings.seed, sc.on_surface).on_hover_text(*name).clicked() {
                    self.settings.seed = *seed;
                    theme::apply(ctx, self.settings.seed, self.settings.dark);
                    self.settings.save();
                }
            }
        });
        ui.horizontal(|ui| {
            for (dark, lab) in [(false, "☀ Light"), (true, "🌙 Dark")] {
                if ui.selectable_label(self.settings.dark == dark, lab).clicked() {
                    self.settings.dark = dark;
                    theme::apply(ctx, self.settings.seed, dark);
                    self.settings.save();
                }
            }
        });
    }

    fn account_dialog(&mut self, ctx: &egui::Context) {
        if !self.account.open {
            return;
        }
        let sc = theme::scheme(ctx);
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut go = None;
        let mut disconnect = false;
        dialog(ctx, "1Claw account", |ui| {
            ui.set_width(430.0);
            if self.client.is_some() {
                ui.horizontal(|ui| {
                    chip(ui, &sc, "connected", Role::Success);
                    ui.label(RichText::new(format!("{} vaults", self.vaults.len())).color(sc.on_surface_variant));
                });
                ui.add_space(14.0);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(sc.filled("Done")).clicked() {
                        close = true;
                    }
                    if ui.add(sc.text_button("Disconnect", sc.error)).clicked() {
                        disconnect = true;
                    }
                });
                return;
            }
            ui.label(RichText::new("Sending links needs a 1Claw key. Opening a link someone sent you doesn't.").color(sc.on_surface_variant));
            ui.add_space(10.0);
            field_label(ui, &sc, "API key");
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.account.key)
                    .password(true)
                    .hint_text("1ck_... or ocv_...")
                    .margin(Margin::symmetric(14, 10))
                    .desired_width(f32::INFINITY),
            );
            ui.checkbox(&mut self.settings.remember, "Remember me")
                .on_hover_text("Keeps the key in the settings file (plain text, readable only by you).");
            egui::CollapsingHeader::new(RichText::new("Advanced").color(sc.on_surface_variant)).show(ui, |ui| {
                field_label(ui, &sc, "API base URL");
                ui.add(egui::TextEdit::singleline(&mut self.settings.base_url).margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
            });
            if let Some(e) = &self.account.error {
                ui.add_space(6.0);
                egui::Frame::new().fill(sc.error_container).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("⚠ {e}")).color(sc.on_error_container));
                });
            }
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = !self.account.key.trim().is_empty() && !self.account.busy;
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.add_enabled(ok, sc.filled(if self.account.busy { "Connecting..." } else { "Connect" })).clicked() || enter) && ok {
                    go = Some(self.account.key.clone());
                }
                if ui.add(sc.text_button("Not now", sc.primary)).clicked() {
                    close = true;
                }
            });
        });
        if let Some(k) = go {
            self.connect(k, true);
        }
        if disconnect {
            self.client = None;
            self.vaults.clear();
            self.settings.api_key.clear();
            self.settings.save();
        }
        if close {
            self.account.open = false;
            self.settings.save();
        }
    }

    fn snackbar(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.toast else { return };
        if t.at.elapsed() >= Duration::from_secs(if t.error { 8 } else { 5 }) {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let sc = theme::scheme(ctx);
        let (bg, fg) = if t.error { (sc.error_container, sc.on_error_container) } else { (sc.on_surface, sc.surface) };
        let mut dismiss = false;
        egui::Area::new(egui::Id::new("snackbar"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -20.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(16, 12)).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&t.text).color(fg));
                        ui.add_space(12.0);
                        if ui.add(sc.text_button("Dismiss", if t.error { sc.error } else { sc.primary_container })).clicked() {
                            dismiss = true;
                        }
                    });
                });
            });
        if dismiss {
            self.toast = None;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() {
            self.handle(m);
        }
        if !self.sized {
            self.sized = true;
            let r = ctx.screen_rect();
            if r.width() < 800.0 || r.height() < 500.0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1180.0, 760.0)));
            }
        }
        // keep an eye on live links so "opened" shows up by itself
        let now = chrono::Utc::now();
        let live = self.records.iter().any(|r| !r.status(now).done());
        if self.client.is_some() && live {
            if self.last_poll.is_none_or(|t| t.elapsed() >= Duration::from_secs(4)) {
                self.poll();
            }
            ctx.request_repaint_after(Duration::from_millis(1000));
        }
        // wipe what we put on the clipboard after 30 s
        if let Some(t) = self.receive.copied_at {
            if t.elapsed() >= Duration::from_secs(30) {
                ctx.copy_text(String::new());
                self.receive.copied_at = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }

        self.top_bar(ctx);
        crate::ui::show(self, ctx);
        self.account_dialog(ctx);
        self.snackbar(ctx);
    }
}
