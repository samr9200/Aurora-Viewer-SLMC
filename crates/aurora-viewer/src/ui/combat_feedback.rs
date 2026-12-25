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

fn feed(ctx: &egui::Context, p: &Palette, world: &World, emoji: &mut Emoji, now: Instant, preview: bool, settings: &mut Settings) -> bool {
    let duration = settings.feed_duration.clamp(2.0, 30.0);
    let limit = settings.feed_entries.clamp(1, 15) as usize;
    let rows: Vec<_> = if preview {
        let example_color = |name| match name {
            "Corvexos" => p.violet_light,
            "Wolf" => p.teal,
            _ => p.ink,
        };
        [
            ("Corvexos", "Wolf", 8, 45.0),
            ("Wolf", "Orion", 102, 85.0),
            ("Orion", "Corvexos", 12, 25.0),
        ]
        .into_iter()
        .take(limit)
        .map(|(killer, victim, kind, amount)| FeedRow {
            killer: killer.into(),
            victim: victim.into(),
            killer_color: example_color(killer),
            victim_color: example_color(victim),
            damage_type: Some(kind),
            damage: Some(amount),
            alpha: 1.0,
        })
        .collect()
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
    if rows.is_empty() {
        return false;
    }
    let screen = ctx.content_rect();
    let scale = settings.feed_scale.clamp(0.65, 2.0);
    let size = 15.0 * scale;
    let gap = 5.0 * scale;
    let padding = vec2(9.0, 6.0) * scale;
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("combat-feed-layout")));
    let lines: Vec<_> = rows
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
    let width = lines
        .iter()
        .map(|(_, w, _, _)| *w + padding.x * 2.0)
        .fold(if preview { 230.0 * scale } else { 0.0 }, f32::max);
    let header = if preview { 60.0 * scale } else { 0.0 };
    let height = header + lines.iter().map(|(_, _, h, _)| *h + padding.y * 2.0 + gap).sum::<f32>();
    let bounds = vec2(width, height);
    let available = (screen.size() - bounds).max(vec2(0.0, 0.0));
    let mut at = screen.min + available * vec2(settings.feed_position[0].clamp(0.0, 1.0), settings.feed_position[1].clamp(0.0, 1.0));
    let area = egui::Area::new(egui::Id::unique("combat-feed"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .interactable(preview)
        .movable(false)
        .show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(bounds, if preview { egui::Sense::drag() } else { egui::Sense::hover() });
            let painter = ui.painter();
            let radius = ui.visuals().window_corner_radius;
            let opacity = settings.feed_opacity.clamp(0.0, 1.0);
            let bg = |alpha: f32| Color32::from_rgba_unmultiplied(p.bar.r(), p.bar.g(), p.bar.b(), (255.0 * opacity * alpha) as u8);
            let mut y = rect.top();
            if preview {
                painter.rect_filled(egui::Rect::from_min_size(rect.min, vec2(width, height)), radius, bg(1.0));
                for (i, text) in [
                    aurora_i18n::tr!("combat-feed-title"),
                    aurora_i18n::tr!("combat-feed-preview"),
                    aurora_i18n::tr!("combat-feed-drag"),
                ]
                .into_iter()
                .enumerate()
                {
                    painter.text(
                        rect.min + vec2(padding.x, (5.0 + i as f32 * 16.0) * scale),
                        Align2::LEFT_TOP,
                        text,
                        FontId::proportional(if i == 0 { size } else { 12.0 * scale }),
                        if i == 0 { p.ink } else { p.muted },
                    );
                }
                y += header;
            }
            for (layouts, w, h, alpha) in lines {
                let card_width = w + padding.x * 2.0;
                let x = if settings.feed_right {
                    rect.right() - card_width
                } else {
                    rect.left()
                };
                let card = egui::Rect::from_min_size(pos2(x, y), vec2(card_width, h + padding.y * 2.0));
                if !preview {
                    painter.rect_filled(card, radius, bg(alpha));
                }
                let mut cursor = card.min + padding;
                for (galley, color) in layouts {
                    let width = galley.size().x;
                    emoji.paint_galley(painter, cursor, galley, size, color, alpha);
                    cursor.x += width + gap;
                }
                y += card.height() + gap;
            }
            response
        });
    if preview && area.inner.dragged() {
        at += ctx.input(|i| i.pointer.delta());
        let offset = (at - screen.min).max(vec2(0.0, 0.0)).min(available);
        settings.feed_position = [
            if available.x > 0.0 { offset.x / available.x } else { 0.0 },
            if available.y > 0.0 { offset.y / available.y } else { 0.0 },
        ];
    }
    preview && area.inner.drag_stopped()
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
