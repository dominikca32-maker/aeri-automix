//! The menu over the player bar's Automix button: what's in Settings › Automix, small. Which
//! of it shows at once is up to the user, the rest is under More.

use eframe::egui::{self, Ui};

use super::mix::MixLook;
use super::pages as p;
use super::shell::{card_chips, tempo_slider};
use super::{Action, App, widgets};
use crate::audio::MixWhere;
use crate::theme::{self, icon};

/// What the menu can hold, below its switch, in the order it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Item {
    Whole,
    Modes,
    Length,
    Tempo,
    Where,
    Cuts,
    Picks,
    OnlyPart,
    Look,
    Now,
    /// The row that opens to all the others.
    More,
}

impl Item {
    pub(super) const ALL: [Self; 11] =
        [Self::Whole, Self::Modes, Self::Length, Self::Tempo, Self::Where, Self::Cuts, Self::Picks, Self::OnlyPart, Self::Look, Self::Now, Self::More];

    fn key(self) -> &'static str {
        match self {
            Self::Whole => "whole",
            Self::Modes => "modes",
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

    fn icon(self) -> char {
        match self {
            Self::Whole => icon::PIN,
            Self::Modes => icon::LIST_MUSIC,
            Self::Length => icon::EXPAND,
            Self::Tempo => icon::CHART,
            Self::Where => icon::HISTORY,
            Self::Cuts => icon::SHUFFLE,
            Self::Picks => icon::LIST_PLUS,
            Self::OnlyPart => icon::SHRINK,
            Self::Look => icon::COPY,
            Self::Now => icon::SKIP_FORWARD,
            Self::More => icon::CHEVRON_DOWN,
        }
    }

    fn name(self) -> String {
        match self {
            Self::Whole => tr!("ui-mix-whole").to_owned(),
            Self::Modes => format!("{} / {}", tr!("settings-automix-short"), tr!("settings-automix-drops")),
            Self::Length => tr!("settings-automix-length").to_owned(),
            Self::Tempo => tr!("settings-automix-tempo").to_owned(),
            Self::Where => tr!("settings-automix-where").to_owned(),
            Self::Cuts => tr!("settings-automix-cuts").to_owned(),
            Self::Picks => tr!("settings-automix-picks").to_owned(),
            Self::OnlyPart => tr!("settings-automix-only-part").to_owned(),
            Self::Look => tr!("settings-automix-look").to_owned(),
            Self::Now => tr!("ui-mix-now").to_owned(),
            Self::More => tr!("player-more").to_owned(),
        }
    }

    /// Whether it does anything as Automix is set.
    fn applies(self, app: &App) -> bool {
        match self {
            Self::Where => !app.automix_short,
            Self::Cuts => app.automix_drops,
            Self::OnlyPart => app.automix_marks && (app.automix_short || app.automix_drops),
            _ => true,
        }
    }
}

/// The entries the menu shows at once.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shown(Vec<Item>);

impl Default for Shown {
    fn default() -> Self {
        Self(vec![Item::Whole, Item::Modes, Item::Length, Item::Now, Item::More])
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

/// A switch for each entry, in the menu itself and in Settings.
pub(super) fn entries(app: &mut App, ui: &mut Ui) {
    for item in Item::ALL {
        let mut on = app.automix_menu.has(item);
        if p::switch_row(ui, item.icon(), &mut on, &item.name(), None).changed() {
            app.automix_menu.set(item, on);
        }
    }
}

/// The menu over its `button`.
pub(super) fn show(app: &mut App, button: &egui::Response) {
    let popup = widgets::menu_popup(button).align(egui::RectAlign::TOP_END).align_alternatives(&[egui::RectAlign::BOTTOM_END]);
    let open = popup.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        widgets::menu_body(ui, 284.0);
        // A low window scrolls it rather than cut it off.
        let room = (ui.ctx().content_rect().height() - 130.0).max(120.0);
        ui.set_max_height(room);
        egui::ScrollArea::vertical().max_height(room).show(ui, |ui| rows(app, ui));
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

fn rows(app: &mut App, ui: &mut Ui) {
    let is = |ui: &Ui, of: &str| ui.data(|d| d.get_temp::<bool>(state(of))).unwrap_or(false);
    let turn = |ui: &Ui, of: &str| {
        let on = is(ui, of);
        ui.data_mut(|d| d.insert_temp(state(of), !on));
    };
    let edit = is(ui, "edit");
    if edit {
        ui.add_space(4.0);
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 0)).show(ui, |ui| {
            widgets::note(ui, tr!("settings-automix-menu-desc"), theme::regular(12.0), theme::text_dim());
        });
        ui.add_space(4.0);
        entries(app, ui);
    } else {
        let mut on = app.crossfade && app.automix;
        if p::switch_row(ui, icon::DISC_3, &mut on, tr!("settings-automix"), app.mix_out_words().as_deref()).changed() {
            (app.automix, app.crossfade) = (on, on);
            app.set_crossfade();
        }
        let shown = app.automix_menu.clone();
        ui.add_enabled_ui(on, |ui| {
            for item in Item::ALL.into_iter().filter(|i| *i != Item::More && shown.has(*i)) {
                row(app, ui, item);
            }
            let rest: Vec<Item> = Item::ALL.into_iter().filter(|i| *i != Item::More && !shown.has(*i) && i.applies(app)).collect();
            if shown.has(Item::More) && !rest.is_empty() {
                widgets::menu_divider(ui);
                let open = is(ui, "more");
                let (name, mark) = if open { (tr!("player-less"), icon::CHEVRON_UP) } else { (tr!("player-more"), icon::CHEVRON_DOWN) };
                if p::option_row_marked(ui, name, Some(mark), false).clicked() {
                    turn(ui, "more");
                }
                if open {
                    for item in rest {
                        row(app, ui, item);
                    }
                }
            }
        });
    }
    widgets::menu_divider(ui);
    // Of its own height: the layout alone would take all the menu could have.
    let foot = egui::vec2(ui.available_width(), 32.0);
    ui.allocate_ui_with_layout(foot, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if widgets::icon_button(ui, icon::SETTINGS, 16.0, tr!("ui-mix-settings"), false).clicked() {
            app.open_automix_settings();
            ui.close();
        }
        let name = if edit { tr!("ui-done") } else { tr!("ui-mix-customize") };
        if widgets::icon_button(ui, if edit { icon::CHECK } else { icon::LIST_CHECKS }, 16.0, name, edit).clicked() {
            turn(ui, "edit");
        }
    });
}

fn row(app: &mut App, ui: &mut Ui, item: Item) {
    if !item.applies(app) {
        return;
    }
    let mut changed = false;
    let mut slider = |ui: &mut Ui, name: &str, v: &mut u32, (least, most, home): (u32, u32, u32), unit: &str| {
        let mut f = *v as f32;
        tempo_slider(ui, name, &format!("{v} {unit}"), &mut f, (least as f32, most as f32, 1.0), least as f32, Some(home as f32));
        changed |= f as u32 != *v;
        *v = f as u32;
    };
    match item {
        Item::Whole => {
            ui.add_enabled_ui(app.current().is_some(), |ui| {
                if p::switch_row(ui, item.icon(), &mut app.play_whole, tr!("ui-mix-whole"), None).changed() {
                    app.sync_parts();
                }
            });
        }
        Item::Modes => {
            ui.add_space(4.0);
            // Either, or both at once.
            let modes = [(tr!("settings-automix-short"), app.automix_short), (tr!("settings-automix-drops"), app.automix_drops)];
            let mut picked = None;
            card_chips(ui, &[0, 1], |i: usize| modes[i], |i| picked = Some(i));
            match picked {
                Some(0) => app.automix_short = !app.automix_short,
                Some(_) => app.automix_drops = !app.automix_drops,
                None => {}
            }
            changed = picked.is_some();
            ui.add_space(8.0);
        }
        Item::Length => {
            if app.automix_short {
                slider(ui, tr!("settings-automix-short-length"), &mut app.automix_short_secs, (super::SHORT_LEAST, super::SHORT_MOST, super::SHORT_SECS), "s");
            }
            slider(ui, tr!("settings-automix-length"), &mut app.automix_secs, (super::AUTOMIX_LEAST, super::AUTOMIX_MAX, super::AUTOMIX_SECS), "s");
        }
        Item::Tempo => slider(ui, tr!("settings-automix-tempo"), &mut app.automix_tempo, (1, super::AUTOMIX_TEMPO_MAX, super::AUTOMIX_TEMPO), "%"),
        Item::Where => p::choice_row(ui, item.icon(), tr!("settings-automix-where"), p::mix_where_name(app.automix_where), |ui| {
            for place in MixWhere::ALL {
                if p::option_row(ui, p::mix_where_name(place), place == app.automix_where).clicked() {
                    app.automix_where = place;
                    changed = true;
                }
            }
        }),
        Item::Cuts => {
            p::switch_row(ui, item.icon(), &mut app.automix_cuts, tr!("settings-automix-cuts"), None);
        }
        Item::Picks => {
            p::switch_row(ui, item.icon(), &mut app.automix_picks, tr!("settings-automix-picks"), None);
        }
        Item::OnlyPart => {
            p::switch_row(ui, item.icon(), &mut app.automix_only_part, tr!("settings-automix-only-part"), None);
        }
        Item::Look => p::choice_row(ui, item.icon(), tr!("settings-automix-look"), p::mix_look_name(app.automix_look), |ui| {
            for look in MixLook::ALL {
                if p::option_row(ui, p::mix_look_name(look), look == app.automix_look).clicked() {
                    app.automix_look = look;
                }
            }
        }),
        Item::Now => {
            ui.add_enabled_ui(app.can_mix_now(), |ui| {
                if !app.can_mix_now() {
                    ui.multiply_opacity(0.4);
                }
                if p::option_row_marked(ui, tr!("ui-mix-now"), Some(item.icon()), false).clicked() {
                    ui.close();
                    app.actions.push(Action::MixNow);
                }
            });
        }
        Item::More => {}
    }
    if changed {
        app.set_crossfade();
        app.sync_parts();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menus_entries_are_kept_in_their_order() {
        let mut shown = Shown::default();
        assert_eq!(Shown::read(&shown.save()), shown);
        shown.set(Item::Tempo, true);
        shown.set(Item::Whole, false);
        assert_eq!(shown.save(), "modes,length,tempo,now,more");
        for item in Item::ALL {
            shown.set(item, false);
        }
        // None at all is kept too, rather than back to the usual ones.
        assert_eq!(shown.save(), "-");
        assert_eq!(Shown::read("-"), shown);
        assert_eq!(Shown::read("now,nonsense,modes").save(), "modes,now");
    }
}
