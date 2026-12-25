use super::Cx;
use crate::ui::options::cx::field;
use aurora_i18n::tr;

pub fn page(cx: &mut Cx) {
    cx.group(tr!("combat-feedback"), |cx| {
        cx.toggle(tr!("combat-hitmarkers"), tr!("combat-bridge-tip"), &field!(combat.hitmarkers));
        cx.toggle(
            tr!("combat-damage-reports"),
            tr!("combat-bridge-tip"),
            &field!(combat.damage_reports),
        );
        cx.toggle(tr!("combat-kill-feed"), tr!("combat-bridge-tip"), &field!(combat.kill_feed));
        cx.toggle(tr!("combat-rez-queue"), tr!("combat-rez-queue-tip"), &field!(combat.rez_queue));
        cx.slider(tr!("combat-hud-scale"), "", &field!(combat.hud_scale), 0.65..=2.0, "×");
        cx.slider(tr!("combat-hud-opacity"), "", &field!(combat.hud_opacity), 0.15..=1.0, "");
        cx.slider(tr!("combat-hit-duration"), "", &field!(combat.hit_duration), 0.1..=1.0, " s");
        cx.slider(tr!("combat-damage-duration"), "", &field!(combat.damage_duration), 0.5..=5.0, " s");
        cx.toggle(tr!("combat-damage-icons"), "", &field!(combat.damage_icons));
    });
    cx.group(tr!("combat-feed-appearance"), |cx| {
        cx.note(tr!("combat-feed-preview-tip"));
        let p = cx.p;
        cx.row(tr!("combat-feed-position"), "", &field!(combat.feed_position), |ui, s| {
            if crate::ui::widgets::flat_button(ui, &p, tr!("common-reset")).clicked() {
                s.combat.feed_position = crate::world::combat::Settings::default().feed_position;
                true
            } else {
                false
            }
        });
        cx.slider(tr!("combat-feed-scale"), "", &field!(combat.feed_scale), 0.65..=2.0, "×");
        cx.slider(tr!("combat-feed-opacity"), "", &field!(combat.feed_opacity), 0.0..=1.0, "");
        cx.slider_whole(tr!("combat-feed-duration"), "", &field!(combat.feed_duration), 2.0..=30.0, " s");
        cx.slider(tr!("combat-feed-entries"), "", &field!(combat.feed_entries), 1..=15, "");
        cx.toggle(tr!("combat-feed-right"), "", &field!(combat.feed_right));
        cx.toggle(tr!("combat-feed-icons"), "", &field!(combat.feed_icons));
        cx.toggle(tr!("combat-feed-damage"), "", &field!(combat.feed_damage));
        cx.toggle(tr!("combat-feed-names"), "", &field!(combat.feed_names));
    });
    cx.group(tr!("common-mouselook"), |cx| {
        cx.toggle(
            tr!("ui-options-camera-combat"),
            tr!("ui-options-camera-combat-tip"),
            &field!(camera.mouselook_combat),
        );
        cx.subs(!cx.s.camera.mouselook_combat, |cx| {
            cx.toggle(
                tr!("ui-options-crosshair-target-color"),
                tr!("ui-options-crosshair-target-color-tip"),
                &field!(crosshair.target_color),
            );
            cx.toggle(
                tr!("ui-options-camera-combat-markers"),
                tr!("ui-options-camera-combat-markers-tip"),
                &field!(camera.mouselook_iff),
            );
            cx.subs(!cx.s.camera.mouselook_iff, |cx| {
                cx.slider(
                    tr!("ui-options-camera-combat-range"),
                    "",
                    &field!(camera.mouselook_iff_range),
                    0.0..=500.0,
                    " m",
                );
            });
        });
    });
    cx.group(tr!("combat-camera"), |cx| {
        cx.toggle(tr!("combat-shoulder"), tr!("combat-shoulder-tip"), &field!(camera.combat_shoulder));
        cx.subs(!cx.s.camera.combat_shoulder, |cx| {
            cx.slider(tr!("combat-shoulder-side"), "", &field!(camera.shoulder_side), -1.5..=1.5, " m");
            cx.slider(tr!("combat-shoulder-distance"), "", &field!(camera.shoulder_back), 0.5..=4.0, " m");
            cx.slider(tr!("combat-shoulder-height"), "", &field!(camera.shoulder_height), -0.5..=1.0, " m");
        });
        cx.toggle(tr!("combat-ads"), tr!("combat-ads-tip"), &field!(camera.combat_ads));
        cx.subs(!cx.s.camera.combat_ads, |cx| {
            cx.slider_whole(tr!("combat-ads-fov"), "", &field!(camera.ads_fov_degrees), 10.0..=100.0, "°");
            cx.slider(tr!("combat-ads-sensitivity"), "", &field!(camera.ads_sensitivity), 0.05..=2.0, "×");
            cx.slider_whole(
                tr!("combat-ads-transition"),
                "",
                &field!(camera.ads_transition_ms),
                0.0..=800.0,
                " ms",
            );
        });
    });
}
