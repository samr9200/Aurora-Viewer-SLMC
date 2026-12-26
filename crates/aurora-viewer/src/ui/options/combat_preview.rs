//! The Combat page's isolated avatar stage and local preview transport.
use crate::camera::CameraSettings;
use crate::object_stage::Frame;
use crate::settings::Settings;
use crate::theme::Palette;
use aurora_i18n::tr;
use aurora_render::preview::{
    StageCamera, Studio, TrackingPreview, View,
    combat::{Avatar, Wall},
};
use egui::{Color32, Pos2, Rect, Stroke, Vec2};
use glam::Vec3;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

const TICK: Duration = Duration::from_millis(16);
const STATIC_TICK: Duration = Duration::from_millis(250);
const LOOP: f32 = 15.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Motion {
    #[default]
    Loop,
    Idle,
    Walk,
    Run,
    Crouch,
    CrouchWalk,
}
impl Motion {
    fn state(self) -> Option<crate::ao::State> {
        use crate::ao::State;
        match self {
            Self::Loop => None,
            Self::Idle => Some(State::Standing),
            Self::Walk => Some(State::Walking),
            Self::Run => Some(State::Running),
            Self::Crouch => Some(State::Crouching),
            Self::CrouchWalk => Some(State::CrouchWalk),
        }
    }
}
struct Sample {
    depth: f32,
    distance: f32,
    loop_start: Option<f64>,
    grid_override: Option<bool>,
    grid_setting: bool,
}
impl Default for Sample {
    fn default() -> Self {
        Self {
            depth: 0.0,
            distance: 12.0,
            loop_start: None,
            grid_override: None,
            grid_setting: false,
        }
    }
}
pub(crate) struct Picture {
    pub avatar: Avatar,
    pub frame: Frame,
    pub eye: Vec3,
    pub bounds: [Vec3; 2],
    pub identity: Option<Color32>,
}

#[derive(Default)]
pub struct Preview {
    pub(crate) picture: Option<Picture>,
    pub(crate) wanted: bool,
    pub(crate) seen: bool,
    pub(crate) aiming: bool,
    pub(crate) elapsed: f32,
    last_tick: Option<Instant>,
    last_motion_update: Option<(crate::ao::State, Instant)>,
    pub(crate) static_signature: Option<u64>,
    pub(crate) paused: bool,
    pub(crate) revision: u64,
    motion: Motion,
    sample: Sample,
    pub(crate) wood: Option<u32>,
    pub(crate) wood_requested: bool,
    faction: Option<Uuid>,
}

impl Preview {
    pub(crate) fn release_wood(&mut self) {
        self.wood = None;
    }
    pub(crate) fn tick(&mut self, now: Instant, aiming: bool) -> bool {
        if self.aiming != aiming {
            self.aiming = aiming;
            self.last_tick = None;
            self.static_signature = None;
            self.elapsed = 0.0;
        }
        if aiming && self.paused && self.picture.is_some() {
            self.last_tick = Some(now);
            return false;
        }
        if let Some(last) = self.last_tick {
            let dt = now.saturating_duration_since(last);
            if dt < if aiming { TICK } else { STATIC_TICK } {
                return false;
            }
            if aiming && !self.paused && self.picture.is_some() {
                self.elapsed += dt.as_secs_f32().min(0.25);
            }
        }
        self.last_tick = Some(now);
        if aiming {
            self.revision = self.revision.wrapping_add(1);
        }
        true
    }

    pub(crate) fn reset_stage(&mut self) {
        self.picture = None;
        self.wood = None;
        self.elapsed = 0.0;
        self.last_tick = None;
        self.last_motion_update = None;
        self.static_signature = None;
    }

    pub(crate) fn motion_update_due(&mut self, now: Instant) -> bool {
        let motion = self.motion();
        if self.last_motion_update.is_some_and(|(state, at)| state == motion && now.saturating_duration_since(at) < STATIC_TICK) {
            return false;
        }
        self.last_motion_update = Some((motion, now));
        true
    }

    pub(crate) fn motion(&self) -> crate::ao::State {
        use crate::ao::State;
        let time = self.elapsed.rem_euclid(LOOP);
        if !self.aiming {
            State::Standing
        } else if let Some(state) = self.motion.state() {
            state
        } else if time < 8.5 || time >= 14.0 {
            State::Walking
        } else if (10.0..13.0).contains(&time) {
            State::Crouching
        } else {
            State::Standing
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, p: &Palette, settings: &Settings, aiming: bool) {
        ui.vertical(|ui| {
            let now = ui.input(|i| i.time);
            let depth_max = (settings.combat.targeting_depths().1 + 1.0).max(5.0);
            if !aiming {
                if self.sample.grid_setting != settings.combat.targeting_show_grid {
                    self.sample.grid_setting = settings.combat.targeting_show_grid;
                    self.sample.grid_override = None;
                }
                if let Some(start) = self.sample.loop_start {
                    let phase = ((now - start) / 8.0 * std::f64::consts::TAU) as f32;
                    self.sample.depth = depth_max * (0.5 - 0.5 * phase.cos());
                }
            }
            let width = ui.available_width().max(80.0);
            let height = (width * 0.46).clamp(340.0, 390.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
            if ui.is_rect_visible(rect) {
                self.seen = true;
                ui.ctx().request_repaint_after(if aiming || self.sample.loop_start.is_some() { TICK } else { STATIC_TICK });
                if let Some(picture) = self.picture.as_ref() {
                    if aiming {
                        aiming_picture(ui, p, rect, picture, &settings.camera, self.elapsed, self.motion);
                    } else {
                        self.tracking_picture(ui, p, rect, picture, settings);
                    }
                } else {
                    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        tr!("combat-preview-loading"),
                        egui::FontId::proportional(13.0),
                        p.muted,
                    );
                }
            }
            ui.add_space(8.0);
            if aiming {
                ui.horizontal(|ui| {
                    if crate::ui::widgets::flat_button(
                        ui,
                        p,
                        if self.paused {
                            tr!("common-play")
                        } else {
                            tr!("combat-preview-pause")
                        },
                    )
                    .clicked()
                    {
                        self.paused = !self.paused;
                    }
                    if crate::ui::widgets::flat_button(ui, p, tr!("common-reset")).clicked() {
                        self.elapsed = 0.0;
                        self.paused = false;
                    }
                    let before = self.motion;
                    egui::ComboBox::from_id_salt("combat_preview_motion")
                        .selected_text(
                            self.motion
                                .state()
                                .map_or_else(|| tr!("combat-preview-loop"), |state| state.label()),
                        )
                        .show_ui(ui, |ui| {
                            for mode in [
                                Motion::Loop,
                                Motion::Idle,
                                Motion::Walk,
                                Motion::Run,
                                Motion::Crouch,
                                Motion::CrouchWalk,
                            ] {
                                let label = mode.state().map_or_else(|| tr!("combat-preview-loop"), |state| state.label());
                                ui.selectable_value(&mut self.motion, mode, label);
                            }
                        });
                    if self.motion != before {
                        self.elapsed = 0.0;
                        self.paused = false;
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    if ui.add(
                        egui::Slider::new(&mut self.sample.depth, 0.0..=depth_max)
                            .text(tr!("combat-preview-depth"))
                            .fixed_decimals(2)
                            .suffix(" m"),
                    ).changed() {
                        self.sample.loop_start = None;
                    }
                    ui.add(
                        egui::Slider::new(&mut self.sample.distance, 5.0..=aurora_render::ACTIVE_TARGETING_RANGE)
                            .text(tr!("combat-preview-distance"))
                            .suffix(" m"),
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    let mut animate = self.sample.loop_start.is_some();
                    if ui.checkbox(&mut animate, tr!("combat-preview-depth-loop")).changed() {
                        self.sample.loop_start = animate.then_some(now);
                    }
                    let mut show_grid = self.sample.grid_override.unwrap_or(settings.combat.targeting_show_grid);
                    if ui.checkbox(&mut show_grid, tr!("combat-preview-show-grid")).changed() {
                        self.sample.grid_override = Some(show_grid);
                    }
                });
                if settings.combat.targeting_follow_identity {
                    let selected = self
                        .faction
                        .and_then(|id| settings.group_colors.rules.iter().find(|rule| rule.id == id));
                    egui::ComboBox::from_id_salt("combat_preview_identity")
                        .selected_text(selected.map_or_else(|| tr!("combat-preview-current-avatar"), |rule| rule.name.as_str()))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.faction, None, tr!("combat-preview-current-avatar"));
                            for rule in &settings.group_colors.rules {
                                ui.selectable_value(&mut self.faction, Some(rule.id), &rule.name);
                            }
                        });
                }
            }
            ui.add_space(10.0);
        });
    }

    fn tracking_picture(&self, ui: &mut egui::Ui, p: &Palette, rect: Rect, picture: &Picture, settings: &Settings) {
        let combat = &settings.combat;
        let custom = crate::ui::colors::c(combat.targeting_avatar_color);
        let avatar = if combat.targeting_follow_identity {
            self.faction
                .and_then(|id| settings.group_colors.rules.iter().find(|rule| rule.id == id))
                .map(|rule| crate::ui::colors::c(rule.color))
                .or(picture.identity)
                .unwrap_or(custom)
        } else {
            custom
        };
        let grid = if combat.targeting_match_grid {
            avatar
        } else {
            crate::ui::colors::c(combat.targeting_grid_color)
        };
        let half = (rect.width() - 6.0) * 0.5;
        let first = Rect::from_min_size(rect.min, Vec2::new(half, rect.height()));
        let second = Rect::from_min_max(Pos2::new(first.right() + 6.0, rect.top()), rect.max);
        target_picture(
            ui,
            p,
            first,
            picture,
            combat,
            avatar,
            grid,
            None,
            0.0,
            self.sample.distance,
            false,
            "exposed",
        );
        {
            let covered = wall_part(picture.frame, picture.bounds, self.wood);
            target_picture(
                ui,
                p,
                second,
                picture,
                combat,
                avatar,
                grid,
                Some(covered),
                self.sample.depth,
                self.sample.distance,
                self.sample.grid_override.unwrap_or(combat.targeting_show_grid),
                "cover",
            );
            if self.wood.is_none() {
                ui.painter().text(
                    second.right_bottom() - Vec2::splat(7.0),
                    egui::Align2::RIGHT_BOTTOM,
                    tr!("combat-preview-wood-loading"),
                    egui::FontId::proportional(11.0),
                    p.muted,
                );
            }
        }
    }
}

fn eased(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn aiming_picture(ui: &mut egui::Ui, p: &Palette, rect: Rect, picture: &Picture, settings: &CameraSettings, time: f32, motion: Motion) {
    let total = time;
    let loops = (time / LOOP).floor();
    let time = time.rem_euclid(LOOP);
    let yaw = if time < 2.0 {
        0.0
    } else if time < 4.0 {
        -0.65 * eased((time - 2.0) / 2.0)
    } else if time < 5.0 {
        -0.65
    } else if time < 7.0 {
        -0.65 + 1.3 * eased((time - 5.0) / 2.0)
    } else if time < 8.0 {
        0.65
    } else if time < 9.5 {
        0.65 * (1.0 - eased((time - 8.0) / 1.5))
    } else {
        0.0
    };
    let yaw: f32 = if motion == Motion::Loop { yaw } else { 0.0 };
    let forward = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
    let right = forward.cross(Vec3::Z);
    let radius = picture.frame.radius.max(0.01);
    let anchor = (picture.eye - picture.frame.center) / radius;
    let eye = anchor + (right * settings.shoulder_side - forward * settings.shoulder_back + Vec3::Z * settings.shoulder_height) / radius;
    let blend_ms = (settings.ads_transition_ms / 1000.0).max(0.001);
    let ads = if settings.combat_ads {
        ((time - 10.0) / blend_ms).clamp(0.0, 1.0) * ((13.0 + blend_ms - time) / blend_ms).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fov = settings.fov + (settings.ads_fov_degrees.to_radians() - settings.fov) * ads;
    let travel = match motion {
        Motion::Loop => (loops * 9.5 + time.min(8.5) + (time - 14.0).max(0.0)) * 1.2,
        Motion::Walk => total * 1.2,
        Motion::Run => total * 2.8,
        Motion::CrouchWalk => total * 0.55,
        _ => 0.0,
    } / radius;
    let view = View {
        yaw: yaw + std::f32::consts::PI,
        compact: true,
        background: p.field.to_normalized_gamma_f32(),
        studio: Some(Studio {
            floor: Some(picture.frame.floor()),
        }),
        camera_override: Some(StageCamera {
            eye,
            target: anchor + forward * 30.0 / radius,
            fov_y: fov,
            floor_travel: Some(travel),
        }),
        ..View::default()
    };
    let id = ui.make_persistent_id("combat_aim_preview");
    aurora_render::preview::combat::paint(ui, id, picture.avatar.clone(), view, rect, None);
    let center = rect.center();
    let stroke = Stroke::new(1.0, p.ink.gamma_multiply(0.85));
    ui.painter()
        .line_segment([center - Vec2::new(5.0, 0.0), center + Vec2::new(5.0, 0.0)], stroke);
    ui.painter()
        .line_segment([center - Vec2::new(0.0, 5.0), center + Vec2::new(0.0, 5.0)], stroke);
}

/// A wide, ordinary textured box in the same normalized stage as the avatar.
/// A small ordinary plywood wall in the normalized preview. Its top stays
/// at the screen-space body midpoint even as the perspective changes.
fn wall_part(frame: Frame, bounds: [Vec3; 2], wood: Option<u32>) -> Wall {
    let scale = frame.radius.max(0.01);
    let half = (2.0 / scale).max(1.4);
    let low = frame.floor();
    let midpoint = (bounds[0] + bounds[1]) * 0.5;
    let high = midpoint.z.max(low + 0.2);
    let front = bounds[1].x.max(midpoint.x + 0.35) + 0.15;
    Wall {
        min: Vec3::new(front - 0.12 / scale, midpoint.y - half, low),
        max: Vec3::new(front, midpoint.y + half, high),
        texture: wood,
    }
}

#[allow(clippy::too_many_arguments)]
fn target_picture(
    ui: &mut egui::Ui,
    p: &Palette,
    rect: Rect,
    picture: &Picture,
    combat: &crate::world::combat::Settings,
    avatar: Color32,
    grid: Color32,
    covered: Option<Wall>,
    depth: f32,
    distance: f32,
    show_grid: bool,
    key: &str,
) {
    let center = (picture.bounds[0] + picture.bounds[1]) * 0.5;
    let eye = center + Vec3::new(3.85, -1.35, 0.65);
    let linear = |color: Color32| {
        let [r, g, b, _] = color.to_srgba_unmultiplied();
        egui::Rgba::from(Color32::from_rgb(r, g, b)).to_array()
    };
    let (hatch_depth, fade_depth) = combat.targeting_depths();
    let view = View {
        compact: false,
        background: p.field.to_normalized_gamma_f32(),
        studio: Some(Studio {
            floor: Some(picture.frame.floor()),
        }),
        camera_override: Some(StageCamera {
            eye,
            target: center,
            fov_y: 0.75,
            floor_travel: None,
        }),
        tracking: Some(TrackingPreview {
            avatar_bounds: picture.bounds,
            obstacle_part: covered.map(|_| 0),
            obstacle_center: covered.map_or(Vec3::ZERO, |wall| {
                Vec3::new(wall.max.x, (wall.min.y + wall.max.y) * 0.5, (wall.min.z + wall.max.z) * 0.5)
            }),
            meters_per_unit: picture.frame.radius,
            thickness: depth,
            distance,
            hatch_depth,
            fade_depth,
            intensity: combat.targeting_intensity,
            avatar_color: linear(avatar),
            grid_color: linear(grid),
            show_grid,
        }),
        ..View::default()
    };
    let id = ui.make_persistent_id(("combat_target_preview", key));
    aurora_render::preview::combat::paint(ui, id, picture.avatar.clone(), view, rect, covered);
    let label = if covered.is_none() {
        tr!("combat-preview-clear").to_owned()
    } else {
        format!("{depth:.1} m / {distance:.0} m")
    };
    ui.painter().text(
        rect.left_top() + Vec2::new(8.0, 7.0),
        egui::Align2::LEFT_TOP,
        label,
        egui::FontId::proportional(12.0),
        p.ink,
    );
}

/// Exercise the same faction/relation precedence as the live displays using
/// one sample identity. No fabricated objects or simulator requests.
pub(crate) fn faction_preview(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &Settings,
    selected: &mut Option<Uuid>,
    relation: &mut u8,
    preview: &mut Preview,
) -> Option<crate::ui::combat_feedback::InlineFeed> {
    use crate::ui::{colors, nameplate::Role};
    let rules = &s.group_colors.rules;
    if !selected.is_some_and(|id| rules.iter().any(|rule| rule.id == id)) {
        *selected = rules.first().map(|rule| rule.id);
    }
    ui.vertical(|ui| {
        ui.horizontal_wrapped(|ui| {
            let label = selected
                .and_then(|id| rules.iter().find(|rule| rule.id == id))
                .map_or_else(|| tr!("combat-preview-neutral"), |rule| rule.name.as_str());
            egui::ComboBox::from_id_salt("combat_faction_example")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for rule in rules {
                        ui.selectable_value(selected, Some(rule.id), &rule.name);
                    }
                });
            let roles = [
                tr!("combat-preview-neutral"),
                tr!("common-friends"),
                tr!("ui-options-ignored"),
                "Linden Lab",
            ];
            *relation = (*relation).min(3);
            egui::ComboBox::from_id_salt("combat_relation_example")
                .selected_text(roles[*relation as usize])
                .show_ui(ui, |ui| {
                    for (i, label) in roles.into_iter().enumerate() {
                        ui.selectable_value(relation, i as u8, label);
                    }
                });
        });
        let chosen = selected.and_then(|id| rules.iter().find(|rule| rule.id == id));
        let faction = chosen.filter(|_| s.group_colors.enabled).map(|rule| rule.color);
        let k = &s.colors;
        let role = match *relation {
            1 => Role::Friend,
            2 => Role::Blocked,
            3 => Role::Linden,
            _ => Role::Resident,
        };
        let has_relation = *relation != 0;
        let wins = |has_relation| faction.filter(|_| colors::faction_wins(s.group_colors.relation_priority, has_relation));
        let plate = wins(has_relation && k.relation_names).map_or_else(|| role.name_color(p, k), colors::text);
        let map = wins(has_relation).map(colors::c).unwrap_or_else(|| {
            colors::c(match *relation {
                1 => k.map_friend,
                2 => k.map_muted,
                3 => k.map_linden,
                _ => k.map_other,
            })
        });
        let chat = wins(has_relation).map(colors::text).unwrap_or_else(|| {
            colors::text(match *relation {
                1 => k.chat_friends,
                2 => k.chat_muted,
                3 => k.chat_linden,
                _ => k.chat_others,
            })
        });
        let track = if s.combat.targeting_follow_identity {
            wins(has_relation).map(colors::c).unwrap_or_else(|| {
                colors::c(match *relation {
                    1 => k.tag_friend,
                    2 => k.tag_muted,
                    3 => k.tag_linden,
                    _ => s.combat.targeting_avatar_color,
                })
            })
        } else {
            colors::c(s.combat.targeting_avatar_color)
        };
        let feed = if s.combat.feed_names { plate } else { p.ink };
        let name = tr!("contact-visual-sample-name");
        let faction_name = chosen.map(|rule| rule.name.as_str());
        let mut appearance = crate::world::contact_sets::Appearance::default();
        if let Some(color) = wins(has_relation && k.relation_names).or_else(|| role.relation_color(k)) {
            crate::ui::nameplate::tint_identity(&mut appearance, color);
        }
        ui.add_space(6.0);
        let width = ui.available_width().max(80.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, (width * 0.52).clamp(340.0, 420.0)), egui::Sense::hover());
        ui.add_space(10.0);
        if !ui.is_rect_visible(rect) {
            return None;
        }
        preview.seen = true;
        ui.ctx().request_repaint_after(STATIC_TICK);
        let mut anchor = Pos2::new(rect.center().x, rect.top() + 95.0);
        if let Some(picture) = preview.picture.as_ref() {
            let center = (picture.bounds[0] + picture.bounds[1]) * 0.5;
            let camera = StageCamera {
                eye: center + Vec3::new(4.5, -1.5, 0.65),
                target: center + Vec3::Z * 0.10,
                fov_y: 0.75,
                floor_travel: None,
            };
            let grid = if s.combat.targeting_match_grid { track } else { colors::c(s.combat.targeting_grid_color) };
            let linear = |color: Color32| egui::Rgba::from(color).to_array();
            let (hatch_depth, fade_depth) = s.combat.targeting_depths();
            let view = View {
                compact: false,
                background: p.field.to_normalized_gamma_f32(),
                studio: Some(Studio { floor: Some(picture.frame.floor()) }),
                camera_override: Some(camera),
                tracking: s.combat.active_targeting.then_some(TrackingPreview {
                    avatar_bounds: picture.bounds,
                    obstacle_part: None,
                    obstacle_center: Vec3::ZERO,
                    meters_per_unit: picture.frame.radius,
                    thickness: 0.0,
                    distance: 12.0,
                    hatch_depth,
                    fade_depth,
                    intensity: s.combat.targeting_intensity,
                    avatar_color: linear(track),
                    grid_color: linear(grid),
                    show_grid: s.combat.targeting_show_grid,
                }),
                ..View::default()
            };
            let vp = glam::camera::rh::proj::directx::perspective(
                camera.fov_y, rect.width() / rect.height(), 0.01, 100.0,
            ) * glam::camera::rh::view::look_at_mat4(camera.eye, camera.target, Vec3::Z);
            let head = Vec3::new(center.x, center.y, picture.bounds[1].z + 0.05);
            let clip = vp * head.extend(1.0);
            if clip.w > 0.0 {
                let ndc = clip.truncate() / clip.w;
                anchor = Pos2::new(
                    rect.center().x + ndc.x * rect.width() * 0.5,
                    (rect.center().y - ndc.y * rect.height() * 0.5).max(rect.top() + 67.0),
                );
            }
            let id = ui.make_persistent_id("combat_faction_scene");
            aurora_render::preview::combat::paint(ui, id, picture.avatar.clone(), view, rect, None);
        } else {
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, tr!("combat-preview-loading"), egui::FontId::proportional(13.0), p.muted);
        }
        let mut overlay = ui.new_child(egui::UiBuilder::new().id_salt("combat_faction_overlay").max_rect(rect));
        overlay.set_clip_rect(rect.intersect(ui.clip_rect()));
        crate::ui::nameplate::paint_preview_identity(
            &overlay, p, Arc::new(appearance), name, faction_name, role,
            s.plates_friend_tint, false, anchor,
        );

        let map_size = 90.0_f32.min(rect.width() * 0.22);
        let map_rect = Rect::from_min_size(
            rect.right_top() + Vec2::new(-map_size - 10.0, 10.0),
            Vec2::splat(map_size),
        );
        let painter = overlay.painter();
        painter.rect_filled(map_rect, 5.0, p.field.gamma_multiply(0.92));
        for fraction in [0.25, 0.5, 0.75] {
            let x = map_rect.left() + map_size * fraction;
            let y = map_rect.top() + map_size * fraction;
            let stroke = Stroke::new(1.0, p.muted.gamma_multiply(0.18));
            painter.line_segment([Pos2::new(x, map_rect.top()), Pos2::new(x, map_rect.bottom())], stroke);
            painter.line_segment([Pos2::new(map_rect.left(), y), Pos2::new(map_rect.right(), y)], stroke);
        }
        crate::ui::minimap::draw_avatar(painter, map_rect.center(), 4.0, map, Some(0.0));
        let name_tint = if !has_relation && faction.is_none() { colors::text(k.sender_avatar) } else { chat };
        let chat_rect = Rect::from_min_size(
            rect.left_bottom() + Vec2::new(10.0, -76.0),
            Vec2::new((rect.width() * 0.48).min(330.0), 66.0),
        );
        let mut chat_ui = overlay.new_child(
            egui::UiBuilder::new().id_salt("combat_faction_chat").max_rect(chat_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        chat_ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        crate::ui::chat::console::identity_preview(&mut chat_ui, p, name, name_tint, chat);
        Some(crate::ui::combat_feedback::InlineFeed {
            painter: overlay.painter().clone(),
            rect: Rect::from_min_size(rect.left_top() + Vec2::splat(10.0), Vec2::new(rect.width() * 0.38, (40.0 * s.combat.feed_scale).max(55.0))),
            name: name.to_owned(),
            tint: feed,
        })
    })
    .inner
}
