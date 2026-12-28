//! The menu over the player bar's Automix button: what's in Settings › Automix, small. Which
//! of it shows at once is up to the user, the rest is behind the arrow at its end. The mini
//! player has the least of it below its strip.

use eframe::egui::{self, Color32, Rect, Sense, Ui, pos2, vec2};

use super::mix::MixLook;
use super::pages as p;
use super::{Action, App, widgets};
use crate::audio::{Drops, MixWhere, Part};
use crate::theme::{self, icon};

/// How wide the menu is, and the room left and right in it.
const WIDTH: f32 = 312.0;
const PAD: f32 = 12.0;
/// The last row's height, with the room over it.
const FOOT: f32 = 46.0;
/// In a window lower than this it goes without the song's shape.
const WAVE_FROM: f32 = 720.0;

/// What the menu can hold, below its switch, in the order it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Item {
    Drops,
    Short,
    Length,
    Tempo,
    Where,
    Cuts,
    Picks,
    OnlyPart,
    Look,
    Now,
    Whole,
    /// The arrow that opens to all the others.
    More,
}

impl Item {
    pub(super) const ALL: [Self; 12] =
        [Self::Drops, Self::Short, Self::Length, Self::Tempo, Self::Where, Self::Cuts, Self::Picks, Self::OnlyPart, Self::Look, Self::Now, Self::Whole, Self::More];

    fn key(self) -> &'static str {
        match self {
            Self::Whole => "whole",
            Self::Drops => "drops",
            Self::Short => "short",
            Self::Length => "length",
            Self::Tempo => "tempo",
            Self::Where => "where",
            Self::Cuts => "cuts",
            Self::Picks => "picks",
            Self::OnlyPart => "part",
            Self::Look => "look",
            Self::Now => "now",
            Self::More => "more",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Drops => crate::tr!("settings-automix-drops"),
            Self::Short => crate::tr!("settings-automix-short"),
            Self::Length => crate::tr!("settings-automix-length"),
            Self::Tempo => crate::tr!("settings-automix-tempo"),
            Self::Where => crate::tr!("settings-automix-where"),
            Self::Cuts => crate::tr!("settings-automix-cuts"),
            Self::Picks => crate::tr!("settings-automix-picks"),
            Self::OnlyPart => crate::tr!("settings-automix-only-part"),
            Self::Look => crate::tr!("settings-automix-look"),
            Self::Now => crate::tr!("ui-mix-now"),
            Self::Whole => crate::tr!("ui-mix-whole"),
            Self::More => crate::tr!("ui-mix-more"),
        }
    }

    /// Whether it does anything as Automix is set.
    fn applies(self, app: &App) -> bool {
        match self {
            Self::Where => !app.automix_short,
            Self::Cuts => app.automix_drops != Drops::Off,
            Self::OnlyPart => app.automix_marks && (app.automix_short || app.automix_drops != Drops::Off),
            _ => true,
        }
    }
}

/// The entries the menu shows at once.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shown(Vec<Item>);

impl Default for Shown {
    fn default() -> Self {
        Self(vec![Item::Drops, Item::Short, Item::Length, Item::Now, Item::Whole, Item::More])
    }
}

impl Shown {
    /// As saved: their keys, or a "-" for none.
    pub(super) fn read(saved: &str) -> Self {
        Self(Item::ALL.into_iter().filter(|i| saved.split(',').any(|k| k == i.key())).collect())
    }

    pub(super) fn save(&self) -> String {
        if self.0.is_empty() { "-".into() } else { self.0.iter().map(|i| i.key()).collect::<Vec<_>>().join(",") }
    }

    fn has(&self, item: Item) -> bool {
        self.0.contains(&item)
    }

    fn set(&mut self, item: Item, on: bool) {
        self.0 = Item::ALL.into_iter().filter(|i| if *i == item { on } else { self.has(*i) }).collect();
    }
}

/// A tick for each entry there's something to set for, in the menu itself and in Settings.
pub(super) fn entries(app: &mut App, ui: &mut Ui) {
    let items: Vec<Item> = Item::ALL.into_iter().filter(|i| i.applies(app)).collect();
    for item in items {
        let on = app.automix_menu.has(item);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), on, item.name()));
        let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
        ui.painter().rect_filled(rect, theme::menu_item_radius(), theme::glass(0.08 * h));
        let tick = Rect::from_center_size(pos2(rect.left() + PAD + 8.0, rect.center().y), vec2(17.0, 17.0));
        if on {
            ui.painter().rect_filled(tick, 5.0, theme::glass(0.24));
            widgets::icon_at(ui, tick.center(), icon::CHECK, 12.0, theme::text());
        } else {
            ui.painter().rect_stroke(tick, 5.0, egui::Stroke::new(1.2, theme::glass(0.3)), egui::StrokeKind::Inside);
        }
        let x = tick.right() + 11.0;
        widgets::text_at(ui, pos2(x, rect.center().y - 9.0), item.name(), theme::regular(13.5), if on { theme::text() } else { theme::text_dim() }, rect.right() - PAD - x);
        if resp.clicked() {
            app.automix_menu.set(item, !on);
        }
    }
}

/// The menu over its `button`, ending at `over` for what's below to stay in sight.
pub(super) fn show(app: &mut App, button: &egui::Response, over: f32) {
    let gap = (button.rect.top() - over).max(0.0);
    let popup = widgets::menu_popup(button).align(egui::RectAlign::TOP_END).align_alternatives(&[egui::RectAlign::TOP_END]).gap(gap);
    let open = popup.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        widgets::menu_body(ui, WIDTH);
        // A low window scrolls it rather than cut it off.
        let room = (over - ui.ctx().content_rect().top() - 30.0).max(120.0);
        ui.set_max_height(room);
        egui::ScrollArea::vertical().max_height(room - FOOT).show(ui, |ui| rows(app, ui));
        ui.add_space(10.0);
        foot(app, ui);
    });
    // It opens as it usually is, whatever it was left at.
    if open.is_none() {
        button.ctx.data_mut(|d| {
            d.remove::<bool>(state("more"));
            d.remove::<bool>(state("edit"));
        });
    }
}

fn state(of: &str) -> egui::Id {
    egui::Id::unique(("automix-menu", of))
}

fn is(ui: &Ui, of: &str) -> bool {
    ui.data(|d| d.get_temp::<bool>(state(of))).unwrap_or(false)
}

fn turn(ui: &Ui, of: &str) {
    let on = is(ui, of);
    ui.data_mut(|d| d.insert_temp(state(of), !on));
}

fn accent(ui: &Ui) -> Color32 {
    ui.ctx().data(|d| d.get_temp::<Color32>(egui::Id::unique("accent"))).unwrap_or(theme::RED)
}

fn rows(app: &mut App, ui: &mut Ui) {
    let edit = is(ui, "edit");
    let on = app.crossfade && app.automix;
    ui.add_space(8.0);
    if edit {
        egui::Frame::new().inner_margin(egui::Margin::symmetric(PAD as i8, 0)).show(ui, |ui| {
            widgets::note(ui, crate::tr!("settings-automix-menu-shows"), theme::semibold(15.0), theme::text());
            widgets::note(ui, crate::tr!("settings-automix-menu-desc"), theme::regular(12.0), theme::text_dim());
        });
        ui.add_space(6.0);
        entries(app, ui);
    } else {
        switch(app, ui);
        let shown = app.automix_menu.clone();
        if on {
            let foot = |i: &Item| matches!(i, Item::Now | Item::More);
            for item in Item::ALL.into_iter().filter(|i| !foot(i) && shown.has(*i)) {
                row(app, ui, item);
            }
            if shown.has(Item::More) && is(ui, "more") {
                for item in Item::ALL.into_iter().filter(|i| *i != Item::More && !shown.has(*i)) {
                    row(app, ui, item);
                }
            }
        }
    }
}

/// The last row: Mix now, and the rest as icons.
fn foot(app: &mut App, ui: &mut Ui) {
    let (edit, on) = (is(ui, "edit"), app.crossfade && app.automix);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
    right.spacing_mut().item_spacing.x = 2.0;
    let shown = app.automix_menu.clone();
    let usual = on && !edit;
    if usual && shown.has(Item::More) && Item::ALL.into_iter().any(|i| i != Item::More && !shown.has(i) && i.applies(app)) {
        let more = is(&right, "more");
        let (name, mark) = if more { (crate::tr!("player-less"), icon::CHEVRON_UP) } else { (crate::tr!("player-more"), icon::CHEVRON_DOWN) };
        if widgets::icon_button(&mut right, mark, 16.0, name, more).clicked() {
            turn(&right, "more");
        }
    }
    if widgets::icon_button(&mut right, icon::SETTINGS, 16.0, crate::tr!("ui-mix-settings"), false).clicked() {
        app.open_automix_settings();
        ui.close();
    }
    let name = if edit { crate::tr!("ui-done") } else { crate::tr!("ui-mix-customize") };
    // (An empty glyph under the pencil: the icon font has none.)
    let pencil = widgets::icon_button(&mut right, if edit { icon::CHECK } else { '\u{200b}' }, 16.0, name, edit);
    if !edit {
        super::vector::pencil(&right, pencil.rect.center(), 14.0, if pencil.hovered() { theme::text() } else { theme::text_dim() });
    }
    if pencil.clicked() {
        turn(&right, "edit");
    }
    if usual && shown.has(Item::Now) {
        let end = right.min_rect().left();
        if mix_now(app, ui, rect.with_max_x(end.max(rect.left() + 60.0)), crate::tr!("ui-mix-now")) {
            ui.close();
        }
    }
}

/// Mix now at the left of `rect`. True once it's clicked.
fn mix_now(app: &mut App, ui: &mut Ui, rect: Rect, label: &str) -> bool {
    let can = app.can_mix_now();
    let plain = if can { 1.0 } else { 0.4 };
    let g = widgets::galley(ui, label, theme::semibold(13.5), theme::text(), rect.width() - 46.0);
    let w = g.size().x + 46.0;
    let area = Rect::from_min_size(rect.min, vec2(w, rect.height()));
    let resp = ui.interact(area, ui.scope_id().with("mix-now"), if can { Sense::click() } else { Sense::hover() });
    let resp = widgets::named(resp, crate::tr!("ui-mix-now"));
    let resp = if can { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), can && resp.hovered(), 0.12);
    ui.painter().rect_filled(area, theme::corner(10.0), theme::glass(0.08 * h));
    let icon_x = area.left() + PAD + 8.0;
    widgets::icon_at(ui, pos2(icon_x, area.center().y), icon::SKIP_FORWARD, 15.0, theme::text().gamma_multiply(plain));
    ui.painter().galley(pos2(area.left() + PAD + 24.0, area.center().y - g.size().y / 2.0), g, theme::text().gamma_multiply(plain));
    if resp.clicked() {
        app.actions.push(Action::MixNow);
    }
    resp.clicked()
}

/// The button's word for playing the song in full, in the middle of a button at `c`.
pub(super) fn in_full(ui: &Ui, c: egui::Pos2, lit: bool, shown: f32) {
    let color = theme::with_alpha(if lit { theme::text() } else { theme::text_dim() }, shown);
    let g = widgets::galley(ui, crate::tr!("ui-mix-whole-short"), theme::semibold(12.5), color, IN_FULL_MOST);
    ui.painter().galley(c - g.size() / 2.0, g, color);
}

/// As wide as those words get, and how wide they are here.
const IN_FULL_MOST: f32 = 130.0;

pub(super) fn in_full_width(ui: &Ui) -> f32 {
    widgets::galley(ui, crate::tr!("ui-mix-whole-short"), theme::semibold(12.5), theme::text(), IN_FULL_MOST).size().x
}

/// Automix's own switch, with when the next change comes.
fn switch(app: &mut App, ui: &mut Ui) {
    let mut on = app.crossfade && app.automix;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let w = rect.width() - 2.0 * PAD - 56.0;
    let hint = app.mix_out_short().filter(|_| on);
    let y = if hint.is_some() { rect.top() } else { rect.top() + 9.0 };
    widgets::text_at(ui, pos2(rect.left() + PAD, y), crate::tr!("settings-automix"), theme::semibold(16.0), theme::text(), w);
    if let Some(hint) = hint {
        widgets::text_at(ui, pos2(rect.left() + PAD, rect.top() + 22.0), &hint, theme::regular(12.0), theme::text_dim(), w);
    }
    if toggle_at(ui, rect, &mut on, crate::tr!("settings-automix")) {
        (app.automix, app.crossfade) = (on, on);
        app.set_crossfade();
    }
}

/// A switch at the right of `rect`. True once it's turned.
fn toggle_at(ui: &mut Ui, rect: Rect, on: &mut bool, name: &str) -> bool {
    let mut right = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(rect.shrink2(vec2(PAD, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    p::toggle(&mut right, on, name).changed()
}

/// One of `labels` side by side in `rect`, `tinted` in the accent. Another one that's clicked.
pub(super) fn choice(ui: &mut Ui, rect: Rect, name: &str, labels: &[&str], picked: usize, tinted: bool) -> Option<usize> {
    let mut clicked = None;
    ui.painter().rect_filled(rect, theme::corner(10.0), theme::glass(0.07));
    let inner = rect.shrink(3.0);
    let each = inner.width() / labels.len() as f32;
    for (i, label) in labels.iter().enumerate() {
        let one = Rect::from_min_size(inner.min + vec2(each * i as f32, 0.0), vec2(each, inner.height()));
        let resp = ui.interact(one, ui.scope_id().with((name, i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), i == picked, format!("{name}: {label}")));
        let on = theme::anim_bool(ui.ctx(), resp.id.with("on"), i == picked, 0.16);
        let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
        let accent = accent(ui);
        let (fill, text) = if tinted { (theme::with_alpha(accent, 0.28), theme::lerp_color(accent, theme::text(), 0.6)) } else { (theme::glass(0.16), theme::text()) };
        ui.painter().rect_filled(one, theme::corner(8.0), fill.gamma_multiply(on));
        let color = theme::lerp_color(theme::lerp_color(theme::text_dim(), theme::text(), 0.5 * h), text, on);
        let font = if i == picked { theme::semibold(12.5) } else { theme::regular(12.5) };
        let g = widgets::galley(ui, label, font, color, each - 6.0);
        ui.painter().galley(one.center() - g.size() / 2.0, g, color);
        if resp.clicked() && i != picked {
            clicked = Some(i);
        }
    }
    clicked
}

/// The three ways Drop mix can be set, in `rect`.
pub(super) fn drops_choice(app: &mut App, ui: &mut Ui, rect: Rect) {
    let labels = [crate::tr!("settings-automix-drops-auto"), crate::tr!("settings-automix-drops-always"), crate::tr!("settings-automix-look-off")];
    let picked = Drops::ALL.iter().position(|d| *d == app.automix_drops).unwrap_or(0);
    if let Some(i) = choice(ui, rect, crate::tr!("settings-automix-drops"), &labels, picked, true) {
        app.automix_drops = Drops::ALL[i];
        app.set_crossfade();
        app.sync_parts();
    }
}

/// A file's name as from one kind of music to another, in any language: "Rap → EDM".
pub(super) fn kinds(name: &str) -> String {
    let Some((from, to)) = name.split_once(" to ") else { return name.to_owned() };
    let mut to = to.chars();
    let first: String = to.next().into_iter().flat_map(char::to_uppercase).collect();
    format!("{from} → {first}{}", to.as_str())
}

/// What Drop mix does as it's set, or for the next song.
fn drops_words(app: &App) -> String {
    match app.automix_drops {
        Drops::Always => crate::tr!("ui-drop-always").to_owned(),
        Drops::Off => crate::tr!("ui-drop-off").to_owned(),
        Drops::Auto => {
            let out = app.audio.status.mix_out(app.generation);
            match (app.audio.status.mix_file(), out) {
                (Some(file), Some(out)) if out.drop => crate::tr!("ui-drop-next", name = kinds(&file.name)),
                (Some(file), Some(_)) => crate::tr!("ui-drop-next-none", name = kinds(&file.name)),
                _ => crate::tr!("ui-drop-auto").to_owned(),
            }
        }
    }
}

/// Short mix's length in seconds or in percent, in `rect`.
pub(super) fn unit_choice(app: &mut App, ui: &mut Ui, rect: Rect) {
    let labels = [crate::tr!("settings-automix-short-time"), "%"];
    if let Some(i) = choice(ui, rect, crate::tr!("settings-automix-short-length"), &labels, usize::from(app.automix_short_percent), false) {
        app.automix_short_percent = i == 1;
        app.set_crossfade();
        app.sync_parts();
    }
}

/// How long that is, as it's written big: "2:00", or "50 %".
pub(super) fn short_words(app: &App) -> String {
    match app.short_part() {
        Part::Share(percent) => format!("{percent} %"),
        part => super::fmt_time(part.secs(0.0) as u32),
    }
}

/// Its slider, `width` wide.
pub(super) fn short_slider(app: &mut App, ui: &mut Ui, width: f32) {
    let name = crate::tr!("settings-automix-short-length");
    let (v, range, home) = if app.automix_short_percent {
        (&mut app.automix_short_share, (super::SHARE_LEAST as f32, 100.0, 5.0), super::SHORT_SHARE)
    } else {
        (&mut app.automix_short_secs, (super::SHORT_LEAST as f32, super::SHORT_MOST as f32, 5.0), super::SHORT_SECS)
    };
    let mut f = *v as f32;
    let resp = p::slider_track_home(ui, &mut f, range, Some(range.0), Some(home as f32), width, name);
    if resp.changed() {
        *v = f.round() as u32;
        app.set_crossfade();
        app.sync_parts();
    }
}

/// The playing song's shape, with the part of it that's played in the accent.
fn shape(app: &App, ui: &mut Ui) {
    let Some(total) = app.audio.status.duration().map(|d| d.as_secs_f32()) else { return };
    let Some(wave) = app.waveform(total) else { return };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let area = rect.shrink2(vec2(PAD, 0.0));
    let (from, to) = app.played_part().unwrap_or((0.0, 1.0));
    let (from, to) = (ui.ctx().animate_value_with_time(state("from"), from, 0.25), ui.ctx().animate_value_with_time(state("to"), to, 0.25));
    let n = (area.width() / 4.0) as usize;
    let step = area.width() / n as f32;
    let accent = accent(ui);
    for (i, tall) in wave.bars(n).into_iter().enumerate() {
        let along = (i as f32 + 0.5) / n as f32;
        let x = area.left() + step * (i as f32 + 0.5);
        let bar = Rect::from_min_max(pos2(x - 1.2, area.bottom() - (area.height() * tall).max(2.4)), pos2(x + 1.2, area.bottom()));
        ui.painter().rect_filled(bar, 1.2, if (from..=to).contains(&along) { accent } else { theme::glass(0.16) });
    }
}

fn row(app: &mut App, ui: &mut Ui, item: Item) {
    if !item.applies(app) {
        return;
    }
    let name = item.name();
    match item {
        Item::Drops => {
            ui.add_space(8.0);
            label(ui, name, None);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
            drops_choice(app, ui, rect.shrink2(vec2(PAD, 0.0)));
            ui.add_space(4.0);
            let words = drops_words(app);
            // (Onto a second line, where a language needs it.)
            let w = ui.available_width() - 2.0 * PAD;
            let g = widgets::galley_wrapped(ui, &words, theme::regular(12.0), theme::text_dim(), w, 2);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y + 3.0), Sense::hover());
            let x = if crate::i18n::rtl() { rect.right() - PAD - g.size().x } else { rect.left() + PAD };
            ui.painter().galley(pos2(x, rect.top()), g, theme::text_dim());
        }
        Item::Short => {
            ui.add_space(4.0);
            if plain_switch(ui, name, &mut app.automix_short) {
                app.set_crossfade();
                app.sync_parts();
            }
            if app.automix_short {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                let words = short_words(app);
                // Not for the playing song while it's to play in full.
                let color = if app.play_whole { theme::text_faint() } else { theme::text() };
                let big = widgets::text_at(ui, pos2(rect.left() + PAD, rect.top()), &words, theme::semibold(28.0), color, 130.0);
                // Of the playing song, what a share comes to.
                let secs = app.audio.status.duration().map(|d| d.as_secs_f64()).filter(|_| app.automix_short_percent);
                let of = match secs {
                    Some(d) => {
                        let part = super::fmt_time(app.short_part().secs(d).min(d) as u32);
                        crate::tr!("ui-mix-part-of", part = part, total = super::fmt_time(super::whole_length(d as f32)))
                    }
                    None => crate::tr!("ui-mix-per-song").to_owned(),
                };
                let units = Rect::from_min_size(pos2(rect.right() - PAD - 104.0, rect.top() + 6.0), vec2(104.0, 30.0));
                widgets::text_at(ui, pos2(big.right() + 7.0, rect.top() + 14.0), &of, theme::regular(12.5), theme::text_dim(), units.left() - big.right() - 13.0);
                unit_choice(app, ui, units);
                ui.add_space(6.0);
                padded(ui, |ui, w| short_slider(app, ui, w));
                if ui.ctx().content_rect().height() >= WAVE_FROM {
                    ui.add_space(4.0);
                    shape(app, ui);
                }
                // From where to where that is in the playing song.
                if let Some(out) = app.audio.status.mix_out(app.generation) {
                    let at = |secs: f64| super::fmt_time(secs as u32);
                    let words = if app.play_whole { crate::tr!("ui-mix-plays-whole").to_owned() } else { crate::tr!("ui-mix-plays", from = at(out.from), to = at(out.start)) };
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
                    widgets::text_at(ui, pos2(rect.left() + PAD, rect.top() + 4.0), &words, theme::regular(12.0), theme::text_dim(), rect.width() - 2.0 * PAD);
                    ui.add_space(8.0);
                }
            }
        }
        Item::Length => {
            if slider(ui, name, &mut app.automix_secs, (super::AUTOMIX_LEAST, super::AUTOMIX_MAX, super::AUTOMIX_SECS), "s") {
                app.set_crossfade();
            }
        }
        Item::Tempo => {
            if slider(ui, name, &mut app.automix_tempo, (1, super::AUTOMIX_TEMPO_MAX, super::AUTOMIX_TEMPO), "%") {
                app.set_crossfade();
            }
        }
        Item::Where => {
            let picked = opens(ui, name, p::mix_where_name(app.automix_where), &MixWhere::ALL.map(|w| (w, p::mix_where_name(w), w == app.automix_where)));
            if let Some(place) = picked {
                app.automix_where = place;
                app.set_crossfade();
            }
        }
        Item::Look => {
            let picked = opens(ui, name, p::mix_look_name(app.automix_look), &MixLook::ALL.map(|l| (l, p::mix_look_name(l), l == app.automix_look)));
            app.automix_look = picked.unwrap_or(app.automix_look);
        }
        Item::Cuts => {
            if plain_switch(ui, name, &mut app.automix_cuts) {
                app.sync_parts();
            }
        }
        Item::Picks => {
            plain_switch(ui, name, &mut app.automix_picks);
        }
        Item::OnlyPart => {
            plain_switch(ui, name, &mut app.automix_only_part);
        }
        Item::Whole => {
            if app.current().is_some() && plain_switch(ui, name, &mut app.play_whole) {
                app.sync_parts();
            }
        }
        Item::Now => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            if mix_now(app, ui, rect, name) {
                ui.close();
            }
        }
        Item::More => {}
    }
}

/// A row's name, and its value at the end.
fn label(ui: &mut Ui, name: &str, value: Option<&str>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let mut end = rect.right() - PAD;
    if let Some(value) = value {
        let g = widgets::galley(ui, value, theme::regular(13.0), theme::text_dim(), 80.0);
        end -= g.size().x;
        ui.painter().galley(pos2(end, rect.top() + 2.0), g, theme::text_dim());
    }
    widgets::text_at(ui, pos2(rect.left() + PAD, rect.top() + 1.0), name, theme::regular(13.5), theme::text(), end - rect.left() - PAD - 8.0);
}

/// `add` with the width between the menu's sides. (A slider's own margin is part of it.)
fn padded(ui: &mut Ui, add: impl FnOnce(&mut Ui, f32)) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let rect = rect.shrink2(vec2(PAD - 8.0, 0.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    add(&mut child, rect.width());
}

/// True once it's moved.
fn slider(ui: &mut Ui, name: &str, v: &mut u32, (least, most, home): (u32, u32, u32), unit: &str) -> bool {
    ui.add_space(6.0);
    label(ui, name, Some(&format!("{v} {unit}")));
    let mut f = *v as f32;
    padded(ui, |ui, w| {
        p::slider_track_home(ui, &mut f, (least as f32, most as f32, 1.0), Some(least as f32), Some(home as f32), w, name);
    });
    let was = std::mem::replace(v, f as u32);
    was != *v
}

/// A name with a switch. True once it's turned.
fn plain_switch(ui: &mut Ui, name: &str, on: &mut bool) -> bool {
    let w = ui.available_width() - 2.0 * PAD - 56.0;
    let g = ui.painter().layout(name.to_owned(), theme::regular(13.5), theme::text(), w);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), (g.size().y + 14.0).max(36.0)), Sense::hover());
    ui.painter().galley(pos2(rect.left() + PAD, rect.center().y - g.size().y / 2.0), g, theme::text());
    toggle_at(ui, rect, on, name)
}

/// A name with what's `picked`, that opens to all there is beside the menu.
fn opens<T: Copy>(ui: &mut Ui, name: &str, picked: &str, all: &[(T, &str, bool)]) -> Option<T> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let resp = widgets::named(resp, name).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered() || widgets::submenu_open(ui, &resp), 0.12);
    ui.painter().rect_filled(rect, theme::menu_item_radius(), theme::glass(0.08 * h));
    let end = rect.right() - PAD - 16.0;
    let y = rect.center().y;
    let shown = widgets::text_at(ui, pos2(rect.left() + PAD, y - 9.0), name, theme::regular(13.5), theme::text(), rect.width() * 0.6);
    let g = widgets::galley(ui, picked, theme::regular(12.5), theme::text_dim(), (end - shown.right() - 8.0).max(0.0));
    ui.painter().galley(pos2(end - g.size().x, y - g.size().y / 2.0), g, theme::text_dim());
    widgets::icon_at(ui, pos2(rect.right() - PAD - 6.0, y), icon::CHEVRON_RIGHT, 13.0, theme::text_dim());
    let mut clicked = None;
    // Not for a pointer on the buttons below, with this scrolled away under them.
    let clip = ui.clip_rect();
    if !widgets::submenu_open(ui, &resp) && !ui.ctx().pointer_latest_pos().is_some_and(|at| clip.contains(at)) {
        return None;
    }
    widgets::show_submenu(ui, &resp, |ui| {
        widgets::menu_body(ui, 190.0);
        for (one, name, on) in all {
            if p::option_row(ui, name, *on).clicked() {
                clicked = Some(*one);
            }
        }
    });
    clicked
}

/// Below the mini player's strip: Drop mix, Short mix and Mix now.
pub(super) fn strip(app: &mut App, ui: &mut Ui, area: Rect) {
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("mini-mixing").max_rect(area.shrink2(vec2(4.0, 6.0))));
    let ui = &mut ui;
    ui.spacing_mut().item_spacing.y = 0.0;
    if !(app.crossfade && app.automix) {
        switch(app, ui);
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let choices = Rect::from_min_max(pos2(rect.right() - PAD - 190.0, rect.center().y - 16.0), pos2(rect.right() - PAD, rect.center().y + 16.0));
    widgets::text_at(ui, pos2(rect.left() + PAD, rect.center().y - 9.0), crate::tr!("settings-automix-drops"), theme::regular(13.5), theme::text(), choices.left() - rect.left() - PAD - 8.0);
    drops_choice(app, ui, choices);

    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let mut on = app.automix_short;
    if toggle_at(ui, rect, &mut on, crate::tr!("settings-automix-short")) {
        app.automix_short = on;
        app.set_crossfade();
        app.sync_parts();
    }
    let units = Rect::from_min_size(pos2(rect.right() - PAD - 56.0 - 100.0, rect.center().y - 15.0), vec2(100.0, 30.0));
    let name = widgets::text_at(ui, pos2(rect.left() + PAD, rect.center().y - 9.0), crate::tr!("settings-automix-short"), theme::regular(13.5), theme::text(), units.left() - rect.left() - PAD - 60.0);
    if app.automix_short {
        let x = name.right() + 8.0;
        let words = widgets::text_at(ui, pos2(x, rect.center().y - 9.0), &short_words(app), theme::semibold(13.5), theme::text(), 52.0);
        let x = words.right() + 5.0;
        widgets::text_at(ui, pos2(x, rect.center().y - 8.0), crate::tr!("ui-mix-per-song"), theme::regular(12.0), theme::text_dim(), (units.left() - x - 6.0).max(0.0));
        unit_choice(app, ui, units);
        padded(ui, |ui, w| short_slider(app, ui, w));
    }
    let bottom = area.bottom() - 6.0;
    let rect = Rect::from_min_max(pos2(area.left() + 4.0, bottom - 32.0), pos2(area.right() - 4.0, bottom));
    // Automix's own switch at the right of it.
    let g = widgets::galley(ui, crate::tr!("settings-automix"), theme::regular(13.5), theme::text(), 90.0);
    let x = rect.right() - PAD - 54.0 - g.size().x;
    mix_now(app, ui, rect.with_max_x(x - 8.0), crate::tr!("ui-mix-now"));
    ui.painter().galley(pos2(x, rect.center().y - g.size().y / 2.0), g, theme::text());
    let mut on = true;
    if toggle_at(ui, rect, &mut on, crate::tr!("settings-automix")) {
        (app.automix, app.crossfade) = (on, on);
        app.set_crossfade();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_name_reads_as_from_one_kind_to_another() {
        assert_eq!(kinds("Pop to pop"), "Pop → Pop");
        assert_eq!(kinds("Rap to EDM"), "Rap → EDM");
        assert_eq!(kinds("My own"), "My own");
        assert_eq!(kinds("x to "), "x → ");
    }

    #[test]
    fn the_menus_entries_are_kept_in_their_order() {
        let mut shown = Shown::default();
        assert_eq!(Shown::read(&shown.save()), shown);
        shown.set(Item::Tempo, true);
        shown.set(Item::Whole, false);
        assert_eq!(shown.save(), "drops,short,length,tempo,now,more");
        for item in Item::ALL {
            shown.set(item, false);
        }
        // None at all is kept too, rather than back to the usual ones.
        assert_eq!(shown.save(), "-");
        assert_eq!(Shown::read("-"), shown);
        assert_eq!(Shown::read("now,nonsense,drops").save(), "drops,now");
    }
}
