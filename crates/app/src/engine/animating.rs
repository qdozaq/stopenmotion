//! Keyframes of layers, and layers that follow others.

use super::*;
use stopenmotion_core::animate::{self, Interpolation, KeyRef, Keyframes, LayerKeyframes, Moving, Property, Value};
use stopenmotion_core::{Easing, Pt};

impl Engine {
    /// The frame of the film that is shown, as layers count.
    pub fn time(&self) -> i64 {
        self.project.time_of(self.slot()) as i64
    }

    /// The layer that is chosen.
    pub fn chosen(&self) -> Option<&Overlay> {
        let Selected::Overlay(id) = self.selected else { return None };
        self.project.overlay(id)
    }

    /// Whether Delete means the keyframes.
    pub fn keys_come_first(&self) -> bool {
        self.picked.is_none() && !self.keyed.is_empty()
    }

    pub fn is_keyed(&self, key: KeyRef) -> bool {
        self.keyed.binary_search(&key).is_ok()
    }

    /// Whether there is another one after it. The last one of a property leads nowhere.
    pub fn leads_on(&self, key: &KeyRef) -> bool {
        let last = |o: &Overlay| o.keyframes[key.property].last().is_some_and(|last| o.start + last.at > key.frame);
        self.project.overlay(key.layer).is_some_and(last)
    }

    /// Those given, or else those that are selected. Fails if one is not there or cannot be changed.
    fn keyframes(&self, keys: Option<Vec<KeyRef>>) -> Result<Vec<KeyRef>, String> {
        let keys = match keys {
            Some(keys) => keys,
            None if self.keyed.is_empty() => return Err("No keyframes are selected".into()),
            None => {
                // Of what was selected together, that which can be changed.
                let open = |k: &&KeyRef| self.project.overlay(k.layer).is_some_and(|o| !o.locked);
                let open: Vec<KeyRef> = self.keyed.iter().filter(open).copied().collect();
                if open.is_empty() { self.keyed.clone() } else { open }
            }
        };
        for key in &keys {
            let layer = self.unlocked(key.layer)?;
            if layer.key_at(*key).is_none() {
                return Err(format!("{} has no {} keyframe on frame {}", layer.name, key.property.name().to_lowercase(), key.frame + 1));
            }
        }
        Ok(keys)
    }

    fn layer_mut(&mut self, id: u64) -> Option<&mut Overlay> {
        self.project.overlays.iter_mut().find(|o| o.id == id)
    }

    /// `quick`: what it is, if it undoes together with others like it that come soon after.
    fn edit_keys(&mut self, ids: impl Iterator<Item = u64>, quick: Option<&str>) {
        let mut ids: Vec<String> = ids.map(|id| id.to_string()).collect();
        ids.sort();
        ids.dedup();
        let kind = quick.map_or("change overlay".to_owned(), |what| format!("overlay {what}"));
        self.edit(&format!("{kind} keyframes {}", ids.join(",")));
    }

    fn put(&mut self, layers: Vec<LayerKeyframes>) {
        for LayerKeyframes { id, keyframes } in layers {
            if let Some(o) = self.layer_mut(id) {
                let was_still = o.keyframes.is_empty();
                // What has lost its last keyframe stays as it was there.
                for p in Property::ALL {
                    if let (Some(k), true) = (o.keyframes[p].first(), keyframes[p].is_empty()) {
                        let value = k.value;
                        o.fix(p, value);
                    }
                }
                o.keyframes = keyframes;
                sanitize_overlay(o);
                if was_still && !o.keyframes.is_empty() {
                    self.expanded.insert(id);
                }
            }
        }
    }

    pub(super) fn animate(&mut self, action: Action) -> Outcome {
        match action {
            Action::SetKeyframe { id, property, frame, value, easing } => {
                let (frame, layer) = (frame.unwrap_or(self.time()), self.unlocked(id)?);
                if !layer.properties().contains(&property) {
                    return Err(format!("The {} of {} cannot be animated", property.name().to_lowercase(), layer.name));
                }
                let value = value.unwrap_or(layer.value(property, frame as f64)).fit(property);
                let (at, mut keyframes) = (frame - layer.start, layer.keyframes.clone());
                keyframes.set(property, at, value);
                if let (Some(mut easing), Some(i)) = (easing, keyframes.find(property, at)) {
                    easing.sanitize();
                    keyframes[property][i].easing = easing;
                }
                if keyframes != layer.keyframes {
                    self.edit_keys([id].into_iter(), None);
                    self.put(vec![LayerKeyframes { id, keyframes }]);
                }
            }
            Action::PutKeyframes { layers, select } => {
                for layer in &layers {
                    let o = self.unlocked(layer.id)?;
                    if o.is_sound() {
                        return Err(format!("{} is audio, which cannot be animated", o.name));
                    }
                }
                if layers.iter().any(|l| self.project.overlay(l.id).is_some_and(|o| o.keyframes != l.keyframes)) {
                    self.edit_keys(layers.iter().map(|l| l.id), Some("put"));
                    self.put(layers);
                }
                if let Some(keys) = select {
                    self.select_keyframes(keys)?;
                }
            }
            Action::SelectKeyframes { keys } => self.select_keyframes(keys)?,
            Action::MoveKeyframes { keys, by, add } => {
                let moving = Moving::new(&self.project, &self.keyframes(keys)?);
                let (layers, keys) = moving.to(by, &|_, v| add.map_or(v, |add| v.plus(add)));
                self.edit_keys(layers.iter().map(|l| l.id), Some("move"));
                self.put(layers);
                self.select_keyframes(keys)?;
            }
            Action::DeleteKeyframes { keys } => {
                let keys = self.keyframes(keys)?;
                self.edit_keys(keys.iter().map(|k| k.layer), None);
                let layers = self.with_keys(&keys, |k, keyframes, i| _ = keyframes[k.property].remove(i));
                self.put(layers);
            }
            Action::InterpolateKeyframes { keys, how } => {
                let keys = self.keyframes(keys)?;
                self.edit_keys(keys.iter().map(|k| k.layer), None);
                let layers = self.with_keys(&keys, |k, keyframes, i| animate::interpolate(k.property, &mut keyframes[k.property], i, how));
                self.put(layers);
            }
            Action::EaseKeyframes { keys, mut easing } => {
                let keys = self.keyframes(keys)?;
                easing.sanitize();
                self.edit_keys(keys.iter().map(|k| k.layer), Some("ease"));
                let layers = self.with_keys(&keys, |k, keyframes, i| keyframes[k.property][i].easing = easing);
                self.put(layers);
            }
            Action::ClearKeyframes { id, property } => {
                let (time, layer) = (self.time(), self.unlocked(id)?);
                if layer.keyframes.is_empty() {
                    return Ok(());
                }
                self.edit_keys([id].into_iter(), None);
                if let Some(o) = self.layer_mut(id) {
                    for p in Property::ALL.into_iter().filter(|p| property.is_none_or(|only| only == *p)) {
                        // It stays as it is seen now.
                        let value = o.value(p, time as f64);
                        o.fix(p, value);
                        o.keyframes[p].clear();
                    }
                }
            }
            Action::StepKeyframe { forward } => {
                let time = self.time();
                let layers = self.project.overlays.iter().filter(|o| match self.selected {
                    Selected::Overlay(id) => o.id == id,
                    Selected::None => o.visible && self.project.shows(o),
                });
                let drawn = |o: &Overlay| o.sketch.iter().flat_map(|s| &s.sketches).map(|d| d.at).collect::<Vec<_>>();
                let sketches = layers.clone().flat_map(|o| drawn(o).into_iter().map(|at| o.start + at).filter(|f| o.sketched_on(*f)));
                let frames = layers.flat_map(|o| o.keyframes.all().map(|(_, k)| o.start + k.at)).chain(sketches).filter(|f| *f >= 0);
                let next = if forward { frames.filter(|f| *f > time).min() } else { frames.filter(|f| *f < time).max() };
                if let Some(frame) = next {
                    // The layer stays chosen, to go on with it.
                    let (picked, keyed) = (self.picked, self.keyed.clone());
                    self.go(self.project.pos_at(frame).max(0) as usize);
                    if picked.is_none() && self.selected != Selected::None {
                        (self.picked, self.keyed) = (None, keyed);
                    }
                }
            }
            Action::SetParent { id, parent } => {
                self.unlocked(id)?;
                if let Some(why) = parent.and_then(|p| self.project.cannot_follow(id, p)) {
                    return Err(why);
                }
                if self.project.overlay(id).is_some_and(|o| o.parent != parent) {
                    let time = self.time();
                    self.edit("parent overlay");
                    self.project.set_parent(id, parent, time);
                }
            }
            Action::SetAnchorPoint { id, anchor } => {
                let time = self.time();
                let layer = self.unlocked(id)?;
                let near = |v: f32| if v.is_finite() { v.clamp(-10.0, 10.0) } else { 0.0 };
                let anchor = Pt { x: near(anchor.x), y: near(anchor.y) };
                if layer.is_sound() {
                    return Err(format!("{} is audio, which has no place in the picture", layer.name));
                }
                if layer.anchor != anchor {
                    self.edit(&format!("overlay {id} anchor"));
                    self.project.set_anchor(id, anchor, time);
                }
            }
            Action::ExpandLayer { id, on } => {
                self.project.overlay(id).ok_or("There is no such layer")?;
                if on { self.expanded.insert(id) } else { self.expanded.remove(&id) };
            }
            _ => {}
        }
        Ok(())
    }

    fn with_keys(&self, keys: &[KeyRef], mut change: impl FnMut(&KeyRef, &mut Keyframes, usize)) -> Vec<LayerKeyframes> {
        let layers = self.project.overlays.iter().filter(|o| keys.iter().any(|k| k.layer == o.id));
        layers
            .map(|o| {
                let mut keyframes = o.keyframes.clone();
                for key in keys.iter().filter(|k| k.layer == o.id) {
                    if let Some(i) = keyframes.find(key.property, key.frame - o.start) {
                        change(key, &mut keyframes, i);
                    }
                }
                LayerKeyframes { id: o.id, keyframes }
            })
            .collect()
    }

    fn select_keyframes(&mut self, mut keys: Vec<KeyRef>) -> Outcome {
        keys.sort();
        keys.dedup();
        if let Some(key) = keys.iter().find(|k| self.project.overlay(k.layer).and_then(|o| o.key_at(**k)).is_none()) {
            return Err(format!("There is no {} keyframe on frame {} of layer {}", key.property.name().to_lowercase(), key.frame, key.layer));
        }
        // With their layer, which the panel is about.
        if let Some(first) = keys.first()
            && !keys.iter().any(|k| self.selected == Selected::Overlay(k.layer))
        {
            self.apply(Action::Select { item: Selected::Overlay(first.layer) })?;
        }
        if !keys.is_empty() {
            self.picked = None;
        }
        self.keyed = keys;
        Ok(())
    }

    /// A change that may move layers in time. Their selected keyframes go along.
    pub(super) fn rearrange(&mut self, change: impl FnOnce(&mut Project)) {
        let starts: Vec<(u64, i64)> = self.project.overlays.iter().map(|o| (o.id, o.start)).collect();
        change(&mut self.project);
        for key in &mut self.keyed {
            let before = starts.iter().find(|s| s.0 == key.layer).map(|s| s.1);
            if let (Some(before), Some(o)) = (before, self.project.overlay(key.layer)) {
                key.frame += o.start - before;
            }
        }
    }

    /// Only those that are there, and only while a layer of theirs is chosen.
    pub(super) fn tidy_keyed(&mut self) {
        let project = &self.project;
        self.keyed.retain(|k| project.overlay(k.layer).is_some_and(|o| o.key_at(*k).is_some()));
        self.expanded.retain(|id| project.overlay(*id).is_some());
        if !self.keyed.iter().any(|k| self.selected == Selected::Overlay(k.layer)) {
            self.keyed.clear();
        }
    }

    /// What the selected ones have in common.
    pub fn keyed_how(&self) -> Option<Interpolation> {
        let how = |k: &KeyRef| {
            let o = self.project.overlay(k.layer)?;
            animate::interpolation(k.property, &o.keyframes[k.property], o.keyframes.find(k.property, k.frame - o.start)?)
        };
        let first = how(self.keyed.first()?)?;
        self.keyed.iter().all(|k| how(k) == Some(first)).then_some(first)
    }
    pub fn keyed_easing(&self) -> Option<Easing> {
        let easing = |k: &KeyRef| Some(self.project.overlay(k.layer)?.key_at(*k)?.easing);
        let mut keys = self.keyed.iter().filter(|k| self.leads_on(k));
        let first = easing(keys.next()?)?;
        keys.all(|k| easing(k) == Some(first)).then_some(first)
    }

    /// Why a value cannot be set as if it did not move, if so.
    pub(super) fn is_moving(old: &Overlay, new: &Overlay) -> Option<String> {
        let changed = [
            (Property::Position, old.center != new.center, Value::Two(new.center)),
            (Property::Scale, old.scale != new.scale, Value::Two(new.scale)),
            (Property::Rotation, old.rotation % 360.0 != new.rotation, Value::One(new.rotation)),
            (Property::Opacity, old.opacity != new.opacity, Value::One(new.opacity)),
        ];
        changed.into_iter().find(|(p, changed, _)| *changed && !new.keyframes[*p].is_empty()).map(|(p, ..)| {
            format!("The {} of {} has keyframes. Change it with set_keyframe, or remove them first with clear_keyframes.", p.name().to_lowercase(), new.name)
        })
    }
}
