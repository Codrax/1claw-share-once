use crate::api::OpenError;
use crate::app::{App, View};
use crate::share::{self, Expiry, Record, Status, local_time, relative};
use crate::theme::{self, Role, Scheme, chip, dialog, field_label, segmented};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use std::time::{Duration, Instant};

fn pane(sc: &Scheme) -> egui::Frame {
    egui::Frame::new().fill(sc.surface_container_low).inner_margin(Margin { left: 0, right: 12, top: 0, bottom: 12 })
}

fn sheet(ui: &mut egui::Ui, sc: &Scheme, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(sc.surface).corner_radius(CornerRadius::same(24)).inner_margin(Margin::same(24)).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, add);
    });
}

fn status_style(sc: &Scheme, s: Status) -> (Color32, Role) {
    match s {
        Status::Waiting => (sc.primary, Role::Primary),
        Status::Opened => (sc.tertiary, Role::Tertiary),
        Status::UsedUp => (sc.error, Role::Error),
        Status::Expired | Status::Revoked => (sc.outline, Role::Neutral),
    }
}

fn right_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 44.0), egui::Layout::right_to_left(egui::Align::Center), add);
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let sc = theme::scheme(ctx);
    drawer(app, ctx, &sc);
    egui::CentralPanel::default().frame(pane(&sc)).show(ctx, |ui| {
        sheet(ui, &sc, |ui| match app.view.clone() {
            View::New => new_share(app, ui, &sc),
            View::Sent(id) => match app.record(&id).cloned() {
                Some(r) => sent(app, ui, &sc, &r),
                None => app.view = View::New,
            },
            View::Open => receive(app, ui, &sc),
        });
    });
    revoke_dialog(app, ctx, &sc);
}

fn drawer(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    egui::SidePanel::left("links")
        .resizable(true)
        .show_separator_line(false)
        .default_width(270.0)
        .frame(sc.panel(sc.surface_container_low).inner_margin(Margin::symmetric(12, 12)))
        .show(ctx, |ui| {
            let b = sc.filled("+   New secret link").min_size(egui::vec2(ui.available_width(), 48.0)).corner_radius(CornerRadius::same(16));
            if ui.add(b).clicked() {
                app.view = View::New;
            }
            ui.add_space(8.0);
            if theme::nav_item(ui, sc, "📥   Open a link", app.view == View::Open, 44.0).clicked() {
                app.view = View::Open;
            }
            ui.add_space(10.0);
            let now = chrono::Utc::now();
            let live = app.records.iter().filter(|r| !r.status(now).done()).count();
            ui.label(RichText::new(format!("SENT · {} · {live} live", app.records.len())).small().strong().color(sc.on_surface_variant));
            ui.add_space(4.0);
            let mut clicked = None;
            egui::ScrollArea::vertical().show(ui, |ui| {
                if app.records.is_empty() {
                    ui.label(RichText::new("Links you send show up here, with when they were opened.").small().color(sc.on_surface_variant));
                }
                for r in &app.records {
                    let sel = app.view == View::Sent(r.share_id.clone());
                    let flash = app.flash.get(&r.share_id).map(|t| t.elapsed().as_secs_f32()).unwrap_or(99.0);
                    if item(ui, sc, r, sel, flash, now).clicked() {
                        clicked = Some(r.clone());
                    }
                }
            });
            if let Some(r) = clicked {
                app.view = View::Sent(r.share_id.clone());
                if app.client.is_some() && !app.events.contains_key(&r.share_id) {
                    app.load_events(&r);
                }
            }
        });
}

fn item(ui: &mut egui::Ui, sc: &Scheme, r: &Record, selected: bool, flash: f32, now: chrono::DateTime<chrono::Utc>) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 54.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let mut bg = if selected {
            sc.secondary_container
        } else if resp.hovered() {
            theme::mix(sc.surface_container_low, sc.on_surface, 0.08)
        } else {
            sc.surface_container_low
        };
        if flash < 3.0 {
            bg = theme::mix(bg, sc.tertiary_container, 1.0 - flash / 3.0);
            ui.ctx().request_repaint();
        }
        p.rect_filled(rect, CornerRadius::same(27), bg);
        let st = r.status(now);
        let (dot, _) = status_style(sc, st);
        let c = egui::pos2(rect.left() + 22.0, rect.center().y);
        if st == Status::Waiting {
            let t = ui.input(|i| i.time) as f32;
            p.circle_filled(c, 6.0 + 3.0 * (t * 2.5).sin().abs(), dot.gamma_multiply(0.25));
            ui.ctx().request_repaint_after(Duration::from_millis(60));
        }
        p.circle_filled(c, 4.5, dot);
        let fg = if selected { sc.on_secondary_container } else { sc.on_surface };
        let x = rect.left() + 40.0;
        let sub = match st {
            Status::Waiting => format!("waiting · expires {}", relative(&r.expires_at, now)),
            Status::Opened => format!("opened {}/{}", r.opened, r.reads),
            Status::UsedUp => format!("🔥 burned · {}", r.first_read.as_deref().map(local_time).unwrap_or_else(|| "read".into())),
            _ => st.label().to_string(),
        };
        let name = p.layout_no_wrap(r.label.clone(), egui::FontId::proportional(14.5), fg);
        let sub = p.layout_no_wrap(sub, egui::FontId::proportional(11.5), sc.on_surface_variant);
        let clip = p.with_clip_rect(rect.shrink(4.0));
        clip.galley(egui::pos2(x, rect.center().y - 18.0), name, fg);
        clip.galley(egui::pos2(x, rect.center().y + 2.0), sub, sc.on_surface_variant);
    }
    resp
}

fn header(ui: &mut egui::Ui, sc: &Scheme, icon: &str, title: &str, sub: &str) {
    ui.horizontal(|ui| {
        theme::icon_tile(ui, sc, icon, 48.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(22.0).color(sc.on_surface));
            ui.label(RichText::new(sub).color(sc.on_surface_variant));
        });
    });
    ui.add_space(16.0);
}

fn new_share(app: &mut App, ui: &mut egui::Ui, sc: &Scheme) {
    header(ui, sc, "✉", "New secret link", "Stop pasting passwords into Slack. The link works once, then it's gone.");
    if app.client.is_none() {
        sc.card(1).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Connect your 1Claw key to send links. You can still open links without one.").color(sc.on_surface_variant));
            ui.add_space(6.0);
            if ui.add(sc.filled("🔑  Connect 1Claw")).clicked() {
                app.account.open = true;
            }
        });
        return;
    }
    let f = &mut app.form;
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        field_label(ui, sc, "What is it?");
        ui.add(egui::TextEdit::singleline(&mut f.label).hint_text("staging db password").margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            field_label(ui, sc, "The secret");
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 18.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut app.show_value, RichText::new("show").small());
            });
        });
        egui::Frame::new().fill(sc.surface_container_high).corner_radius(CornerRadius::same(14)).inner_margin(Margin::same(4)).show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut f.value)
                    .password(!app.show_value)
                    .font(egui::TextStyle::Monospace)
                    .hint_text("paste it here")
                    .frame(false)
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
        });
        ui.label(RichText::new(format!("{} characters · stored in 1Claw, never on disk here", f.value.chars().count())).small().color(sc.on_surface_variant));

        let ui = &mut cols[1];
        field_label(ui, sc, "Link expires after");
        segmented(ui, sc, &mut f.expiry, &Expiry::ALL);
        ui.add_space(10.0);
        field_label(ui, sc, "Can be opened");
        ui.horizontal(|ui| {
            let unit = if f.reads == 1 { " time" } else { " times" };
            ui.add(egui::DragValue::new(&mut f.reads).range(1..=20).suffix(unit));
            if f.reads == 1 {
                chip(ui, sc, "burn after reading", Role::Error);
            }
        });
        ui.add_space(10.0);
        field_label(ui, sc, "Only for (optional)");
        ui.add(egui::TextEdit::singleline(&mut f.email).hint_text("alex@company.com - empty = anyone with the link").margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
        ui.add_space(8.0);
        field_label(ui, sc, "Passphrase (optional, send it another way)");
        ui.add(egui::TextEdit::singleline(&mut f.passphrase).password(true).margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
        ui.add_space(8.0);
        egui::CollapsingHeader::new(RichText::new("More").color(sc.on_surface_variant)).show(ui, |ui| {
            field_label(ui, sc, "Only from these IPs / CIDRs");
            ui.add(egui::TextEdit::singleline(&mut f.ips).hint_text("203.0.113.7, 10.0.0.0/8").margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
            ui.checkbox(&mut f.cleanup, "Delete the value from the vault once the link is used up or expires");
            ui.horizontal(|ui| {
                field_label(ui, sc, "Keep it in vault");
                egui::ComboBox::from_id_salt("vault").selected_text(app.vaults.iter().find(|v| v.id == app.settings.vault).map(|v| v.name.as_str()).unwrap_or("-")).show_ui(ui, |ui| {
                    for v in &app.vaults {
                        ui.selectable_value(&mut app.settings.vault, v.id.clone(), &v.name);
                    }
                });
            });
        });
    });
    ui.add_space(16.0);
    let ok = !app.form.value.is_empty() && !app.settings.vault.is_empty() && app.busy == 0;
    right_row(ui, |ui| {
        if ui.add_enabled(ok, sc.filled("🔗   Create link").min_size(egui::vec2(170.0, 48.0))).clicked() {
            app.settings.save();
            app.create();
        }
        ui.label(
            RichText::new(format!(
                "{} read{} · expires in {}",
                app.form.reads,
                if app.form.reads == 1 { "" } else { "s" },
                Expiry::ALL.iter().find(|(e, _)| *e == app.form.expiry).map(|x| x.1).unwrap_or("")
            ))
            .color(sc.on_surface_variant),
        );
    });
}

fn qr(ui: &mut egui::Ui, sc: &Scheme, text: &str, size: f32) {
    let Ok(code) = qrcode::QrCode::new(text.as_bytes()) else { return };
    let w = code.width();
    let colors = code.to_colors();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(16), Color32::WHITE);
    let quiet = 2.0;
    let cell = (size - 16.0) / (w as f32 + quiet * 2.0);
    let o = rect.min + egui::vec2(8.0 + quiet * cell, 8.0 + quiet * cell);
    for (i, c) in colors.iter().enumerate() {
        if *c == qrcode::Color::Dark {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            p.rect_filled(egui::Rect::from_min_size(o + egui::vec2(x * cell, y * cell), egui::vec2(cell + 0.5, cell + 0.5)), 0.0, Color32::from_rgb(20, 20, 24));
        }
    }
    let _ = sc;
}

fn sent(app: &mut App, ui: &mut egui::Ui, sc: &Scheme, r: &Record) {
    let now = chrono::Utc::now();
    let st = r.status(now);
    let (_, role) = status_style(sc, st);
    let fresh = app.just_made.as_deref() == Some(&r.share_id);
    ui.horizontal(|ui| {
        theme::icon_tile(ui, sc, if st == Status::UsedUp { "🔥" } else { "🔗" }, 48.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&r.label).size(22.0).color(sc.on_surface));
                chip(ui, sc, st.label(), role);
                if r.passphrase {
                    chip(ui, sc, "passphrase", Role::Secondary);
                }
            });
            ui.label(RichText::new(format!("for {}  ·  {}  ·  {}", r.to, app.vault_name(&r.vault_id), r.path)).small().color(sc.on_surface_variant));
        });
    });
    ui.add_space(16.0);

    if fresh && !st.done() {
        egui::Frame::new().fill(sc.success_container).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("✔  Link ready. Send it to them. It stops working after it's opened.").color(sc.on_success_container));
        });
        ui.add_space(12.0);
    }

    ui.horizontal_top(|ui| {
        let w = (ui.available_width() - 250.0).max(320.0);
        ui.vertical(|ui| {
            ui.set_width(w);
            sc.card(1).show(ui, |ui| {
                ui.set_width(ui.available_width());
                field_label(ui, sc, "LINK");
                ui.add_space(2.0);
                let shown = if st.done() { RichText::new(&r.url).monospace().strikethrough().color(sc.outline) } else { RichText::new(&r.url).monospace().color(sc.on_surface) };
                ui.add(egui::Label::new(shown).wrap());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!st.done(), sc.filled("⎘  Copy link")).clicked() {
                        ui.ctx().copy_text(r.url.clone());
                        app.info("Link copied");
                    }
                    if !st.done() && ui.add(sc.tonal("⛔  Revoke")).clicked() {
                        app.confirm_revoke = Some(r.share_id.clone());
                    }
                    if st.done() && ui.add(sc.tonal("Remove from list")).clicked() {
                        app.forget(&r.share_id);
                    }
                });
            });
            ui.add_space(12.0);
            // the counters
            ui.horizontal(|ui| {
                let left = match st {
                    Status::Waiting | Status::Opened => relative(&r.expires_at, now).trim_start_matches("in ").to_string(),
                    _ => "-".into(),
                };
                stat(ui, sc, &format!("{}/{}", r.opened, r.reads), "opened");
                stat(ui, sc, &left, "left");
                stat(ui, sc, r.last_ip.as_deref().unwrap_or("-"), "last IP");
            });
            ui.add_space(12.0);
            sc.card(0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    field_label(ui, sc, "1CLAW AUDIT TRAIL");
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 20.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if app.client.is_some() && ui.add(sc.text_button("⟳", sc.on_surface_variant)).clicked() {
                            app.load_events(r);
                        }
                    });
                });
                ui.add_space(4.0);
                timeline(app, ui, sc, r);
            });
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            if st.done() {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(220.0, 220.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius::same(16), sc.surface_container_high);
                ui.painter().text(rect.center() - egui::vec2(0.0, 14.0), egui::Align2::CENTER_CENTER, if st == Status::UsedUp { "🔥" } else { "⌛" }, egui::FontId::proportional(54.0), sc.on_surface_variant);
                ui.painter().text(rect.center() + egui::vec2(0.0, 38.0), egui::Align2::CENTER_CENTER, format!("link {}", st.label()), egui::FontId::proportional(15.0), sc.on_surface_variant);
            } else {
                qr(ui, sc, &r.url, 220.0);
                ui.label(RichText::new("scan to open on a phone").small().color(sc.on_surface_variant));
            }
            if r.cleaned {
                ui.add_space(6.0);
                chip(ui, sc, "value deleted from vault", Role::Success);
            }
        });
    });
}

fn stat(ui: &mut egui::Ui, sc: &Scheme, big: &str, small: &str) {
    sc.card(2).show(ui, |ui| {
        ui.set_min_width(110.0);
        ui.label(RichText::new(big).size(22.0).strong().color(sc.on_surface));
        ui.label(RichText::new(small).small().color(sc.on_surface_variant));
    });
}

fn timeline(app: &App, ui: &mut egui::Ui, sc: &Scheme, r: &Record) {
    let mut rows: Vec<(String, String, String, Color32)> = vec![];
    if let Some(ev) = app.events.get(&r.share_id) {
        for e in ev {
            let what = match e.action.as_str() {
                a if a.contains("denied") || a.contains("fail") => "blocked attempt".to_string(),
                a if a.contains("share") && a.contains("creat") => "link created".to_string(),
                a if a.contains("read") || a.contains("access") => "opened".to_string(),
                a if a.contains("revoke") => "revoked".to_string(),
                a if a.contains("delete") => "value deleted".to_string(),
                a => a.to_string(),
            };
            let who = match (e.actor_type.as_str(), e.ip_address.as_deref()) {
                ("anonymous" | "" | "share", Some(ip)) => format!("from {ip}"),
                (t, Some(ip)) => format!("{t} · {ip}"),
                (t, None) => t.to_string(),
            };
            let col = if what == "opened" { sc.tertiary } else if what == "blocked attempt" { sc.error } else { sc.outline };
            rows.push((local_time(&e.created_at), what, who, col));
        }
    }
    if rows.is_empty() {
        rows.push((local_time(&r.created_at), "link created".into(), "you".into(), sc.outline));
    }
    for (t, what, who, col) in rows {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 22.0), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.0, col);
            ui.label(RichText::new(t).monospace().color(sc.on_surface_variant));
            ui.label(RichText::new(what).strong().color(sc.on_surface));
            ui.label(RichText::new(who).color(sc.on_surface_variant));
        });
    }
}

fn receive(app: &mut App, ui: &mut egui::Ui, sc: &Scheme) {
    header(ui, sc, "📥", "Open a link", "Someone sent you a Share Once link. No account needed.");
    let rc = &mut app.receive;
    let opened = matches!(rc.result, Some(Ok(_)));
    if !opened {
        field_label(ui, sc, "Link");
        let r = ui.add(egui::TextEdit::singleline(&mut rc.input).hint_text("https://.../share/3f2b8c1e-...").margin(Margin::symmetric(14, 12)).desired_width(f32::INFINITY));
        if rc.need_pass || !rc.passphrase.is_empty() {
            ui.add_space(8.0);
            field_label(ui, sc, "Passphrase");
            ui.add(egui::TextEdit::singleline(&mut rc.passphrase).password(true).margin(Margin::symmetric(14, 10)).desired_width(320.0));
        }
        ui.add_space(12.0);
        egui::Frame::new().fill(sc.tertiary_container).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("⚠  Opening it uses it up. If it's a one-time link, nobody (you included) can open it again.").color(sc.on_tertiary_container));
        });
        ui.add_space(12.0);
        let valid = share::share_id(&rc.input).is_some();
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let mut go = false;
        right_row(ui, |ui| {
            if ui.add_enabled(valid && !rc.busy, sc.filled(if rc.busy { "Opening..." } else { "🔓   Open secret" }).min_size(egui::vec2(170.0, 48.0))).clicked() || (enter && valid) {
                go = true;
            }
            if !rc.input.is_empty() && !valid {
                ui.label(RichText::new("that doesn't look like a share link").color(sc.error));
            }
        });
        if let Some(Err(e)) = &rc.result {
            let (icon, msg) = match e {
                OpenError::Gone => ("💨", "This link was already opened, expired, or was revoked. Ask the sender for a new one.".to_string()),
                OpenError::NeedsPassphrase => ("🔑", "This link needs a passphrase. The sender should give it to you separately.".to_string()),
                OpenError::Locked => ("🔒", "Too many wrong passphrases. The link is locked.".to_string()),
                OpenError::Other(s) => ("⚠", s.clone()),
            };
            ui.add_space(12.0);
            egui::Frame::new().fill(sc.error_container).corner_radius(CornerRadius::same(18)).inner_margin(Margin::same(18)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon).size(30.0));
                    ui.label(RichText::new(msg).size(15.0).color(sc.on_error_container));
                });
            });
        }
        if go {
            app.open_link();
        }
        return;
    }
    let Some(Ok(o)) = rc.result.clone() else { return };
    let last = o.max_access_count.is_some_and(|m| o.access_count >= m);
    sc.card(1).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            field_label(ui, sc, "SECRET");
            if last {
                chip(ui, sc, "🔥 burned, this was the last read", Role::Error);
            } else if let Some(m) = o.max_access_count {
                chip(ui, sc, &format!("{} of {m} reads used", o.access_count), Role::Tertiary);
            }
        });
        ui.add_space(6.0);
        egui::Frame::new().fill(sc.surface_container_highest).stroke(Stroke::new(1.0f32, sc.outline_variant)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut v = o.value.as_str();
            ui.add(egui::TextEdit::multiline(&mut v).font(egui::TextStyle::Monospace).frame(false).desired_rows(2).desired_width(f32::INFINITY));
        });
        ui.add_space(10.0);
        let mut copy = false;
        let mut done = false;
        ui.horizontal(|ui| {
            copy = ui.add(sc.filled("⎘  Copy")).clicked();
            done = ui.add(sc.tonal("Done, forget it")).clicked();
            if let Some(t) = rc.copied_at {
                ui.label(RichText::new(format!("copied · clipboard clears in {} s", 30u64.saturating_sub(t.elapsed().as_secs()))).color(sc.on_surface_variant));
            }
        });
        if copy {
            ui.ctx().copy_text(o.value.clone());
            rc.copied_at = Some(Instant::now());
        }
        if done {
            *rc = Default::default();
        }
    });
    ui.add_space(10.0);
    ui.label(RichText::new("Store it somewhere safe now (a password manager, or your own 1Claw vault). The sender can see when it was opened.").small().color(sc.on_surface_variant));
}

fn revoke_dialog(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    let Some(id) = app.confirm_revoke.clone() else { return };
    let label = app.record(&id).map(|r| r.label.clone()).unwrap_or_default();
    let mut go = false;
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    dialog(ctx, "Revoke link?", |ui| {
        ui.set_width(400.0);
        ui.label(RichText::new(format!("\"{label}\" stops working right away, and the value is deleted from your vault.")).color(sc.on_surface_variant));
        ui.add_space(14.0);
        right_row(ui, |ui| {
            go = ui.add(sc.danger("Revoke")).clicked();
            close |= ui.add(sc.text_button("Cancel", sc.primary)).clicked();
        });
    });
    if go {
        app.revoke(id);
        close = true;
    }
    if close {
        app.confirm_revoke = None;
    }
}
