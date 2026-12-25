use super::OptionsUi;
use crate::settings::Settings;
use crate::theme::Palette;
use crate::ui::{
    scroll_area::ScrollArea,
    widgets::{self, ActionKind, Floater},
};
use crate::world::{
    World,
    group_colors::Group,
    search::{Key, Request, Tab},
};
use aurora_i18n::tr;
use std::borrow::Cow;

/// Select actual group IDs using the viewer's existing simulator directory.
pub fn show(ctx: &egui::Context, p: &Palette, state: &mut OptionsUi, settings: &mut Settings, world: &mut World) -> bool {
    let Some(rule_id) = state.group_color_picker else { return false };
    if !settings.group_colors.rules.iter().any(|rule| rule.id == rule_id) {
        state.group_color_picker = None;
        return false;
    }
    let mut open = true;
    let mut selected = None;
    let size = egui::vec2(360.0, 380.0);
    if std::mem::take(&mut state.group_color_picker_raise) {
        ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("group-color-picker")));
    }
    let mut floater = Floater::new(
        "group-color-picker",
        tr!("group-colors-picker"),
        ctx.content_rect().center() - size * 0.5,
        size,
    );
    floater.min_size = egui::vec2(300.0, 260.0);
    floater.steady_size = true;
    let height = egui::AreaState::load(ctx, egui::Id::unique("group-color-picker"))
        .and_then(|state| state.size)
        .map_or(size.y, |size| size.y)
        .min(ctx.content_rect().height() - 80.0);
    let mut cancel = false;
    floater.show(ctx, p, &mut open, |ui| {
        if widgets::wrapping_tabs(
            ui,
            p,
            &mut state.group_color_tab,
            &[
                (tr!("group-colors-my"), true),
                (tr!("group-colors-nearby"), true),
                (tr!("group-colors-search"), true),
            ],
        ) {
            state.group_color_selection = None;
        }
        let mut rows: Cow<'_, [(Group, usize)]> = Cow::Owned(Vec::new());
        if state.group_color_tab == 0 {
            rows.to_mut().extend(world.groups.groups.iter().map(|group| {
                (
                    Group {
                        id: group.id,
                        name: group.name.clone(),
                    },
                    0,
                )
            }));
        } else if state.group_color_tab == 1 {
            ui.label(tr!("group-colors-nearby-help"));
            if !(world.rlva.enabled() && world.rlva.has("shownames")) {
                rows = Cow::Borrowed(world.group_colors.nearby());
            }
        } else {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 86.0).max(100.0);
                let input = widgets::clearable_search_box(ui, p, &mut state.group_color_search, tr!("group-colors-search"), width);
                if widgets::flat_button(ui, p, tr!("group-colors-search")).clicked()
                    || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    state.group_color_selection = None;
                    let access = world.agent_access();
                    world.search.find(
                        Request::Groups {
                            text: state.group_color_search.clone(),
                            maturity: 42,
                        },
                        access,
                        std::time::Instant::now(),
                    );
                    state.group_color_query = world.search.list(Tab::Groups).map(|list| list.query_id);
                }
            });
            if let Some(list) = world
                .search
                .list(Tab::Groups)
                .filter(|list| Some(list.query_id) == state.group_color_query)
            {
                rows.to_mut().extend(list.rows.iter().filter_map(|row| match row.key {
                    Key::Id(id) => Some((
                        Group {
                            id,
                            name: row.name.clone(),
                        },
                        0,
                    )),
                    _ => None,
                }));
                if rows.is_empty() {
                    ui.label(if list.status == crate::world::search::Status::Searching {
                        tr!("group-colors-searching")
                    } else {
                        tr!("group-colors-empty")
                    });
                }
                let (back, next) = (list.has_back(), list.has_next);
                let mut turn = None;
                ui.horizontal(|ui| {
                    if widgets::action_button_if(ui, p, "arrow-left", "", ActionKind::Flat, egui::vec2(26.0, 26.0), back).clicked() {
                        turn = Some(false);
                    }
                    ui.label(list.page().to_string());
                    if widgets::action_button_if(ui, p, "arrow-right", "", ActionKind::Flat, egui::vec2(26.0, 26.0), next).clicked() {
                        turn = Some(true);
                    }
                });
                if let Some(forward) = turn {
                    state.group_color_selection = None;
                    world.search.turn_page(Tab::Groups, forward);
                    state.group_color_query = world.search.list(Tab::Groups).map(|list| list.query_id);
                }
            }
        }
        // A new floater's first layout can offer the viewport's remaining
        // height. Bound the list to the actual window so Add and Cancel
        // stay visible even before egui has measured the floater.
        let reserved = if state.group_color_tab == 0 { 120.0 } else { 185.0 };
        let visible = (ctx.content_rect().bottom() - ui.available_rect_before_wrap().top() - 56.0).max(60.0);
        let list_height = (ui.available_height() - 56.0)
            .clamp(60.0, (height - reserved).max(60.0))
            .min(visible);
        egui::Frame::new()
            .fill(p.field)
            .corner_radius(ui.visuals().window_corner_radius)
            .inner_margin(egui::Margin::same(4))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("group-color-results")
                    .max_height(list_height)
                    .min_scrolled_height(list_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if rows.is_empty() && state.group_color_tab != 2 {
                            ui.label(tr!("group-colors-empty"));
                        }
                        for (group, count) in rows.iter() {
                            if group.id.is_nil() {
                                continue;
                            }
                            let label = if *count > 0 {
                                format!("{} ({count})", group.name)
                            } else {
                                group.name.clone()
                            };
                            let assigned = settings
                                .group_colors
                                .rules
                                .iter()
                                .find(|rule| rule.groups.iter().any(|g| g.id == group.id));
                            let enabled = assigned.is_none_or(|rule| rule.id != rule_id);
                            let response = ui
                                .add_enabled_ui(enabled, |ui| {
                                    ui.selectable_label(state.group_color_selection == Some(group.id), label)
                                })
                                .inner;
                            if response.clicked() {
                                state.group_color_selection = Some(group.id);
                            }
                            if response.double_clicked() {
                                selected = Some(group.clone());
                            }
                            if let Some(rule) = assigned {
                                response.on_hover_text(&rule.name);
                            }
                        }
                    });
            });
        let candidate = rows
            .iter()
            .find(|(g, _)| Some(g.id) == state.group_color_selection)
            .filter(|(g, _)| {
                !settings
                    .group_colors
                    .rules
                    .iter()
                    .any(|rule| rule.id == rule_id && rule.groups.iter().any(|assigned| assigned.id == g.id))
            })
            .map(|(g, _)| g.clone());
        ui.horizontal(|ui| {
            if widgets::action_button_if(
                ui,
                p,
                "check",
                tr!("group-colors-add"),
                ActionKind::Primary,
                egui::vec2(0.0, 28.0),
                candidate.is_some(),
            )
            .clicked()
            {
                selected = candidate;
            }
            if widgets::flat_button(ui, p, tr!("common-cancel")).clicked() {
                cancel = true;
            }
        });
    });
    if let Some(group) = selected {
        for rule in &mut settings.group_colors.rules {
            rule.groups.retain(|g| g.id != group.id);
            if rule.id == rule_id {
                rule.groups.push(group.clone());
            }
        }
        state.group_color_picker = None;
        state.group_color_selection = None;
        return true;
    }
    if !open || cancel {
        state.group_color_picker = None;
        state.group_color_selection = None;
    }
    false
}
