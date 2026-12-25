//! A bounded, opportunistic cache of simulator physics shape types for active targeting.
use super::World;
use super::objects::{ObjKey, Object, ObjectStore};
use aurora_llsd::Llsd;
use aurora_net::RegionHandle;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

const SCAN_INTERVAL: Duration = Duration::from_millis(750);
const REFRESH_INTERVAL: Duration = Duration::from_secs(90);
const RETRY_INTERVAL: Duration = Duration::from_secs(15);
const BATCH_SIZE: usize = 24;

/// The request describes an instance, including its link and mesh identity.
/// Ignore replies for objects replaced, relinked or moved to another region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instance {
    pub id: Uuid,
    pub key: ObjKey,
    parent: u32,
    parent_region: RegionHandle,
    mesh: Option<Uuid>,
}

impl Instance {
    fn of(object: &Object) -> Self {
        Self {
            id: object.full_id,
            key: object.key,
            parent: object.parent_id,
            parent_region: object.parent_region,
            mesh: object.volume.sculpt.filter(|s| s.is_mesh()).map(|s| s.texture),
        }
    }
}

struct Entry {
    instance: Instance,
    shape: Option<u8>,
    next_request: Instant,
    pending: Option<Instant>,
}

#[derive(Debug, Clone, Copy)]
pub struct Request {
    pub instance: Instance,
    issued: Instant,
}

#[derive(Default)]
pub struct State {
    entries: HashMap<Uuid, Entry>,
    next_scan: Option<Instant>,
}

impl State {
    pub fn shape(&self, object: &Object) -> Option<u8> {
        let entry = self.entries.get(&object.full_id)?;
        (entry.instance == Instance::of(object)).then_some(entry.shape).flatten()
    }

    pub fn scan_due(&mut self, now: Instant, objects: &ObjectStore) -> bool {
        if self.next_scan.is_some_and(|at| now < at) {
            return false;
        }
        self.next_scan = Some(now + SCAN_INTERVAL);
        self.entries.retain(|id, entry| {
            objects
                .index_of_uuid(id)
                .and_then(|idx| objects.get(idx))
                .is_some_and(|object| Instance::of(object) == entry.instance)
        });
        true
    }

    /// One small request per scan, grouped by region and ordered by the
    /// candidate list. Keep confirmed shapes while refreshing them.
    pub fn batch(
        &mut self,
        objects: &ObjectStore,
        regions: &HashMap<RegionHandle, super::Region>,
        candidates: &[usize],
        now: Instant,
    ) -> Vec<Request> {
        let mut batch: Vec<Request> = Vec::new();
        for &idx in candidates {
            let Some(object) = objects.get(idx) else { continue };
            let instance = Instance::of(object);
            if instance.mesh.is_none()
                || object.is_client_preview()
                || instance.id.is_nil()
                || !regions
                    .get(&instance.key.region)
                    .is_some_and(|region| region.caps.contains_key("GetObjectPhysicsData"))
                || batch.first().is_some_and(|first| first.instance.key.region != instance.key.region)
            {
                continue;
            }
            let entry = self.entries.entry(instance.id).or_insert(Entry {
                instance,
                shape: None,
                next_request: now,
                pending: None,
            });
            if entry.instance != instance {
                *entry = Entry {
                    instance,
                    shape: None,
                    next_request: now,
                    pending: None,
                };
            }
            if now < entry.next_request {
                continue;
            }
            entry.next_request = now + RETRY_INTERVAL;
            entry.pending = Some(now);
            batch.push(Request { instance, issued: now });
            if batch.len() == BATCH_SIZE {
                break;
            }
        }
        batch
    }

    fn remember(&mut self, instance: Instance, shape: u8, now: Instant) -> bool {
        let changed = self
            .entries
            .get(&instance.id)
            .is_none_or(|entry| entry.instance != instance || entry.shape != Some(shape));
        self.entries.insert(
            instance.id,
            Entry {
                instance,
                shape: Some(shape),
                next_request: now + REFRESH_INTERVAL,
                pending: None,
            },
        );
        changed
    }
}

impl World {
    /// Also used by the existing build-tool physics replies.
    pub fn remember_cover_physics(&mut self, idx: usize, shape: u8) {
        if shape > 2 {
            return;
        }
        let Some(object) = self.objects.get(idx) else { return };
        let instance = Instance::of(object);
        if self.cover_physics.remember(instance, shape, Instant::now()) {
            self.objects.touch(idx);
        }
    }

    pub fn cover_physics_reply(&mut self, requests: &[Request], reply: &Llsd) {
        for request in requests {
            let instance = request.instance;
            if !self
                .cover_physics
                .entries
                .get(&instance.id)
                .is_some_and(|entry| entry.instance == instance && entry.pending == Some(request.issued))
            {
                continue;
            }
            let value = &reply[instance.id.to_string().as_str()];
            let shape = value["PhysicsShapeType"].as_i32();
            if !value.has("PhysicsShapeType") || !(0..=2).contains(&shape) {
                continue;
            }
            let Some(idx) = self.objects.index_of_uuid(&instance.id) else {
                continue;
            };
            if self.objects.get(idx).is_some_and(|object| Instance::of(object) == instance) {
                self.remember_cover_physics(idx, shape as u8);
            }
        }
    }
}
