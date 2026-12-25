//! Local faction colors from public attachment groups and profile group IDs.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use aurora_net::{
    NetCommand, RegionHandle,
    bridge::{
        Endpoint,
        query::{Query, Reply},
    },
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::World;
use crate::settings::Rgba;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub relation_priority: bool,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub id: Uuid,
    pub name: String,
    pub color: Rgba,
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: Uuid,
    pub name: String,
}

#[derive(Default)]
pub struct State {
    settings: Settings,
    by_group: HashMap<Uuid, (usize, Rgba)>,
    next_request: Option<std::time::Instant>,
    nearby: Vec<(Group, usize)>,
    active_region: Option<RegionHandle>,
    active_token: Option<Uuid>,
    active: HashMap<Uuid, ActiveGroup>,
    pending: Option<ActiveRequest>,
}

struct ActiveGroup {
    title: String,
    group: Option<Uuid>,
    checked: Instant,
}

struct ActiveRequest {
    id: Uuid,
    region: RegionHandle,
    targets: Vec<(Uuid, String)>,
}

const ACTIVE_REFRESH: Duration = Duration::from_secs(15);
const ACTIVE_EXPIRES: Duration = Duration::from_secs(45);

impl State {
    pub fn configured(&self) -> &Settings {
        &self.settings
    }
    pub fn relation_priority(&self) -> bool {
        self.settings.relation_priority
    }

    pub fn scan_due(&mut self, now: std::time::Instant) -> bool {
        if self.next_request.is_some_and(|next| now < next) {
            return false;
        }
        self.next_request = Some(now + std::time::Duration::from_secs(2));
        true
    }

    pub fn nearby(&self) -> &[(Group, usize)] {
        &self.nearby
    }
    pub fn follow(&mut self, settings: &Settings) {
        if &self.settings == settings {
            return;
        }
        self.settings = settings.clone();
        self.by_group.clear();
        if settings.enabled {
            for (priority, rule) in settings.rules.iter().enumerate() {
                for group in &rule.groups {
                    if !group.id.is_nil() {
                        self.by_group.entry(group.id).or_insert((priority, rule.color));
                    }
                }
            }
        }
    }

    pub fn color(&self, world: &World, id: &Uuid) -> Option<Rgba> {
        if self.by_group.is_empty() || !world.rlva_can_name(*id) || !world.social.avatar_names.shows(super::names::NameScope::World, id) {
            return None;
        }
        if *id == world.agent_id {
            if !world.groups.active.is_nil() {
                return self.by_group.get(&world.groups.active).map(|(_, color)| *color);
            }
            return world
                .groups
                .groups
                .iter()
                .filter_map(|g| self.by_group.get(&g.id))
                .min_by_key(|(priority, _)| *priority)
                .map(|(_, color)| *color);
        }
        if let Some(group) = self.active_group(world, id) {
            return self.by_group.get(&group).map(|(_, color)| *color);
        }
        world
            .profiles
            .get(id)?
            .groups
            .iter()
            .filter_map(|g| self.by_group.get(&g.id))
            .min_by_key(|(priority, _)| *priority)
            .map(|(_, color)| *color)
    }

    fn active_group(&self, world: &World, id: &Uuid) -> Option<Uuid> {
        if self.active_region != world.main_region {
            return None;
        }
        let entry = self.active.get(id)?;
        if entry.checked.elapsed() > ACTIVE_EXPIRES {
            return None;
        }
        let object = world.objects.index_of_uuid(id).and_then(|index| world.objects.get(index))?;
        if Some(object.key.region) != world.main_region || object.group_title_ref()? != entry.title {
            return None;
        }
        entry.group
    }
}

/// Query the same-region avatars with visible titles through the authenticated
/// Aurora bridge. One bounded request at a time, with refresh on title change.
pub fn request_active(world: &mut World, endpoint: Option<Endpoint>, now: Instant) -> Option<NetCommand> {
    let token = endpoint.as_ref().map(|endpoint| endpoint.token);
    let state = &mut world.group_colors;
    if state.active_region != world.main_region || state.active_token != token {
        state.active_region = world.main_region;
        state.active_token = token;
        state.active.clear();
        state.pending = None;
    }
    let endpoint = endpoint?;
    let region = world.main_region?;
    if world.group_colors.pending.is_some() {
        return None;
    }
    world.group_colors.active.retain(|id, _| world.objects.index_of_uuid(id).is_some());
    let mut candidates: Vec<_> = world
        .objects
        .avatars()
        .filter(|(_, object)| object.full_id != world.agent_id && object.key.region == region)
        .filter_map(|(_, object)| {
            let id = object.full_id;
            if !world.rlva_can_name(id) || !world.social.avatar_names.shows(super::names::NameScope::World, &id) {
                return None;
            }
            let title = object.group_title_ref()?;
            let old = world.group_colors.active.get(&id).filter(|entry| entry.title == title);
            if old.is_some_and(|entry| now.saturating_duration_since(entry.checked) < ACTIVE_REFRESH) {
                return None;
            }
            Some((id, title.to_owned(), old.map(|entry| entry.checked)))
        })
        .collect();
    candidates.sort_by_key(|(_, _, checked)| *checked);
    let targets: Vec<_> = candidates.into_iter().take(8).map(|(id, title, _)| (id, title)).collect();
    if targets.is_empty() {
        return None;
    }
    let request = Uuid::new_v4();
    let query = Query::ActiveGroups(targets.iter().map(|(id, _)| *id).collect());
    world.group_colors.pending = Some(ActiveRequest {
        id: request,
        region,
        targets,
    });
    Some(NetCommand::BridgeQuery { request, endpoint, query })
}

pub fn receive_active(world: &mut World, request: Uuid, result: &Result<Reply, String>, now: Instant) -> bool {
    if !world.group_colors.pending.as_ref().is_some_and(|pending| pending.id == request) {
        return false;
    }
    let pending = world.group_colors.pending.take().expect("matching active group request");
    if Some(pending.region) != world.main_region {
        return true;
    }
    if let Ok(Reply::ActiveGroups(groups)) = result {
        let groups: HashMap<_, _> = groups.iter().copied().collect();
        for (avatar, title) in pending.targets {
            let group = groups.get(&avatar).copied().filter(|id| !id.is_nil());
            world.group_colors.active.insert(
                avatar,
                ActiveGroup {
                    title,
                    group,
                    checked: now,
                },
            );
        }
    }
    true
}

/// Use only public group lists already returned by the simulator. Request a
/// bounded number of missing nearby profiles per tick through the normal queue.
pub fn request_nearby(world: &mut World, picker_open: bool) {
    let ids: Vec<_> = world
        .objects
        .avatars()
        .map(|(_, object)| object.full_id)
        .filter(|id| *id != world.agent_id && world.rlva_can_name(*id))
        .filter(|id| world.social.avatar_names.shows(super::names::NameScope::World, id))
        .filter(|id| {
            world.group_colors.active_group(world, id).is_none()
                && !world
                    .group_colors
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.targets.iter().any(|(avatar, _)| avatar == id))
        })
        .filter(|id| world.profiles.get(id).is_none() && !world.profiles.requested_or_pending(id))
        .take(8)
        .collect();
    for id in ids {
        world.want_profile(id);
    }
    if picker_open {
        let active: Vec<_> = world
            .objects
            .avatars()
            .filter(|(_, object)| {
                world.rlva_can_name(object.full_id) && world.social.avatar_names.shows(super::names::NameScope::World, &object.full_id)
            })
            .filter_map(|(_, object)| world.group_colors.active_group(world, &object.full_id))
            .collect();
        for group in active {
            world.land.group_name(&group, &world.groups.groups);
        }
        world.group_colors.nearby = collect_nearby(world);
    }
}

fn collect_nearby(world: &World) -> Vec<(Group, usize)> {
    let mut groups = HashMap::<Uuid, (Group, usize)>::new();
    for (_, avatar) in world.objects.avatars() {
        if avatar.full_id == world.agent_id
            || !world.rlva_can_name(avatar.full_id)
            || !world.social.avatar_names.shows(super::names::NameScope::World, &avatar.full_id)
        {
            continue;
        }
        if let Some(id) = world.group_colors.active_group(world, &avatar.full_id) {
            let name = world
                .land
                .group_names
                .get(&id)
                .or_else(|| world.groups.groups.iter().find(|group| group.id == id).map(|group| &group.name))
                .or_else(|| {
                    world
                        .group_colors
                        .settings
                        .rules
                        .iter()
                        .flat_map(|rule| &rule.groups)
                        .find(|group| group.id == id)
                        .map(|group| &group.name)
                })
                .or_else(|| {
                    world
                        .profiles
                        .get(&avatar.full_id)
                        .and_then(|profile| profile.groups.iter().find(|group| group.id == id).map(|group| &group.name))
                });
            if let Some(name) = name {
                groups.entry(id).or_insert_with(|| (Group { id, name: name.clone() }, 0)).1 += 1;
            }
        } else if let Some(profile) = world.profiles.get(&avatar.full_id) {
            for group in &profile.groups {
                let entry = groups.entry(group.id).or_insert_with(|| {
                    (
                        Group {
                            id: group.id,
                            name: group.name.clone(),
                        },
                        0,
                    )
                });
                entry.1 += 1;
            }
        }
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.0.name.cmp(&b.0.name))
            .then_with(|| a.0.id.cmp(&b.0.id))
    });
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_public_active_group_observation_colors_an_avatar_without_profile_membership() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let avatar = crate::demo::DEMO_LOUP;
        let index = world.objects.index_of_uuid(&avatar).expect("demo avatar");
        world.objects.get_mut(index).expect("demo object").set_group_title(Some("Legio"));
        let group = Uuid::from_u128(20);
        let color = [12, 40, 180, 255];
        world.group_colors.follow(&Settings {
            enabled: true,
            relation_priority: false,
            rules: vec![Rule {
                id: Uuid::from_u128(30),
                name: "New Rome".into(),
                color,
                groups: vec![Group {
                    id: group,
                    name: "Legio".into(),
                }],
            }],
        });
        assert_eq!(world.group_colors.color(&world, &avatar), None);
        let now = Instant::now();
        let endpoint = Endpoint {
            url: "https://sim.example.invalid/cap/test".into(),
            token: Uuid::from_u128(31),
        };
        let Some(NetCommand::BridgeQuery {
            request,
            query: Query::ActiveGroups(ids),
            ..
        }) = request_active(&mut world, Some(endpoint), now)
        else {
            panic!("expected active group lookup");
        };
        assert!(ids.contains(&avatar));
        assert!(receive_active(
            &mut world,
            request,
            &Ok(Reply::ActiveGroups(vec![(avatar, group)])),
            now
        ));
        assert_eq!(world.group_colors.color(&world, &avatar), Some(color));
        world
            .objects
            .get_mut(index)
            .expect("demo object")
            .set_group_title(Some("Other title"));
        assert_eq!(world.group_colors.color(&world, &avatar), None);
    }

    #[test]
    fn group_colors_use_public_group_ids_and_manual_marks_take_priority() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let avatar = Uuid::from_u128(10);
        let group = Uuid::from_u128(20);
        let color = [12, 40, 180, 255];
        let mut settings = Settings {
            enabled: true,
            relation_priority: false,
            rules: vec![Rule {
                id: Uuid::from_u128(30),
                name: "Faction".into(),
                color,
                groups: vec![Group {
                    id: group,
                    name: "Original name".into(),
                }],
            }],
        };
        world.group_colors.follow(&settings);
        assert_eq!(world.group_colors.color(&world, &avatar), None);
        world.profiles.merge_groups(
            avatar,
            vec![aurora_net::profile::ProfileGroup {
                id: group,
                name: "Renamed".into(),
                insignia: Uuid::nil(),
            }],
        );
        assert_eq!(world.group_colors.color(&world, &avatar), Some(color));
        assert_eq!(crate::ui::colors::avatar_override(&world, &avatar, ""), Some(color));
        world.avatar_marks.set(&[avatar], [250, 100, 10]);
        assert_eq!(crate::ui::colors::avatar_override(&world, &avatar, ""), Some([250, 100, 10, 255]));
        settings.enabled = false;
        world.group_colors.follow(&settings);
        assert_eq!(world.group_colors.color(&world, &avatar), None);
    }
}
