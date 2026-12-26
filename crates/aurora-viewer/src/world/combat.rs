//! Optional combat HUD data from Combat2 relays and simulator stats.
//! Relay interoperability and queue thresholds follow Soapstorm's
//! fscombathitmarker.cpp, fsfloaterkillfeed.cpp and fsrezqueue.cpp.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::settings::Rgba;
use aurora_net::{ChatMessage, ChatSourceType, ChatType, RegionHandle};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const LOG_ID: Uuid = uuid::uuid!("45e0fcfa-2268-4490-a51c-3e51bdfe80d1");
const STALE_STATS: Duration = Duration::from_secs(6);
const PENDING_DOWNLOADS: u32 = 19;
const PENDING_UPLOADS: u32 = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub hitmarkers: bool,
    pub damage_reports: bool,
    pub kill_feed: bool,
    pub rez_queue: bool,
    pub feed_position: [f32; 2],
    pub feed_right: bool,
    pub feed_scale: f32,
    pub feed_opacity: f32,
    pub feed_duration: f32,
    pub feed_entries: u32,
    pub feed_icons: bool,
    pub feed_damage: bool,
    pub feed_names: bool,
    pub damage_icons: bool,
    pub hud_scale: f32,
    pub hud_opacity: f32,
    pub hit_duration: f32,
    pub damage_duration: f32,
    pub active_targeting: bool,
    pub targeting_mouselook_only: bool,
    pub targeting_hatch_depth: f32,
    pub targeting_fade_depth: f32,
    pub targeting_intensity: f32,
    pub targeting_avatar_color: Rgba,
    pub targeting_grid_color: Rgba,
    pub targeting_show_grid: bool,
    pub targeting_follow_identity: bool,
    pub targeting_match_grid: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hitmarkers: false,
            damage_reports: false,
            kill_feed: false,
            rez_queue: false,
            feed_position: [0.015, 0.08],
            feed_right: false,
            feed_scale: 1.0,
            feed_opacity: 0.75,
            feed_duration: 10.0,
            feed_entries: 5,
            feed_icons: true,
            feed_damage: true,
            feed_names: true,
            damage_icons: true,
            hud_scale: 1.0,
            hud_opacity: 1.0,
            hit_duration: 0.28,
            damage_duration: 1.5,
            active_targeting: false,
            targeting_mouselook_only: true,
            targeting_hatch_depth: 1.0,
            targeting_fade_depth: 4.0,
            targeting_intensity: 1.0,
            targeting_avatar_color: [56, 231, 211, 255],
            targeting_grid_color: [255, 145, 40, 255],
            targeting_show_grid: false,
            targeting_follow_identity: false,
            targeting_match_grid: false,
        }
    }
}

impl Settings {
    /// The two hatch stages have a positive interval even for old or
    /// manually edited preference files.
    pub fn targeting_depths(&self) -> (f32, f32) {
        let hatch = if self.targeting_hatch_depth.is_finite() {
            self.targeting_hatch_depth.clamp(0.1, 19.9)
        } else {
            1.0
        };
        let fade = if self.targeting_fade_depth.is_finite() {
            self.targeting_fade_depth
        } else {
            4.0
        };
        (hatch, fade.clamp(hatch + 0.1, 20.0))
    }

    pub(super) fn bridge_mask(&self) -> u8 {
        u8::from(self.hitmarkers || self.damage_reports) | (u8::from(self.kill_feed) << 1)
    }
}

pub fn demo_settings() -> Option<&'static Settings> {
    static SETTINGS: std::sync::OnceLock<Option<Settings>> = std::sync::OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            std::env::var_os("AURORA_DEMO_COMBAT_FEEDBACK").map(|_| Settings {
                hitmarkers: true,
                damage_reports: true,
                kill_feed: true,
                rez_queue: true,
                ..Default::default()
            })
        })
        .as_ref()
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum EventKind {
    Damage,
    Death,
}

#[derive(Deserialize)]
struct Event {
    event: EventKind,
    target: Uuid,
    owner: Option<Uuid>,
    source: Option<Uuid>,
    damage: Option<f32>,
    #[serde(rename = "type")]
    damage_type: Option<i32>,
    agent: Option<u8>,
}

pub struct Hit {
    pub at: Instant,
    pub damage: f32,
    pub kill: bool,
    pub target: Uuid,
    pub damage_type: Option<i32>,
}

pub struct Kill {
    pub at: Instant,
    pub killer: Uuid,
    pub victim: Uuid,
    pub damage_type: Option<i32>,
    pub damage: Option<f32>,
}

pub enum QueueStatus {
    Waiting(Duration),
    Cleared,
}

#[derive(Default)]
pub struct State {
    pub settings: Settings,
    pub hit: Option<Hit>,
    pub kills: VecDeque<Kill>,
    region: Option<RegionHandle>,
    queue_start: Option<Instant>,
    queue_update: Option<Instant>,
    queue_was_blocking: bool,
    queue_cleared: Option<Instant>,
}

impl State {
    pub fn demo_frame(&mut self, frame: u64, agent: Uuid, now: Instant) {
        let target = crate::demo::DEMO_LOUP;
        if frame == 620 || frame == 640 {
            self.event(
                Event {
                    event: if frame == 640 { EventKind::Death } else { EventKind::Damage },
                    target,
                    owner: Some(agent),
                    source: None,
                    damage: Some(28.0),
                    damage_type: Some(0),
                    agent: Some(1),
                },
                agent,
                now,
            );
        }
        if let Some(region) = self.region {
            if frame == 610 || frame == 640 {
                self.sim_stats(region, &[(PENDING_DOWNLOADS, 1.0), (PENDING_UPLOADS, 0.0)], now);
            } else if frame == 675 {
                self.sim_stats(region, &[(PENDING_DOWNLOADS, 0.0), (PENDING_UPLOADS, 0.0)], now);
            }
        }
    }

    pub fn follow(&mut self, settings: &Settings, region: Option<RegionHandle>) {
        if self.region != region {
            *self = Self { region, ..Self::default() };
        }
        self.settings = settings.clone();
        if !settings.hitmarkers && !settings.damage_reports {
            self.hit = None;
        }
        if !settings.kill_feed {
            self.kills.clear();
        }
        if !settings.rez_queue {
            self.queue_start = None;
            self.queue_update = None;
            self.queue_was_blocking = false;
            self.queue_cleared = None;
        }
    }

    /// Return true for recognized private relay traffic, including malformed
    /// packets from that relay, so it does not appear in nearby chat.
    pub fn chat(&mut self, chat: &ChatMessage, me: Uuid, owned_attachment: bool, now: Instant) -> bool {
        if self.region.is_none() || self.region != chat.region {
            return false;
        }
        if chat.source_type == ChatSourceType::System && chat.source_id == LOG_ID {
            self.batch(&chat.message, me, now);
            return true;
        }
        if chat.source_type != ChatSourceType::Object || chat.chat_type != ChatType::OwnerSay || chat.owner_id != me {
            return false;
        }
        let (payload, death_only) = if let Some(payload) = chat.message.strip_prefix("ACCB|") {
            (payload, false)
        } else if let Some(payload) = chat.message.strip_prefix("SSKF|") {
            (payload, true)
        } else {
            return false;
        };
        if !owned_attachment {
            // Hide the old diagnostic relay's owner-only chatter even when its
            // attachment update has not arrived. Only trusted roots supply HUD data.
            return !death_only;
        }
        if !death_only && payload.starts_with('[') {
            self.batch(payload, me, now);
        } else if let Ok(event) = serde_json::from_str::<Event>(payload)
            && (!death_only || matches!(event.event, EventKind::Death))
        {
            self.event(event, me, now);
        }
        true
    }

    pub(super) fn batch(&mut self, payload: &str, me: Uuid, now: Instant) {
        if self.settings.bridge_mask() != 0
            && let Ok(rows) = serde_json::from_str::<Vec<serde_json::Value>>(payload)
        {
            for event in rows.into_iter().filter_map(|row| serde_json::from_value(row).ok()) {
                self.event(event, me, now);
            }
        }
    }

    fn event(&mut self, event: Event, me: Uuid, now: Instant) {
        if event.target.is_nil() {
            return;
        }
        let actor = event.owner.filter(|id| !id.is_nil()).or(event.source).filter(|id| !id.is_nil());
        let kill = matches!(event.event, EventKind::Death);
        let damage = event.damage.filter(|n| n.is_finite() && *n > 0.0);
        if kill
            && self.settings.kill_feed
            && let Some(killer) = actor
        {
            if self
                .kills
                .iter()
                .any(|k| k.killer == killer && k.victim == event.target && now.saturating_duration_since(k.at) < Duration::from_secs(2))
            {
                return;
            }
            self.kills.push_front(Kill {
                at: now,
                killer,
                victim: event.target,
                damage_type: event.damage_type,
                damage,
            });
            self.kills.truncate(self.settings.feed_entries.clamp(1, 15) as usize);
        }
        if (!self.settings.hitmarkers && !self.settings.damage_reports)
            || actor != Some(me)
            || event.target == me
            || event.agent == Some(0)
            || (!kill && event.damage_type == Some(-1))
        {
            return;
        }
        if !kill && damage.is_none() {
            return;
        }
        let damage =
            if let Some(previous) = self.hit.as_ref().filter(|previous| {
                previous.target == event.target && now.saturating_duration_since(previous.at) <= Duration::from_millis(250)
            }) {
                if kill {
                    previous.damage.max(damage.unwrap_or_default())
                } else {
                    previous.damage + damage.unwrap_or_default()
                }
            } else {
                damage.unwrap_or_default()
            };
        self.hit = Some(Hit {
            at: now,
            damage,
            kill,
            target: event.target,
            damage_type: event.damage_type,
        });
    }

    pub fn sim_stats(&mut self, region: RegionHandle, values: &[(u32, f32)], now: Instant) {
        if !self.settings.rez_queue || self.region != Some(region) {
            return;
        }
        let stat = |id| values.iter().find(|(key, _)| *key == id).map(|(_, n)| *n).filter(|n| n.is_finite());
        let (Some(downloads), Some(uploads)) = (stat(PENDING_DOWNLOADS), stat(PENDING_UPLOADS)) else {
            return;
        };
        if self.queue_update.is_none_or(|at| now.saturating_duration_since(at) >= STALE_STATS) {
            self.queue_start = None;
            self.queue_was_blocking = false;
        }
        self.queue_update = Some(now);
        if downloads > 0.01 || uploads > 0.01 {
            self.queue_start.get_or_insert(now);
            self.queue_was_blocking |= downloads >= 0.9;
            self.queue_cleared = None;
        } else if self.queue_start.take().is_some() && std::mem::take(&mut self.queue_was_blocking) {
            self.queue_cleared = Some(now);
        }
    }

    pub fn queue_status(&self, now: Instant) -> Option<QueueStatus> {
        if self.queue_update.is_none_or(|at| now.saturating_duration_since(at) >= STALE_STATS) {
            return None;
        }
        if self.queue_was_blocking
            && let Some(start) = self.queue_start
        {
            return Some(QueueStatus::Waiting(now.saturating_duration_since(start)));
        }
        self.queue_cleared
            .filter(|at| now.saturating_duration_since(*at) < Duration::from_millis(700))
            .map(|_| QueueStatus::Cleared)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combat_relay_accepts_only_own_valid_outgoing_hits_and_region_deaths() {
        let me = Uuid::from_u128(10);
        let other = Uuid::from_u128(11);
        let target = Uuid::from_u128(12);
        let now = Instant::now();
        let mut state = State::default();
        state.follow(
            &Settings {
                hitmarkers: true,
                kill_feed: true,
                ..Default::default()
            },
            Some(42),
        );
        let mut chat = ChatMessage {
            source_type: ChatSourceType::Object,
            source_id: Uuid::from_u128(13),
            owner_id: me,
            chat_type: ChatType::OwnerSay,
            from_name: String::new(),
            region: Some(42),
            position: Default::default(),
            message: format!(
                r#"ACCB|[{{"event":"UNKNOWN"}},{{"event":"DAMAGE","owner":"{me}","target":"{target}","damage":0}},{{"event":"DAMAGE","owner":"{other}","target":"{target}","damage":9}}]"#
            ),
        };
        assert!(state.chat(&chat, me, false, now));
        assert!(state.hit.is_none() && state.kills.is_empty());
        assert!(state.chat(&chat, me, true, now));
        assert!(state.hit.is_none());
        chat.message = format!(
            r#"ACCB|[{{"event":"DAMAGE","owner":"{me}","target":"{target}","damage":9}},{{"event":"DEATH","owner":"{other}","target":"{target}"}}]"#
        );
        chat.region = Some(43);
        assert!(!state.chat(&chat, me, true, now));
        chat.region = Some(42);
        assert!(state.chat(&chat, me, true, now));
        assert_eq!(state.hit.as_ref().map(|hit| hit.damage), Some(9.0));
        assert_eq!(state.kills.front().map(|kill| kill.killer), Some(other));
    }

    #[test]
    fn rez_warning_clears_and_never_follows_the_avatar_into_another_region() {
        let now = Instant::now();
        let mut state = State::default();
        let settings = Settings {
            rez_queue: true,
            ..Default::default()
        };
        state.follow(&settings, Some(1));
        state.sim_stats(1, &[(PENDING_DOWNLOADS, 1.0), (PENDING_UPLOADS, 0.0)], now);
        assert!(matches!(state.queue_status(now), Some(QueueStatus::Waiting(_))));
        assert!(state.queue_status(now + STALE_STATS).is_none());
        let later = now + Duration::from_millis(30);
        state.sim_stats(1, &[(PENDING_DOWNLOADS, 0.0), (PENDING_UPLOADS, 0.0)], later);
        assert!(matches!(state.queue_status(later), Some(QueueStatus::Cleared)));
        state.follow(&settings, Some(2));
        assert!(state.queue_status(later).is_none());
    }
}
