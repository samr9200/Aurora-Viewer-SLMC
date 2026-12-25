//! The AO window's preview (ui/ao/preview.rs): while its stage is shown, a
//! hidden skeleton of our avatar plays the previewed entry
//! (world/ao_preview.rs), and the 3D stage of Inspect (`object_stage`) shows
//! our outfit posed by its joints, as Inspect shows an avatar
//! (app/inspect.rs `inspect_stage`). It shows our own outfit and no names,
//! so none of Inspect's RLVa name rules applies; the copy goes whenever the
//! window is not drawn (`ao_preview_unseen`).
//!
//! The import window's animation preview does the same with its own copy
//! (`import_own_stage`): the animation being imported, over the chosen base
//! pose (or what our AO plays now), played on our outfit at the preview
//! player's clock.
use super::*;
use crate::object_stage::Place;
use uuid::Uuid;

/// How often the parts of our own body shown on the stage are looked at
/// again (as Inspect does).
const BODY_PARTS: std::time::Duration = std::time::Duration::from_millis(500);

impl App {
    /// After the interface's pass: a frame that did not draw the AO window
    /// (the interface hidden, a full-frame photo view, a Director playback)
    /// takes the copy away, as a closed window does.
    pub(super) fn ao_preview_unseen(&mut self) {
        if !std::mem::take(&mut self.ao_preview_seen) {
            self.remove_ao_preview_copy();
        }
        if !std::mem::take(&mut self.import_preview_seen) {
            self.remove_import_preview_copy();
        }
    }

    /// Finalize once after egui has finished all of its layout passes.
    pub(super) fn combat_preview_unseen(&mut self) {
        let shown = std::mem::take(&mut self.options_ui.combat_preview.seen);
        self.options_ui.combat_preview.wanted = shown;
        if !shown {
            self.remove_combat_preview_copy();
        }
    }

    fn remove_combat_preview_copy(&mut self) {
        if std::mem::take(&mut self.options_ui.combat_preview.wood_requested) {
            self.scene.textures.release(&aurora_prim::te::DEFAULT_TEXTURE);
        }
        self.options_ui.combat_preview.release_wood();
        if let Some(copy) = self.world.combat_preview() {
            self.scene.watched.remove(&copy);
            self.world.remove_combat_preview();
        }
        self.options_ui.combat_preview.reset_stage();
    }

    /// The preference cards draw the ordinary scene's resident faces. An
    /// independent animated local skeleton is only needed by the OTS card;
    /// the tracking cards can draw our current avatar directly.
    pub(super) fn combat_preview_stage(&mut self, _ctx: &egui::Context) {
        use crate::ui::options::combat_preview::Picture;
        use crate::ui::options::{COMBAT_AIMING_TAB, COMBAT_FACTIONS_TAB, COMBAT_TRACKING_TAB, Page};
        use aurora_render::preview::combat::{Avatar, AvatarFace};
        let tab = self.options_ui.tab;
        let aiming = tab == COMBAT_AIMING_TAB;
        if tab != COMBAT_TRACKING_TAB && std::mem::take(&mut self.options_ui.combat_preview.wood_requested) {
            self.scene.textures.release(&aurora_prim::te::DEFAULT_TEXTURE);
            self.options_ui.combat_preview.release_wood();
        }
        let enabled = if aiming {
            self.settings.camera.combat_shoulder
        } else {
            tab == COMBAT_FACTIONS_TAB || self.settings.combat.active_targeting
        };
        if self.options_ui.page != Page::Combat
            || !(aiming || tab == COMBAT_TRACKING_TAB || tab == COMBAT_FACTIONS_TAB)
            || !enabled
            || !self.in_world()
            || self.world.rlva.second_camera_blocked()
        {
            self.remove_combat_preview_copy();
            return;
        }
        if !self.options_ui.combat_preview.wanted {
            return;
        }
        let now = Instant::now();
        let tick = self.options_ui.combat_preview.tick(now, aiming);
        let own_id = self.world.agent_id;
        if aiming && (self.options_ui.combat_preview.motion_update_due(now) || self.world.combat_preview().is_none()) {
            let state = self.options_ui.combat_preview.motion();
            let mut assets = self
                .settings
                .ao
                .accounts
                .get(&own_id)
                .filter(|account| account.enabled)
                .and_then(|account| self.ao_catalog.selected(account.selected))
                .and_then(|set| set.animation_config(state))
                .map(|config| usable_animations(config, |slot| self.ao_runtime.index(state, slot)))
                .unwrap_or_default();
            if assets.is_empty() {
                assets.push(state.motion());
            }
            let base: Vec<_> = self
                .world
                .animations_of(&own_id)
                .iter()
                .filter(|a| !self.ao_runtime.plays(&a.id) && crate::ao::State::from_motion(a.id).is_none())
                .copied()
                .collect();
            if let Some(copy) = self.world.update_combat_preview(base, &assets, now) {
                self.scene.watched.insert(copy);
                self.scene.share_held_positions(&own_id, &copy);
            }
        } else if !aiming && let Some(copy) = self.world.combat_preview() {
            self.scene.watched.remove(&copy);
            self.world.remove_combat_preview();
        }
        // Never carry raw arena offsets from an earlier frame, even while
        // the next outfit or local animation skeleton is coming online.
        let previous = self.options_ui.combat_preview.picture.take();
        let world = &self.world;
        let collect = |root: usize| {
            let mut faces = Vec::new();
            for idx in world.objects.subtree(root) {
                let Some(g) = self.scene.gpu.get(idx) else { continue };
                if g.hud || g.rlva_hidden || g.avatar(idx) != Some(root) {
                    continue;
                }
                for face in &g.faces {
                    if face.pass == crate::scene::Pass::Hidden || face.fully_transparent() {
                        continue;
                    }
                    faces.push(AvatarFace {
                        draw: face.cmd,
                        blended: face.pass == crate::scene::Pass::Blend,
                    });
                }
            }
            faces
        };
        let Some(own) = world.objects.index_of_uuid(&own_id) else { return };
        let mut wearer = own_id;
        let mut root = own;
        let mut faces = collect(own);
        // A mesh avatar often has *no* system body faces: judge readiness
        // over all of its worn meshes, not just the avatar's root prim.
        if aiming
            && let Some(copy) = world.combat_preview()
            && let Some(idx) = world.objects.index_of_uuid(&copy)
            && self.scene.gpu.get(idx).is_some_and(|g| g.is_avatar)
            && world.avatar_poses.contains_key(&copy)
        {
            let posed_faces = collect(idx);
            if !posed_faces.is_empty() && posed_faces.len() >= faces.len().saturating_mul(3).div_ceil(4) {
                wearer = copy;
                root = idx;
                faces = posed_faces;
            }
        }
        let Some((origin, rotation, _)) = crate::scene::Scene::object_transform(world, root, now, 0) else {
            return;
        };
        let Some(root_gpu) = self.scene.gpu.get(root) else { return };
        if root_gpu.rlva_hidden || root_gpu.rlva_silhouette || faces.is_empty() {
            return;
        }
        let height = self
            .scene
            .neutral_body_height(&wearer)
            .or_else(|| self.scene.neutral_body_height(&own_id))
            .unwrap_or(1.8)
            .clamp(0.5, 5.0);
        let low = -self
            .scene
            .pelvis_to_foot(&wearer)
            .or_else(|| self.scene.pelvis_to_foot(&own_id))
            .unwrap_or(height * 0.52);
        let eye = self.scene.eyes_midpoint_offset(world, &wearer).unwrap_or(Vec3::Z * (low + height - 0.12));
        let height = height.max((eye.z - low + 0.17).clamp(0.5, 5.0));
        let high = low + height;
        let frame = crate::object_stage::Frame {
            center: Vec3::Z * (low + height * 0.5),
            radius: (height * 0.60).max(0.5),
            low,
        };
        let center = frame.center;
        let scale = frame.radius;
        let bounds = [
            (Vec3::new(-height * 0.23, -height * 0.33, low) - center) / scale,
            (Vec3::new(height * 0.23, height * 0.33, high) - center) / scale,
        ];
        // Static pictures redraw on outfit and texture changes or changed
        // View settings. Poll the resident data at four Hz; do not redraw
        // an unchanged picture every time we poll.
        if !aiming && (tick || self.options_ui.combat_preview.static_signature.is_none()) {
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            let mut textures = std::collections::HashSet::new();
            for idx in world.objects.subtree(root) {
                let Some(g) = self.scene.gpu.get(idx) else { continue };
                if g.hud || g.rlva_hidden || g.avatar(idx) != Some(root) {
                    continue;
                }
                world.objects.get(idx).map(|o| o.full_update_serial).hash(&mut hash);
                g.tex_generation.hash(&mut hash);
                g.mat_generation.hash(&mut hash);
                for face in &g.faces {
                    face.cmd.record.hash(&mut hash);
                    face.cmd.first_index.hash(&mut hash);
                    face.cmd.index_count.hash(&mut hash);
                    face.cmd.base_vertex.hash(&mut hash);
                    face.te_alpha.to_bits().hash(&mut hash);
                    for id in std::iter::once(face.tex_id).chain(face.aux_tex) {
                        if !id.is_nil() && textures.insert(id) {
                            id.hash(&mut hash);
                            self.scene.textures.preview_source_unnamed(&id).revision().hash(&mut hash);
                            self.scene.textures.is_loaded(&id).hash(&mut hash);
                        }
                    }
                }
            }
            let signature = hash.finish();
            let preview = &mut self.options_ui.combat_preview;
            if preview.static_signature != Some(signature) {
                preview.static_signature = Some(signature);
                preview.revision = preview.revision.wrapping_add(1);
            }
        }
        let preview = &mut self.options_ui.combat_preview;
        // Camera motion updates at up to 60 Hz, static samples at 4 Hz, while the
        // draw handles above always refer to the current scene snapshot.
        let eye = if tick { eye } else { previous.as_ref().map_or(eye, |p| p.eye) };
        let to_stage = Mat4::from_scale(Vec3::splat(1.0 / scale)) * Mat4::from_translation(-center) * Mat4::from_quat(rotation.inverse());
        preview.picture = Some(Picture {
            avatar: Avatar {
                faces: faces.into(),
                origin,
                to_stage,
                revision: preview.revision,
            },
            frame,
            eye,
            bounds,
            identity: crate::ui::colors::targeting_color(world, &own_id),
        });
    }

    /// The import window's copy, its stage's model and the bound animation
    /// the copy alone needed go.
    fn remove_import_preview_copy(&mut self) {
        if let Some(copy) = self.world.import_preview() {
            self.scene.watched.remove(&copy);
            self.world.remove_import_preview();
            self.imports.own_stage.stage.clear(&self.scene);
            self.imports.own_stage.restart();
            self.import_preview_body = None;
        }
        self.imports.own_stage.stage.extra = None;
        self.release_import_stage_bound();
    }

    /// The animation the copy played leaves the scene's store, unless our
    /// avatar still previews it in the world.
    fn release_import_stage_bound(&mut self) {
        if let Some(id) = self.imports.own_stage_bound.take()
            && self.imports.own_avatar_preview != Some(id)
            && let Some(bound) = self.scene.anims.remove_local(&id)
        {
            self.scene.jobs.discard(bound);
        }
    }

    /// Before the import window is drawn: the copy that plays the animation
    /// its preview shows on our outfit, and the stage that shows it, while
    /// the preview drew that stage last frame (`own_stage_wanted`); both go
    /// otherwise.
    pub(super) fn import_own_stage(&mut self, ctx: &egui::Context) {
        self.import_preview_seen = true;
        let in_world = self.in_world();
        self.imports.own_stage_possible = in_world;
        let wanted = self.imports.own_stage_wanted.take().filter(|_| in_world);
        // a rigged mesh worn on our outfit (its preview's Weights view)
        let mesh = wanted.and_then(|id| {
            let entry = self.imports.entries.iter().find(|e| e.id == id)?;
            // (only a model made for the draft as it is now: one being made
            // again may be the Shaded view's, or carry the standard body)
            let current = entry
                .model
                .clone()
                .filter(|_| entry.model_generation == Some(entry.preview_generation));
            let Some(crate::imports::Source::Mesh(draft)) = &entry.source else {
                return None;
            };
            // (nor the standard body that stood in for our avatar while it
            // could not be shown)
            Some((id, current.filter(|_| draft.preview_body != crate::imports::MeshBody::Standard)))
        });
        if let Some(mesh) = mesh {
            self.import_own_mesh(ctx, mesh);
            return;
        }
        let shown = wanted.and_then(|id| {
            let entry = self.imports.entries.iter().find(|e| e.id == id)?;
            let bound = entry.player.bound.clone()?;
            Some((id, bound, entry.player.clock(), entry.player.base_motion()))
        });
        let Some((id, bound, (start, sample), base_motion)) = shown else {
            self.remove_import_preview_copy();
            return;
        };
        if self.imports.own_stage_bound != Some(id) {
            self.release_import_stage_bound();
            self.imports.own_stage_bound = Some(id);
        }
        if !self.scene.anims.get(&id).is_some_and(|current| Arc::ptr_eq(&current, &bound)) {
            self.scene.anims.insert(id, bound);
        }
        let now = std::time::Instant::now();
        // what we play ourselves that the preview keeps (face, tail,
        // deformers, gestures), not the animation itself, which the copy
        // plays over the base pose; under a stock base pose, not the AO's
        // nor the stock states either. The AO base pose keeps all of it:
        // what our AO (or, without one, the server) plays now.
        let ao = base_motion.is_none();
        let base: Vec<_> = self
            .world
            .animations_of(&self.world.agent_id)
            .iter()
            .filter(|a| a.id != id && (ao || (!self.ao_runtime.plays(&a.id) && crate::ao::State::from_motion(a.id).is_none())))
            .copied()
            .collect();
        // the AO base pose with nothing of a state playing (no AO, a demo
        // avatar): the standing pose, as the player does
        let posed = base
            .iter()
            .any(|a| self.ao_runtime.plays(&a.id) || crate::ao::State::from_motion(a.id).is_some());
        let stock = base_motion
            .or_else(|| (!posed).then(crate::imports::animation::stand))
            .map(|motion| (motion, 0));
        let assets: Vec<(Uuid, i32)> = stock.into_iter().chain([(id, 1)]).collect();
        let Some(copy) = self.world.update_import_preview(base, &assets, start, (id, start, sample), now) else {
            return;
        };
        self.scene.watched.insert(copy);
        let own = self.world.agent_id;
        self.scene.share_held_positions(&own, &copy);
        let mut body = self.import_preview_body;
        let Some((own, roots)) = self.own_outfit_roots(now, &mut body) else {
            return;
        };
        self.import_preview_body = body;
        let w = &self.world;
        let group = |root: &Uuid| super::inspect::stage_group(w, root);
        let stage = &mut self.imports.own_stage;
        // (a mesh worn for another row: not shown on this animation)
        if stage.stage.extra.take().is_some() {
            stage.stage.clear(&self.scene);
        }
        stage.stage.update(w, &self.scene, &roots, group, Place::Worn(own), ctx, now);
        stage.worn = true;
        stage.single = false;
        stage.picking = false;
        stage.own_bar = false;
        stage.player = false;
        stage.follow_player = true;
        stage.upright = true;
        let joints = stage.wants_joints().then(|| {
            let model = stage.stage.model().ok();
            crate::object_stage::shown_joints(w, &copy, model.map(|m| &**m))
        });
        stage.set_joints(joints.flatten());
    }

    /// The import copy wearing the rigged mesh `mesh` (its row's id and its
    /// preview model, None while it is being made again: the last one stays
    /// on) over our outfit: the copy plays the pose menu's choice (a still
    /// pose, or our AO's move for it) over what we play
    /// ourselves that it keeps.
    fn import_own_mesh(&mut self, ctx: &egui::Context, mesh: (Uuid, Option<Arc<aurora_render::preview::Model>>)) {
        // (an animation's preview put in the store goes)
        self.release_import_stage_bound();
        let now = std::time::Instant::now();
        // what we play ourselves that the preview keeps (face, tail,
        // deformers, gestures), not what our AO or the server plays for a
        // state: the pose menu's choice plays instead (`MeshPose`)
        let base: Vec<_> = self
            .world
            .animations_of(&self.world.agent_id)
            .iter()
            .filter(|a| !self.ao_runtime.plays(&a.id) && crate::ao::State::from_motion(a.id).is_none())
            .copied()
            .collect();
        let motion = self
            .imports
            .entries
            .iter()
            .find(|e| e.id == mesh.0)
            .and_then(|e| match &e.source {
                Some(crate::imports::Source::Mesh(draft)) => Some(draft.preview_motion.clone()),
                _ => None,
            })
            .unwrap_or_else(|| vec![crate::imports::animation::stand()]);
        let motion: Vec<_> = (0i32..).zip(motion).map(|(order, id)| (id, order)).collect();
        let Some(copy) = self.world.update_import_preview_still(base, &motion, now) else {
            return;
        };
        self.scene.watched.insert(copy);
        let own = self.world.agent_id;
        self.scene.share_held_positions(&own, &copy);
        let mut body = self.import_preview_body;
        let Some((own, roots)) = self.own_outfit_roots(now, &mut body) else {
            return;
        };
        self.import_preview_body = body;
        let w = &self.world;
        let group = |root: &Uuid| super::inspect::stage_group(w, root);
        let stage = &mut self.imports.own_stage;
        // (another row's mesh, or none: never shown on this one)
        // (nor a stage still being made for it)
        let other = stage.stage.extra.as_ref().is_none_or(|extra| extra.id != mesh.0);
        if other {
            stage.stage.extra = None;
            stage.stage.clear(&self.scene);
        }
        match mesh.1 {
            Some(model) => stage.stage.extra = Some(crate::object_stage::Extra { id: mesh.0, model }),
            // (its first model is being made: nothing to show yet)
            None if other => return,
            None => {}
        }
        stage.stage.update(w, &self.scene, &roots, group, Place::Worn(own), ctx, now);
        stage.worn = true;
        stage.single = false;
        stage.picking = false;
        stage.own_bar = false;
        stage.player = false;
        stage.follow_player = true;
        stage.upright = true;
        let joints = stage.wants_joints().then(|| {
            let model = stage.stage.model().ok();
            crate::object_stage::shown_joints(w, &copy, model.map(|m| &**m))
        });
        stage.set_joints(joints.flatten());
    }

    /// The Aurora AO's animation for each of the mesh preview's moves, the
    /// one its list for that state is on now (as the AO window's mini strip
    /// shows it), whether the AO is on or off: only the preview plays it.
    pub(super) fn import_ao_moves(&self) -> crate::imports::AoMoves {
        use crate::imports::{AoFolders, AoMoves, MeshPose};
        let catalog = &self.ao_catalog;
        let folders = if catalog.failed {
            AoFolders::Failed
        } else if catalog.loading || self.ao_ui.startup_loading {
            AoFolders::Loading
        } else {
            AoFolders::Read
        };
        let chosen = self
            .settings
            .ao
            .accounts
            .get(&self.world.agent_id)
            .map_or(Uuid::nil(), |a| a.selected);
        let set = catalog.selected(chosen);
        let animations = MeshPose::MOVES.map(|state| {
            let Some(config) = set.and_then(|set| set.animation_config(state)) else {
                return Vec::new();
            };
            usable_animations(config, |slot| self.ao_runtime.index(state, slot))
        });
        AoMoves { animations, folders }
    }

    /// What we wear on a preview stage (not the HUDs), with our own body
    /// first where it shows (looked at again every `BODY_PARTS`, `body`
    /// keeping when and what): our avatar's index and the roots.
    fn own_outfit_roots(&self, now: std::time::Instant, body: &mut Option<(std::time::Instant, bool)>) -> Option<(usize, Vec<Uuid>)> {
        let w = &self.world;
        let own = w.objects.index_of_uuid(&w.agent_id)?;
        let mut roots: Vec<Uuid> = super::inspect::worn_roots(w, &w.agent_id)
            .into_iter()
            .filter(|id| {
                w.objects
                    .index_of_uuid(id)
                    .and_then(|i| w.objects.get(i))
                    .is_some_and(|o| !(31..=38).contains(&o.attachment_point()))
            })
            .collect();
        if body.is_none_or(|(at, _)| now.duration_since(at) > BODY_PARTS) {
            let parts = crate::object_stage::own::body_parts(w, &self.scene, own);
            *body = Some((now, !parts.is_empty()));
        }
        if body.is_some_and(|(_, shows)| shows) {
            roots.insert(0, w.agent_id);
        }
        Some((own, roots))
    }

    /// The copy, the stage's model and its watch go.
    fn remove_ao_preview_copy(&mut self) {
        if let Some(copy) = self.world.ao_preview() {
            self.scene.watched.remove(&copy);
            self.world.remove_ao_preview();
            self.ao_ui.stage.stage.clear(&self.scene);
            self.ao_ui.stage.restart();
            self.ao_preview_light = None;
            self.ao_preview_body = None;
        }
    }

    /// The preview's skeleton and stage for this frame, before the AO window
    /// is drawn: both go while the stage is not shown.
    pub(super) fn ao_preview_stage(&mut self, ctx: &egui::Context) {
        self.ao_preview_seen = true;
        let shown = self.ao_ui.take_stage() && self.panels.ao && self.in_world();
        if !shown {
            self.remove_ao_preview_copy();
            return;
        }
        // the stage's ground, light or dark, shared with Inspect's: a change
        // made in the window is kept, as Inspect keeps it (app/inspect.rs),
        // one made while the copy is being made too
        let light = self.ao_ui.stage.light;
        if self.ao_preview_light.is_some_and(|given| given != light) {
            self.settings.stage_light = light;
            if !self.demo {
                self.settings.save();
            }
        }
        self.ao_ui.stage.light = self.settings.stage_light;
        self.ao_preview_light = Some(self.settings.stage_light);
        let now = std::time::Instant::now();
        // the set open in the window, which is not always the one in use
        let account = self.settings.ao.accounts.get(&self.world.agent_id).cloned().unwrap_or_default();
        let shown = self.ao_ui.edited(&self.ao_catalog, &account);
        let assets = self.ao_ui.preview_assets(shown, &self.ao_runtime);
        // what we play ourselves, less the AO's own and the stock animations
        // of the states (the preview's entry stands in for them): the face,
        // the tail, deformers and gestures stay under it
        let base: Vec<_> = self
            .world
            .animations_of(&self.world.agent_id)
            .iter()
            .filter(|a| !self.ao_runtime.plays(&a.id) && crate::ao::State::from_motion(a.id).is_none())
            .copied()
            .collect();
        let Some(copy) = self.world.update_ao_preview(base, &assets, now) else {
            return;
        };
        // posed every frame, wherever the camera looks, with our deformers
        self.scene.watched.insert(copy);
        let own = self.world.agent_id;
        self.scene.share_held_positions(&own, &copy);
        // what we wear, not the HUDs, and our own body where it shows
        let mut body = self.ao_preview_body;
        let Some((own, roots)) = self.own_outfit_roots(now, &mut body) else {
            return;
        };
        self.ao_preview_body = body;
        let w = &self.world;
        let group = |root: &Uuid| super::inspect::stage_group(w, root);
        let stage = &mut self.ao_ui.stage;
        stage.stage.update(w, &self.scene, &roots, group, Place::Worn(own), ctx, now);
        stage.worn = true;
        stage.single = false;
        stage.picking = false;
        stage.own_bar = false;
        stage.player = false;
        stage.upright = true;
        let joints = stage.wants_joints().then(|| {
            let model = stage.stage.model().ok();
            crate::object_stage::shown_joints(w, &copy, model.map(|m| &**m))
        });
        stage.set_joints(joints.flatten());
    }
}

/// What a state's list plays now (`index`, of its folder and of its layers'
/// tracks): every animation of its entry and each layer's, as the AO window's
/// preview (`AoUi::preview_assets`). An entry whose animations are all gone
/// gives way to the first that has one; none in the list: nothing.
fn usable_animations(config: &crate::ao::StateConfig, index: impl Fn(Uuid) -> usize) -> Vec<Uuid> {
    let of = |step: &crate::ao::Step| -> Vec<Uuid> { step.members.iter().map(|a| a.asset).filter(|asset| !asset.is_nil()).collect() };
    let Some(last) = config.steps.len().checked_sub(1) else {
        return Vec::new();
    };
    let mut assets = of(&config.steps[index(config.folder).min(last)]);
    if assets.is_empty() {
        assets = config.steps.iter().map(of).find(|a| !a.is_empty()).unwrap_or_default();
    }
    if !assets.is_empty() {
        for track in &config.tracks {
            let member = track.members.get(index(track.id).min(track.members.len().saturating_sub(1)));
            assets.extend(member.map(|m| m.asset).filter(|asset| !asset.is_nil()));
        }
    }
    assets
}

#[cfg(test)]
mod usable_tests {
    use super::*;

    #[test]
    fn a_move_needs_an_animation_that_is_still_there() {
        let step = |assets: &[Uuid]| crate::ao::Step {
            id: Uuid::new_v4(),
            name: String::new(),
            order: 0,
            group: false,
            members: assets
                .iter()
                .map(|asset| crate::ao::Animation {
                    link: Uuid::new_v4(),
                    original: Uuid::new_v4(),
                    asset: *asset,
                    name: String::new(),
                    order: 0,
                })
                .collect(),
        };
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let mut config = crate::ao::StateConfig::default();
        let mut plays = |steps: Vec<crate::ao::Step>, index: usize| {
            config.steps = steps;
            usable_animations(&config, |_| index)
        };
        assert!(plays(vec![], 0).is_empty(), "an empty list");
        assert!(plays(vec![step(&[]), step(&[Uuid::nil()])], 0).is_empty(), "nothing left in it");
        assert_eq!(plays(vec![step(&[a]), step(&[b])], 1), [b], "the one the list is on");
        assert_eq!(plays(vec![step(&[a]), step(&[b])], 9), [b]);
        assert_eq!(plays(vec![step(&[Uuid::nil()]), step(&[b])], 0), [b], "the next that works");
        assert_eq!(plays(vec![step(&[a, Uuid::nil(), b])], 0), [a, b], "all that play together");
        config.steps = vec![step(&[a])];
        config.tracks = vec![crate::ao::Track {
            id: Uuid::new_v4(),
            name: String::new(),
            cycle: Default::default(),
            members: step(&[b, c]).members,
        }];
        let folder = config.folder;
        assert_eq!(
            usable_animations(&config, |slot| usize::from(slot != folder)),
            [a, c],
            "and its layer"
        );
        config.steps.clear();
        assert!(usable_animations(&config, |_| 0).is_empty(), "a layer alone is no move");
    }
}
