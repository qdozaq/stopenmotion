use super::*;
use crate::{Kind, MotionPath};
use Property::*;

fn near(a: Pt, b: Pt) -> bool {
    (a - b).len() < 2e-3
}

fn layer(id: u64) -> Overlay {
    Overlay { id, count: 40, row: id as usize, name: format!("Layer {id}"), ..Default::default() }
}

fn keys(list: &[(i64, f32)]) -> Vec<Keyframe> {
    list.iter().map(|(at, v)| Keyframe::new(*at, Value::One(*v))).collect()
}

/// Where the four corners of a layer are seen.
fn seen(p: &Project, id: u64, time: i64) -> [Pt; 4] {
    let o = p.overlay(id).unwrap();
    o.corners(p.aspect()).map(|c| p.matrix_of(o, time as f64).apply(c))
}

#[test]
fn values_go_from_one_keyframe_to_the_next() {
    let mut o = Overlay { start: 10, ..layer(1) };
    assert_eq!(o.value(Rotation, 50.0), Value::One(0.0));
    o.keyframes.rotation = keys(&[(2, 10.0), (6, 30.0), (8, 0.0)]);
    let at = |o: &Overlay, t: f64| o.value(Rotation, t).get(0);
    // Counted from the start of the layer; before the first and after the last it stays.
    assert_eq!([0.0, 12.0, 14.0, 16.0, 17.0, 18.0, 99.0].map(|t| at(&o, t)), [10.0, 10.0, 20.0, 30.0, 15.0, 0.0, 0.0]);
    o.keyframes.rotation[0].easing = Easing::Hold;
    assert_eq!([12.0, 15.0, 16.0].map(|t| at(&o, t)), [10.0, 10.0, 30.0]);
    // It can go beyond where it is going.
    o.keyframes.rotation[0].easing = Easing::Custom([0.3, 0.0, 0.3, 2.0]);
    assert!(at(&o, 14.0) > 30.0);
}

#[test]
fn a_position_goes_along_its_curve_at_an_even_speed() {
    let mut track = vec![Keyframe::new(0, Value::Two(pt(0.0, 0.0))), Keyframe::new(20, Value::Two(pt(1.0, 0.0)))];
    assert_eq!(value_at(Position, &track, 5.0), Some(Value::Two(pt(0.25, 0.0))));
    (track[0].h_out, track[1].h_in) = (pt(0.0, -0.6), pt(-0.1, -0.6));
    let places: Vec<Pt> = (0..=20).map(|t| value_at(Position, &track, t as f64).unwrap().pt()).collect();
    assert!(places[10].y < -0.4);
    let steps: Vec<f32> = places.windows(2).map(|w| (w[1] - w[0]).len()).collect();
    assert!(steps.iter().all(|s| (s / steps[0] - 1.0).abs() < 0.03), "{steps:?}");
}

#[test]
fn a_keyframe_in_between_changes_nothing() {
    let mut frames = Keyframes { rotation: keys(&[(0, 0.0), (24, 90.0)]), ..Default::default() };
    frames.position = vec![Keyframe::new(0, Value::Two(pt(0.0, 0.0))), Keyframe::new(24, Value::Two(pt(1.0, 1.0)))];
    (frames.position[0].h_out, frames.position[1].h_in) = (pt(0.5, -0.2), pt(0.1, -0.7));
    for easing in [Easing::Linear, Easing::Hold, Easing::Custom([0.33, 0.0, 0.67, 1.0]), Easing::Custom([0.8, 0.1, 0.4, 1.4])] {
        frames.rotation[0].easing = easing;
        // Beyond the end of a curve it goes straight on, which cannot be split.
        frames.position[0].easing = if matches!(easing, Easing::Custom([.., y]) if y > 1.0) { Easing::CubicInOut } else { easing };
        let before = frames.clone();
        let mut after = frames.clone();
        for at in [7, 18, 12] {
            for p in [Rotation, Position] {
                after.insert(p, at).unwrap();
            }
        }
        assert_eq!((after.rotation.len(), after.position.len()), (5, 5));
        for t in 0..=24 {
            for (p, off) in [(Rotation, 0.3), (Position, 0.03)] {
                let [a, b] = [&before, &after].map(|f| value_at(p, &f[p], t as f64).unwrap().pt());
                assert!((a - b).len() < off, "{easing:?} {p:?} {t}: {a:?} {b:?}");
            }
        }
    }
    assert_eq!(frames.insert(Scale, 4), None);
}

#[test]
fn changing_a_value_makes_a_keyframe_only_if_it_moves() {
    let mut o = Overlay { start: 5, ..layer(1) };
    o.set_value(Scale, 9, Value::One(2.0));
    assert_eq!((o.scale, o.keyframes.is_empty()), (pt(2.0, 2.0), true));
    o.keyframes.set(Scale, 0, Value::Two(pt(1.0, 1.0)));
    let before = o.posed(15);
    let now = Overlay { scale: pt(3.0, 1.0), ..before.clone() };
    o.take_pose(&before, &now, 15);
    assert_eq!(o.keyframes.scale.iter().map(|k| (k.at, k.value)).collect::<Vec<_>>(), [(0, Value::Two(pt(1.0, 1.0))), (10, Value::Two(pt(3.0, 1.0)))]);
    assert!(o.keyframes.position.is_empty());
}

#[test]
fn interpolation_shapes_both_sides_of_a_keyframe() {
    let mut track = keys(&[(0, 0.0), (10, 10.0), (20, 40.0), (30, 0.0)]);
    let at = |track: &[Keyframe], t: f64| value_at(Rotation, track, t).unwrap().get(0);
    let speed = |track: &[Keyframe], t: f64| (at(track, t + 0.01) - at(track, t - 0.01)) / 0.02;
    assert_eq!(interpolation(Rotation, &track, 1), Some(Interpolation::Linear));
    interpolate(Rotation, &mut track, 1, Interpolation::Ease);
    assert!(speed(&track, 10.0).abs() < 0.1 && speed(&track, 5.0) > 1.0);
    assert_eq!(interpolation(Rotation, &track, 1), Some(Interpolation::Ease));
    // The far ends stay even.
    assert!((speed(&track, 0.2) - 1.0).abs() < 0.1);
    interpolate(Rotation, &mut track, 1, Interpolation::Smooth);
    assert!((speed(&track, 9.9) - 2.0).abs() < 0.15 && (speed(&track, 10.1) - 2.0).abs() < 0.15);
    assert_eq!(interpolation(Rotation, &track, 1), Some(Interpolation::Smooth));
    // Much faster after than before: it still does not go back first.
    let mut steep = keys(&[(0, 0.0), (10, 5.0), (20, 95.0)]);
    interpolate(Rotation, &mut steep, 1, Interpolation::Smooth);
    assert!((0..=100).all(|t| at(&steep, t as f64 / 10.0) > -0.01));
    // At the top it neither stops short nor goes beyond.
    interpolate(Rotation, &mut track, 2, Interpolation::Smooth);
    assert!((0..=300).all(|t| at(&track, t as f64 / 10.0) <= 40.01));
    interpolate(Rotation, &mut track, 2, Interpolation::Hold);
    assert_eq!((at(&track, 29.0), interpolation(Rotation, &track, 2)), (40.0, Some(Interpolation::Hold)));
    for i in 0..4 {
        interpolate(Rotation, &mut track, i, Interpolation::Linear);
    }
    assert_eq!(track, keys(&[(0, 0.0), (10, 10.0), (20, 40.0), (30, 0.0)]));
    // What is chosen for the last one counts when another follows.
    interpolate(Rotation, &mut track, 3, Interpolation::Ease);
    assert_eq!(interpolation(Rotation, &track, 3), Some(Interpolation::Ease));
    let mut frames = Keyframes { rotation: track, ..Default::default() };
    frames.set(Rotation, 40, Value::One(90.0));
    assert_eq!(interpolation(Rotation, &frames.rotation, 3), Some(Interpolation::Ease));
    interpolate(Rotation, &mut keys(&[(3, 1.0)]), 0, Interpolation::Ease);
}

#[test]
fn a_smooth_position_does_not_slow_down_on_its_way() {
    let mut track: Vec<_> = [(0, pt(0.0, 0.0)), (10, pt(0.5, 0.0)), (20, pt(1.0, 0.5))].map(|(at, p)| Keyframe::new(at, Value::Two(p))).into();
    interpolate(Position, &mut track, 1, Interpolation::Smooth);
    let step = |t: f64| (value_at(Position, &track, t + 0.1).unwrap().pt() - value_at(Position, &track, t).unwrap().pt()).len();
    assert!((step(9.8) / step(10.1) - 1.0).abs() < 0.1, "{} {}", step(9.8), step(10.1));
}

#[test]
fn moved_keyframes_replace_only_those_they_land_on() {
    let overlays = vec![Overlay { start: 4, keyframes: Keyframes { rotation: keys(&[(0, 0.0), (5, 50.0), (9, 90.0)]), ..Default::default() }, ..layer(1) }, Overlay { locked: true, keyframes: Keyframes { rotation: keys(&[(4, 1.0)]), ..Default::default() }, ..layer(2) }];
    let p = Project { overlays, ..Default::default() };
    let key = |layer, frame| KeyRef { layer, property: Rotation, frame };
    let moving = Moving::new(&p, &[key(1, 4), key(2, 4), key(1, 77)]);
    assert_eq!(moving.keys, [key(1, 4)]);
    let after = |by: i64| {
        let (layers, keys) = moving.to(by, &|_, v| v.plus(Value::One(1.0)));
        assert_eq!((layers.len(), keys), (1, vec![key(1, 4 + by)]));
        layers[0].keyframes.rotation.iter().map(|k| (k.at, k.value.get(0))).collect::<Vec<_>>()
    };
    assert_eq!(after(5), [(5, 1.0), (9, 90.0)]);
    assert_eq!(after(7), [(5, 50.0), (7, 1.0), (9, 90.0)]);
}

#[test]
fn keyframes_stay_at_their_frames_when_a_layer_is_cut_or_trimmed() {
    let whole = Overlay { start: 3, fps: 12.0, keyframes: Keyframes { rotation: keys(&[(0, 0.0), (20, 100.0)]), ..Default::default() }, ..layer(1) };
    let mut left = whole.clone();
    let right = left.cut(15, 12.0).unwrap();
    let mut late = whole.clone();
    late.trim(Some(9), None, 12.0);
    let path = Overlay { kind: Kind::Path, path: Some(MotionPath { ticks: 12, ..Default::default() }), ..whole.clone() };
    let mut short = path.clone();
    short.trim(Some(7), None, 12.0);
    assert_eq!((late.start, short.start), (9, 7));
    for t in 0..40 {
        for o in [&left, &right, &late, &short] {
            assert_eq!(o.value(Rotation, t as f64), whole.value(Rotation, t as f64), "{t}");
        }
    }
}

fn family() -> Project {
    let mut p = Project { overlays: vec![layer(1), layer(2), layer(3)], next_id: 9, ..Default::default() };
    let [a, b, c] = &mut p.overlays[..] else { panic!() };
    (a.center, a.scale, a.rotation) = (pt(0.5, 0.3), pt(0.5, 0.5), 30.0);
    a.keyframes.rotation = keys(&[(0, 30.0), (10, 120.0)]);
    a.keyframes.position = vec![Keyframe::new(0, Value::Two(pt(0.5, 0.3))), Keyframe::new(10, Value::Two(pt(1.0, 0.8)))];
    (b.center, b.scale, b.rotation) = (pt(1.2, 0.6), pt(0.3, 0.3), -20.0);
    b.keyframes.rotation = keys(&[(0, 0.0), (10, 45.0)]);
    (c.center, c.scale) = (pt(0.2, 0.9), pt(0.1, 0.1));
    p
}

#[test]
fn a_child_does_not_jump_and_then_follows() {
    let mut p = family();
    let before = [2, 3].map(|id| seen(&p, id, 4));
    p.set_parent(3, Some(2), 4);
    p.set_parent(2, Some(1), 4);
    for (id, before) in [2, 3].into_iter().zip(before) {
        assert!(seen(&p, id, 4).into_iter().zip(before).all(|(a, b)| near(a, b)), "{id}");
    }
    // What is fixed to the parent stays at the same place of it.
    let of_parent = |p: &Project, t: i64| p.matrix_of(p.overlay(1).unwrap(), t as f64).inverse().apply(p.matrix_of(p.overlay(2).unwrap(), t as f64).apply(HOME));
    assert!(near(of_parent(&p, 0), of_parent(&p, 9)));
    // It turns with it, and by itself: 9 degrees a frame and 4.5.
    let turn = |p: &Project, t: i64| { let x = p.matrix_of(p.overlay(2).unwrap(), t as f64).x; x.y.atan2(x.x).to_degrees() };
    assert!((turn(&p, 4) - turn(&p, 3) - 13.5).abs() < 0.05);
    // Free again it stays where it is then.
    let here = seen(&p, 3, 8);
    p.set_parent(3, None, 8);
    assert!(seen(&p, 3, 8).into_iter().zip(here).all(|(a, b)| near(a, b)));
}

#[test]
fn deleting_a_parent_leaves_its_children_in_place() {
    let mut p = family();
    p.set_parent(3, Some(2), 0);
    p.set_parent(2, Some(1), 0);
    let here = seen(&p, 3, 6);
    p.delete_overlay(2, 6);
    assert_eq!(p.overlay(3).unwrap().parent, Some(1));
    assert!(seen(&p, 3, 6).into_iter().zip(here).all(|(a, b)| near(a, b)));
}

#[test]
fn what_follows_a_path_goes_along_it() {
    let mut p = Project { overlays: vec![layer(1)], ..Default::default() };
    let path = MotionPath { ticks: 11, anchors: vec![Anchor::corner(pt(0.2, 0.2)), Anchor::corner(pt(1.2, 0.2))], ..Default::default() };
    p.overlays.push(Overlay { kind: Kind::Path, start: 5, path: Some(path), ..layer(2) });
    let first = seen(&p, 1, 0)[0];
    p.set_parent(1, Some(2), 5);
    let gone = |t: i64| seen(&p, 1, t)[0] - first;
    assert!(near(gone(0), pt(0.0, 0.0)) && near(gone(5), pt(0.0, 0.0)) && near(gone(10), pt(0.5, 0.0)) && near(gone(60), pt(1.0, 0.0)));
}

#[test]
fn nothing_follows_itself() {
    let mut p = family();
    p.overlays.push(Overlay { kind: Kind::Sound, ..layer(4) });
    p.overlays.push(Overlay { angle: 3, ..layer(5) });
    p.set_parent(2, Some(1), 0);
    p.set_parent(3, Some(2), 0);
    assert_eq!(p.cannot_follow(1, 3), Some("Layer 3 already follows Layer 1".into()));
    for (child, parent) in [(1, 1), (1, 2), (1, 4), (4, 1), (1, 5), (1, 99)] {
        assert!(p.cannot_follow(child, parent).is_some(), "{child} {parent}");
    }
    assert_eq!(p.cannot_follow(3, 1), None);
    // A file may say so all the same.
    p.overlays[0].parent = Some(3);
    let _ = p.matrix_of(&p.overlays[0], 0.0);
    p.sanitize();
    let parents: Vec<_> = p.overlays.iter().map(|o| o.parent).collect();
    assert_eq!(parents, [None, Some(1), Some(2), None, None]);
}

#[test]
fn moving_the_anchor_moves_no_picture() {
    let mut p = family();
    p.set_parent(2, Some(1), 0);
    let before = seen(&p, 2, 0);
    p.set_anchor(2, pt(0.3, -0.5), 0);
    assert!(seen(&p, 2, 0).into_iter().zip(before).all(|(a, b)| near(a, b)));
    // It turns around it.
    let at = |t: i64| p.matrix_of(p.overlay(2).unwrap(), t as f64).apply(HOME + pt(0.3, -0.5));
    let parent = |t: i64| p.matrix_of(p.overlay(1).unwrap(), t as f64).inverse().apply(at(t));
    assert!(near(parent(0), parent(9)));
}

#[test]
fn a_keyframe_after_a_rounded_end_changes_nothing() {
    let mut frames = Keyframes { position: vec![Keyframe::new(5, Value::Two(pt(0.0, 0.0))), Keyframe::new(10, Value::Two(pt(1.0, 0.0)))], ..Default::default() };
    for k in &mut frames.position {
        (k.h_in, k.h_out) = (pt(-0.2, 0.1), pt(0.2, -0.1));
    }
    let before = frames.clone();
    frames.insert(Position, 20);
    frames.insert(Position, 0);
    for t in 0..25 {
        let [a, b] = [&before, &frames].map(|f| value_at(Position, &f.position, t as f64).unwrap().pt());
        assert!(near(a, b), "{t}: {a:?} {b:?}");
    }
}

#[test]
fn what_overshoots_stays_possible() {
    let mut o = layer(1);
    o.keyframes.opacity = keys(&[(0, 0.0), (10, 1.0)]);
    o.keyframes.opacity[0].easing = Easing::Custom([0.3, -1.0, 0.3, 2.0]);
    assert!((0..=100).all(|t| (0.0..=1.0).contains(&o.value(Opacity, t as f64 / 10.0).get(0))));
}

#[test]
fn turning_with_a_parent_makes_no_full_turns() {
    let mut p = family();
    p.overlays[1].rotation = 200.0;
    p.overlays[0].keyframes.rotation = keys(&[(0, -170.0)]);
    p.set_parent(2, Some(1), 0);
    assert!(p.overlays[1].rotation.abs() < 360.0);
}

#[test]
fn odd_values_become_usable() {
    let text = r#"{"overlays":[{"id":1,"count":3,"parent":1,"anchor":[1e9,0],"keyframes":{
        "scale":[{"at":5,"value":0.5},{"at":1,"value":[2,900]},{"at":5,"value":3}],
        "rotation":[{"at":0,"value":[7,8],"h_in":[1,1],"easing":{"custom":[0,1e9,1,0]}}]}},
        {"id":2,"kind":"sound","keyframes":{"scale":[{"at":0,"value":1}]}}]}"#;
    let mut p: Project = serde_json::from_str(text).unwrap();
    p.sanitize();
    let (o, sound) = (&p.overlays[0], &p.overlays[1]);
    assert_eq!((o.parent, o.anchor, sound.keyframes.is_empty()), (None, pt(10.0, 0.0), true));
    assert_eq!(o.keyframes.scale.iter().map(|k| (k.at, k.value)).collect::<Vec<_>>(), [(1, Value::Two(pt(2.0, 50.0))), (5, Value::Two(pt(0.5, 0.5)))]);
    assert_eq!((o.keyframes.rotation[0].value, o.keyframes.rotation[0].h_in), (Value::One(7.0), Pt::default()));
}
