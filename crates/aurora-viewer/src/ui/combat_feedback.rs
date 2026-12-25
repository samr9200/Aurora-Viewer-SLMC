use std::time::{Duration, Instant};

use super::{colors, emoji::Emoji};
use crate::theme::Palette;
use crate::world::{
    World,
    combat::{QueueStatus, Settings},
};
use egui::{Align2, Color32, FontId, Stroke, pos2, vec2};

/// Soapstorm's built-in symbols, including the community Combat2 types.
fn damage_icon(kind: Option<i32>) -> String {
    match kind {
        Some(-1 | 0) => "💥",
        Some(1) => "🧪",
        Some(2) => "🔨",
        Some(3) => "❄️",
        Some(4) => "⚡️",
        Some(5) => "🔥",
        Some(6) => "☄️",
        Some(7) => "💀",
        Some(8) => "🗡",
        Some(9) => "☣️",
        Some(10) => "🔮",
        Some(11) => "✨",
        Some(12) => "🔪",
        Some(13) => "🔊",
        Some(14) => "🎭",
        Some(100) => "💉",
        Some(101) => "🔧",
        Some(102) => "💣",
        Some(103) => "🤜🤛",
        Some(104) => "💥🛡️",
        Some(105) => "🌬️",
        Some(106) => "💪",
        Some(kind) => return format!("type {kind}"),
        None => "",
    }
    .to_owned()
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ctx: &egui::Context,
    palette: &Palette,
    world: &World,
    emoji: &mut Emoji,
    now: Instant,
    aim: bool,
    preview: bool,
    settings: &mut Settings,
) -> bool {
    let state = &world.combat;
    let screen = ctx.content_rect();
    let center = screen.center();
    let scale = settings.hud_scale.clamp(0.65, 2.0);
    let opacity = settings.hud_opacity.clamp(0.15, 1.0);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("combat-feedback")));
    if aim && let Some(hit) = &state.hit {
        let age = now.saturating_duration_since(hit.at).as_secs_f32();
        let hit_duration = settings.hit_duration.clamp(0.1, 1.0);
        let damage_duration = settings.damage_duration.clamp(0.5, 5.0);
        let name = world.avatar_name(&hit.target).unwrap_or_default();
        let target_color = colors::combat_name(world, &hit.target, &name, palette);
        if settings.hitmarkers && age < hit_duration {
            let color = if hit.kill { palette.danger } else { target_color };
            let stroke = Stroke::new(1.6 * scale, color.gamma_multiply(opacity * (1.0 - age / hit_duration)));
            for (x, y) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                let direction = vec2(x, y) * scale;
                painter.line_segment([center + direction * 8.0, center + direction * 13.0], stroke);
            }
            ctx.request_repaint();
        }
        if settings.damage_reports && age < damage_duration && hit.damage > 0.0 {
            let icon = if settings.damage_icons {
                damage_icon(hit.damage_type)
            } else {
                String::new()
            };
            let text = format!("{} −{:.1}", icon, hit.damage);
            let size = 15.0 * scale;
            let alpha = opacity * ((damage_duration - age) * 2.5).min(1.0);
            let color = target_color.gamma_multiply(alpha);
            let line = painter.layout_no_wrap(text, FontId::proportional(size), color);
            let pos = center + vec2(-line.size().x / 2.0, -26.0 * scale - age * 8.0 - line.size().y);
            let bounds = egui::Rect::from_min_size(pos, line.size()).expand2(vec2(6.0, 3.0) * scale);
            painter.rect_filled(
                bounds,
                ctx.style_of(ctx.theme()).visuals.window_corner_radius,
                palette.bar.gamma_multiply(alpha * 0.7),
            );
            emoji.paint_galley(&painter, pos, line, size, color, alpha);
            ctx.request_repaint();
        }
    }
    if settings.rez_queue
        && let Some(status) = state.queue_status(now)
    {
        let text = match status {
            QueueStatus::Waiting(elapsed) => aurora_i18n::tr!("combat-rez-busy", seconds = elapsed.as_secs()),
            QueueStatus::Cleared => aurora_i18n::tr!("combat-rez-clear").to_owned(),
        };
        painter.text(
            center + vec2(0.0, 44.0 * scale),
            Align2::CENTER_TOP,
            text,
            FontId::proportional(14.0 * scale),
            palette.ink.gamma_multiply(opacity),
        );
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    if !preview && (!settings.kill_feed || (world.rlva.enabled() && world.rlva.has("shownames"))) {
        super::layout::park(ctx, egui::Id::unique(FEED_ID), true);
        return false;
    }
    feed(ctx, palette, world, emoji, now, preview, settings)
}

struct FeedRow {
    killer: String,
    victim: String,
    killer_color: Color32,
    victim_color: Color32,
    damage_type: Option<i32>,
    damage: Option<f32>,
    alpha: f32,
}

pub(crate) const FEED_ID: &str = "combat-feed";

pub(crate) struct InlineFeed {
    pub painter: egui::Painter,
    pub rect: egui::Rect,
    pub name: String,
    pub tint: Color32,
}

fn sample_rows(p: &Palette, settings: &Settings, factions: &crate::world::group_colors::Settings, time: f64) -> Vec<FeedRow> {
    let limit = settings.feed_entries.clamp(1, 15) as usize;
    let duration = settings.feed_duration.clamp(2.0, 30.0);
    let step = duration / limit as f32;
    let phase = (time as f32).rem_euclid(step);
    let first = factions
        .rules
        .first()
        .filter(|_| factions.enabled)
        .map_or(p.violet_light, |rule| colors::text(rule.color));
    let second = factions
        .rules
        .get(1)
        .filter(|_| factions.enabled)
        .map_or(p.teal, |rule| colors::text(rule.color));
    let actors = [("Corvexos", first), ("Wolf", second), ("Orion", p.ink)];
    let events = [
        (0, 1, 8, 45.0),
        (1, 2, 102, 85.0),
        (2, 0, 12, 25.0),
        (0, 2, 3, 18.0),
        (1, 0, 7, 63.0),
    ];
    let sequence = (time / step as f64).floor() as usize;
    (0..limit)
        .map(|i| {
            let (killer, victim, kind, damage) = events[(sequence + events.len() - i % events.len()) % events.len()];
            FeedRow {
                killer: actors[killer].0.into(),
                victim: actors[victim].0.into(),
                killer_color: actors[killer].1,
                victim_color: actors[victim].1,
                damage_type: Some(kind),
                damage: Some(damage),
                alpha: (duration - phase - i as f32 * step).clamp(0.0, 1.0),
            }
        })
        .collect()
}

type FeedLine = (Vec<(std::sync::Arc<egui::Galley>, Color32)>, f32, f32, f32);
struct FeedLayout {
    lines: Vec<FeedLine>,
    size: f32,
    gap: f32,
    padding: egui::Vec2,
    bounds: egui::Vec2,
}

fn layout_feed(painter: &egui::Painter, p: &Palette, settings: &Settings, rows: &[FeedRow]) -> FeedLayout {
    let scale = settings.feed_scale.clamp(0.65, 2.0);
    let size = 15.0 * scale;
    let gap = 5.0 * scale;
    let padding = vec2(9.0, 6.0) * scale;
    let lines: Vec<FeedLine> = rows
        .iter()
        .map(|row| {
            let text_color = |color: Color32| if settings.feed_names { color } else { p.ink };
            let mut parts = vec![(row.killer.clone(), text_color(row.killer_color))];
            if settings.feed_icons {
                let icon = damage_icon(row.damage_type);
                if !icon.is_empty() {
                    parts.push((icon, p.ink));
                }
            }
            if settings.feed_damage
                && let Some(amount) = row.damage
            {
                let amount = format!("{amount:.1}");
                parts.push((format!("−{}", amount.strip_suffix(".0").unwrap_or(&amount)), p.ink));
            }
            parts.push((row.victim.clone(), text_color(row.victim_color)));
            if settings.feed_icons {
                parts.push(("💀".into(), p.ink));
            }
            let layouts: Vec<_> = parts
                .into_iter()
                .map(|(text, color)| {
                    (
                        painter.layout_no_wrap(text, FontId::proportional(size), color.gamma_multiply(row.alpha)),
                        color.gamma_multiply(row.alpha),
                    )
                })
                .collect();
            let width = layouts.iter().map(|(g, _)| g.size().x).sum::<f32>() + gap * layouts.len().saturating_sub(1) as f32;
            let height = layouts.iter().map(|(g, _)| g.size().y).fold(0.0, f32::max);
            (layouts, width, height, row.alpha)
        })
        .collect();
    let width = lines.iter().map(|(_, w, _, _)| *w + padding.x * 2.0).fold(0.0, f32::max);
    let height = lines.iter().map(|(_, _, h, _)| *h + padding.y * 2.0 + gap).sum::<f32>();
    FeedLayout {
        lines,
        size,
        gap,
        padding,
        bounds: vec2(width, height),
    }
}

fn paint_feed(
    painter: &egui::Painter,
    p: &Palette,
    emoji: &mut Emoji,
    settings: &Settings,
    layout: &FeedLayout,
    rect: egui::Rect,
    radius: egui::CornerRadius,
) {
    let opacity = settings.feed_opacity.clamp(0.0, 1.0);
    let mut y = rect.top();
    for (layouts, w, h, alpha) in &layout.lines {
        let card_width = w + layout.padding.x * 2.0;
        let x = if settings.feed_right {
            rect.right() - card_width
        } else {
            rect.left()
        };
        let card = egui::Rect::from_min_size(pos2(x, y), vec2(card_width, h + layout.padding.y * 2.0));
        let bg = Color32::from_rgba_unmultiplied(p.bar.r(), p.bar.g(), p.bar.b(), (255.0 * opacity * alpha) as u8);
        painter.rect_filled(card, radius, bg);
        let mut cursor = card.min + layout.padding;
        for (galley, color) in layouts {
            let width = galley.size().x;
            emoji.paint_galley(painter, cursor, galley.clone(), layout.size, *color, *alpha);
            cursor.x += width + layout.gap;
        }
        y += card.height() + layout.gap;
    }
}

pub(crate) fn inline_preview(
    ctx: &egui::Context,
    p: &Palette,
    emoji: &mut Emoji,
    placement: InlineFeed,
    settings: &crate::settings::Settings,
) {
    let rows = [FeedRow {
        killer: placement.name,
        victim: "Nova".into(),
        killer_color: placement.tint,
        victim_color: p.ink,
        damage_type: Some(8),
        damage: Some(45.0),
        alpha: 1.0,
    }];
    let painter = placement.painter.with_clip_rect(placement.rect);
    let layout = layout_feed(&painter, p, &settings.combat, &rows);
    let pos = if settings.combat.feed_right {
        pos2(placement.rect.right() - layout.bounds.x, placement.rect.top())
    } else {
        placement.rect.min
    };
    paint_feed(
        &painter,
        p,
        emoji,
        &settings.combat,
        &layout,
        egui::Rect::from_min_size(pos, layout.bounds),
        ctx.global_style().visuals.window_corner_radius,
    );
}

fn feed(ctx: &egui::Context, p: &Palette, world: &World, emoji: &mut Emoji, now: Instant, preview: bool, settings: &mut Settings) -> bool {
    let duration = settings.feed_duration.clamp(2.0, 30.0);
    let limit = settings.feed_entries.clamp(1, 15) as usize;
    let rows: Vec<_> = if preview {
        sample_rows(p, settings, world.group_colors.configured(), ctx.input(|i| i.time))
    } else {
        world
            .combat
            .kills
            .iter()
            .take(limit)
            .filter_map(|kill| {
                let age = now.saturating_duration_since(kill.at).as_secs_f32();
                if age >= duration || !world.rlva_can_name(kill.killer) || !world.rlva_can_name(kill.victim) {
                    return None;
                }
                let name = |id| {
                    world
                        .avatar_name(id)
                        .unwrap_or_else(|| aurora_i18n::tr!("app-mouselook-unknown-avatar").to_owned())
                };
                let killer = name(&kill.killer);
                let victim = name(&kill.victim);
                ctx.request_repaint_after(if age < duration - 1.0 {
                    Duration::from_secs_f32(duration - age - 1.0)
                } else {
                    Duration::ZERO
                });
                Some(FeedRow {
                    killer_color: colors::combat_name(world, &kill.killer, &killer, p),
                    victim_color: colors::combat_name(world, &kill.victim, &victim, p),
                    killer,
                    victim,
                    damage_type: kill.damage_type,
                    damage: kill.damage,
                    alpha: (duration - age).min(1.0),
                })
            })
            .collect()
    };
    let id = egui::Id::unique(FEED_ID);
    if rows.is_empty() {
        super::layout::park(ctx, id, true);
        return false;
    }
    super::layout::park(ctx, id, false);
    let screen = super::layout::move_area(ctx);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, id));
    let layout = layout_feed(&painter, p, settings, &rows);
    let scale = settings.feed_scale.clamp(0.65, 2.0);
    let header = if preview { 48.0 * scale } else { 0.0 };
    let width = layout.bounds.x.max(if preview { 230.0 * scale } else { 0.0 });
    let bounds = vec2(width, layout.bounds.y + header);
    let available = (screen.size() - bounds).max(vec2(0.0, 0.0));
    let at = screen.min + available * vec2(settings.feed_position[0].clamp(0.0, 1.0), settings.feed_position[1].clamp(0.0, 1.0));
    let slot = super::layout::slot(ctx, id).content_size(ctx, bounds);
    let mut area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fade_in(false)
        .movable(preview)
        .interactable(preview)
        .default_pos(at)
        .constrain_to(slot.limits.unwrap_or(screen));
    if let Some(pos) = slot.pos {
        area = area.current_pos(pos);
    }
    let shown = area.show(ctx, |ui| {
        let (rect, response) = ui.allocate_exact_size(bounds, egui::Sense::hover());
        let painter = ui.painter();
        let radius = ui.visuals().window_corner_radius;
        if preview {
            let title = egui::Rect::from_min_size(rect.min, vec2(width, header));
            painter.rect_filled(title, radius, p.bar);
            painter.text(
                title.min + vec2(8.0, 6.0) * scale,
                Align2::LEFT_TOP,
                aurora_i18n::tr!("combat-feed-preview"),
                FontId::proportional(layout.size),
                p.ink,
            );
            painter.text(
                title.min + vec2(8.0, 24.0) * scale,
                Align2::LEFT_TOP,
                aurora_i18n::tr!("combat-feed-snap-tip"),
                FontId::proportional(12.0 * scale),
                p.muted,
            );
        }
        let rows_rect = egui::Rect::from_min_size(rect.min + vec2(0.0, header), vec2(width, layout.bounds.y));
        paint_feed(painter, p, emoji, settings, &layout, rows_rect, radius);
        response
    });
    let rect = shown.response.rect;
    slot.shown(ctx, rect, false);
    if preview {
        ctx.request_repaint_after(Duration::from_millis(100));
        let offset = (rect.min - screen.min).max(vec2(0.0, 0.0)).min(available);
        let pos = [
            if available.x > 0.0 { offset.x / available.x } else { 0.0 },
            if available.y > 0.0 { offset.y / available.y } else { 0.0 },
        ];
        let moved = shown.response.dragged() || shown.response.drag_stopped();
        if moved {
            settings.feed_position = pos;
        }
        return shown.response.drag_stopped();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect};
    use std::sync::Arc;

    #[test]
    fn combat_feed_preview_moves_and_commits_its_viewport_relative_position() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut emoji = Emoji::load();
        let mut settings = Settings::default();
        let original = settings.feed_position;
        let now = Instant::now();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
        let mut frame = 0;
        let mut draw = |events: Vec<Event>, settings: &mut Settings| {
            frame += 1;
            let mut committed = false;
            let output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(screen),
                    time: Some(f64::from(frame) / 60.0),
                    events,
                    ..Default::default()
                },
                |_| committed = feed(&ctx, &p, &world, &mut emoji, now, true, settings),
            );
            crate::ui::login::test_output(output);
            committed
        };
        for _ in 0..3 {
            draw(Vec::new(), &mut settings);
        }
        let start = egui::AreaState::load(&ctx, egui::Id::unique("combat-feed"))
            .expect("preview area")
            .rect()
            .center();
        let end = start + vec2(120.0, 80.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        draw(vec![Event::PointerMoved(start), button(start, true)], &mut settings);
        draw(vec![Event::PointerMoved(end)], &mut settings);
        assert!(draw(vec![button(end, false)], &mut settings));
        assert!(settings.feed_position[0] > original[0]);
        assert!(settings.feed_position[1] > original[1]);
    }
}
