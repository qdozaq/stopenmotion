//! Compares hundreds of drawn pictures and counts false alarms and misses. To see the table, with
//! more rounds or others: `ROUNDS=400 SEED=2 cargo test --release --test scenes -- --nocapture`
//! `ONLY=arm` plays only what has that in its name.

mod scene;

use scene::{Arm, Dice, Light, Scene, Set, Thing};
use std::f32::consts::TAU;
use stopenmotion_watch::{Change, Look, Note, compare};

const SIZES: [(u32, u32); 5] = [(1280, 720), (1920, 1080), (640, 480), (1000, 750), (424, 240)];
const SETS: [Set; 6] =
    [Set::Textured, Set::Sparse, Set::Plain, Set::Stripes, Set::Bricks, Set::Studio];

/// Sets up a round: what is before, and what is now.
type Setup = fn(&mut Dice, &mut Scene, &mut Scene);

fn moves(d: &mut Dice, thing: &mut Thing) {
    let (far, way) = (d.range(0.004, 0.06), d.range(0.0, TAU));
    thing.at.0 += far * way.cos();
    thing.at.1 += far * way.sin();
}

/// Puts the same puppet in both.
fn puppet(d: &mut Dice, before: &mut Scene, now: &mut Scene, from: f32, to: f32) {
    let share = d.range(from, to);
    let thing = Thing::puppet(d, before.wide, share);
    before.things.push(thing);
    now.things.push(thing);
}

/// Puts the same puppet in both, cut off by the lower edge as in a close-up.
fn close_up(d: &mut Dice, before: &mut Scene, now: &mut Scene) {
    puppet(d, before, now, 0.12, 0.45);
    let thing = &mut before.things[0];
    thing.at.1 = 1.0 - thing.size.1 * d.range(-0.1, 0.5);
    now.things[0] = *thing;
}

fn replaced(d: &mut Dice, wide: f32, thing: &mut Thing) {
    let share = thing.size.0 * thing.size.1 * 3.5 / wide * d.range(0.75, 1.3);
    *thing = Thing { at: thing.at, ..Thing::puppet(d, wide, share) };
}

fn bump(d: &mut Dice, scene: &mut Scene, from: f32, to: f32) {
    let (far, way) = (d.range(from, to) * scene.wide, d.range(0.0, TAU));
    scene.bump = (far * way.cos(), far * way.sin());
}

fn brighter(d: &mut Dice, from: f32, to: f32) -> f32 {
    if d.chance(0.5) { 1.0 + d.range(from, to) } else { 1.0 - d.range(from, to) }
}

fn lamp(d: &mut Dice, scene: &mut Scene, soft: f32) {
    let at = (scene.wide * d.range(0.4, 0.6), d.range(0.4, 0.6));
    scene.light.part = Some((brighter(d, 0.18, 0.4), at, d.range(0.0, TAU), soft));
    if d.chance(0.5) {
        // Lamps are warmer or cooler than the day.
        let warm = d.range(-0.12, 0.12);
        scene.light.part_tint = (1.0 + warm, 1.0 - warm);
    }
}

fn arm(d: &mut Dice, scene: &mut Scene, edge: u64) {
    scene.arm = Some(Arm::new(d, scene.wide, edge));
}

const QUIET: &[Note] = &[Note::Moved, Note::Intruder, Note::Light];
const NOT_LIGHT: &[Note] = &[Note::Moved, Note::Intruder];
const NOT_MOVED: &[Note] = &[Note::Moved];

/// Name, the note it should give, notes that would be false alarms, and how to set it up.
const CASES: &[(&str, Option<Note>, &[Note], Setup)] = &[
    ("nothing happens", None, QUIET, |d, a, b| puppet(d, a, b, 0.02, 0.35)),
    ("small puppet moves", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.02, 0.12);
        moves(d, &mut b.things[0]);
    }),
    ("large puppet moves", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.12, 0.35);
        moves(d, &mut b.things[0]);
    }),
    ("puppet turns", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.02, 0.35);
        b.things[0].angle += d.sign() * d.range(0.05, 0.8);
    }),
    ("puppet is replaced", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.02, 0.35);
        replaced(d, a.wide, &mut b.things[0]);
    }),
    ("puppet appears", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.02, 0.35);
        a.things.clear();
    }),
    ("puppet goes", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.02, 0.35);
        b.things.clear();
    }),
    ("arm-sized puppet appears", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.08, 0.2);
        a.things.clear();
    }),
    ("several move", None, QUIET, |d, a, b| {
        for i in 0..2 + d.roll() as usize % 4 {
            puppet(d, a, b, 0.02, 0.09);
            moves(d, &mut b.things[i]);
        }
    }),
    ("several move alike", None, QUIET, |d, a, b| {
        let (x, y) = (d.range(0.01, 0.05) * d.sign(), d.range(-0.01, 0.01));
        for i in 0..2 + d.roll() as usize % 3 {
            puppet(d, a, b, 0.02, 0.09);
            b.things[i].at.0 += x;
            b.things[i].at.1 += y;
        }
    }),
    ("close-up moves", None, QUIET, |d, a, b| {
        close_up(d, a, b);
        moves(d, &mut b.things[0]);
    }),
    ("close-up turns", None, QUIET, |d, a, b| {
        close_up(d, a, b);
        b.things[0].angle += d.sign() * d.range(0.05, 0.4);
    }),
    ("close-up is replaced", None, QUIET, |d, a, b| {
        close_up(d, a, b);
        replaced(d, a.wide, &mut b.things[0]);
    }),
    ("backdrop scrolls", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        b.scroll = d.sign() * d.range(0.003, 0.05);
    }),
    ("dark, puppet moves", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.02, 0.35);
        moves(d, &mut b.things[0]);
        let dark = d.range(0.03, 0.25);
        a.light.all *= dark;
        b.light.all *= dark;
    }),
    ("scene is cut", None, QUIET, |d, a, b| {
        let set = SETS[d.roll() as usize % SETS.len()];
        *b = Scene::new(d, set, a.wide);
        puppet(d, &mut b.clone(), b, 0.02, 0.3);
    }),
    ("arm goes away", None, QUIET, |d, a, _| {
        let edge = d.roll() % 4;
        arm(d, a, edge);
    }),
    ("white balance drifts", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.02, 0.35);
        moves(d, &mut b.things[0]);
        b.light.tint = (brighter(d, 0.02, 0.1), brighter(d, 0.02, 0.1));
    }),
    ("arm-shaped puppet moves", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.04, 0.35);
        let long = Thing { size: (d.range(0.2, 0.32), d.range(0.07, 0.11)), ..a.things[0] };
        a.things[0] = Thing { at: (a.wide / 2.0, 0.5), ..long };
        b.things[0] = a.things[0];
        moves(d, &mut b.things[0]);
        b.things[0].angle += d.range(-0.3, 0.3);
    }),
    ("light drifts up to 4 %", None, QUIET, |d, a, b| {
        puppet(d, a, b, 0.02, 0.35);
        b.light.all *= brighter(d, 0.0, 0.02);
    }),
    ("tiny bump 0.15-0.4 %", Some(Note::Moved), &[Note::Intruder, Note::Light], |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        bump(d, b, 0.0015, 0.004);
    }),
    ("bump 0.4-3 %", Some(Note::Moved), &[Note::Intruder, Note::Light], |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        bump(d, b, 0.004, 0.03);
    }),
    ("bump 3-10 %", Some(Note::Moved), &[Note::Intruder, Note::Light], |d, _, b| bump(d, b, 0.03, 0.1)),
    ("bump, puppet moves", Some(Note::Moved), &[Note::Intruder, Note::Light], |d, a, b| {
        puppet(d, a, b, 0.05, 0.3);
        moves(d, &mut b.things[0]);
        bump(d, b, 0.003, 0.03);
    }),
    ("bump and light", Some(Note::Moved), &[Note::Intruder], |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        bump(d, b, 0.003, 0.03);
        b.light.all *= brighter(d, 0.05, 0.4);
    }),
    ("bump that turns", Some(Note::Moved), &[Note::Intruder, Note::Light], |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        bump(d, b, 0.003, 0.03);
        b.turn = d.range(-0.02, 0.02);
    }),
    ("light 10-40 %", Some(Note::Light), NOT_LIGHT, |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        b.light.all *= brighter(d, 0.1, 0.4);
    }),
    ("light, puppet moves", Some(Note::Light), NOT_LIGHT, |d, a, b| {
        puppet(d, a, b, 0.05, 0.35);
        moves(d, &mut b.things[0]);
        b.light.all *= brighter(d, 0.1, 0.4);
    }),
    ("lamp on half, soft", Some(Note::Light), NOT_LIGHT, |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        let soft = d.range(0.2, 0.8);
        lamp(d, b, soft);
    }),
    ("shadow on half, sharp", Some(Note::Light), NOT_LIGHT, |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        let soft = d.range(0.002, 0.05);
        lamp(d, b, soft);
    }),
    ("arm from the left", Some(Note::Intruder), NOT_MOVED, |d, _, b| arm(d, b, 0)),
    ("arm from above", Some(Note::Intruder), NOT_MOVED, |d, _, b| arm(d, b, 1)),
    ("arm from the right", Some(Note::Intruder), NOT_MOVED, |d, _, b| arm(d, b, 2)),
    ("arm from below", Some(Note::Intruder), NOT_MOVED, |d, _, b| arm(d, b, 3)),
    ("arm at a puppet", Some(Note::Intruder), NOT_MOVED, |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        moves(d, &mut b.things[0]);
        b.light.all *= brighter(d, 0.0, 0.08);
        let edge = d.roll() % 4;
        arm(d, b, edge);
    }),
    ("arm of the same grey", Some(Note::Intruder), NOT_MOVED, |d, _, b| {
        let edge = d.roll() % 4;
        arm(d, b, edge);
        b.hide_arm();
    }),
    ("same grey, at a puppet", Some(Note::Intruder), NOT_MOVED, |d, a, b| {
        puppet(d, a, b, 0.02, 0.2);
        moves(d, &mut b.things[0]);
        let edge = d.roll() % 4;
        arm(d, b, edge);
        b.hide_arm();
    }),
];

/// How often each must be noticed at least, in % over all kinds of sets.
const LEAST_RIGHT: &[(&str, f32)] = &[
    ("tiny bump 0.15-0.4 %", 40.0),
    ("bump 0.4-3 %", 60.0),
    ("bump 3-10 %", 25.0),
    ("bump, puppet moves", 45.0),
    ("bump and light", 55.0),
    ("bump that turns", 30.0),
    ("light 10-40 %", 95.0),
    ("light, puppet moves", 70.0),
    ("lamp on half, soft", 85.0),
    ("shadow on half, sharp", 75.0),
    ("arm from the left", 70.0),
    ("arm from above", 85.0),
    ("arm from the right", 70.0),
    ("arm from below", 80.0),
    ("arm at a puppet", 70.0),
    ("arm of the same grey", 70.0),
    ("same grey, at a puppet", 60.0),
];

struct Round {
    set: Set,
    change: Change,
    seed: u64,
    /// How far everything really moved, in shares of the width, and how the light really changed.
    bump: (f32, f32),
    light: f32,
    /// Whether nearly all of the arm has another colour than what is behind it.
    stands_out: bool,
}

/// One round: draws both pictures as a webcam would show them, and compares.
fn round(seed: u64, set: Set, setup: Setup) -> Round {
    let mut d = Dice(seed);
    let (w, h) = SIZES[d.roll() as usize % SIZES.len()];
    let mut before = Scene::new(&mut d, set, w as f32 / h as f32);
    let mut now = before.clone();
    setup(&mut d, &mut before, &mut now);
    // Exposure and white balance never stay quite the same.
    let far = if d.chance(0.3) { 0.06 } else { 0.015 };
    let (red, blue) = now.light.tint;
    let tint = (red * d.range(1.0 - far, 1.0 + far), blue * d.range(1.0 - far, 1.0 + far));
    now.light = Light { all: now.light.all * d.range(0.98, 1.02), tint, ..now.light };
    let noise = d.range(2.0, 6.0);
    let a = Look::of(w, h, 4, &before.draw(w, h, noise, &mut d));
    let b = Look::of(w, h, 4, &now.draw(w, h, noise, &mut d));
    let bump = (now.bump.0 / now.wide, now.bump.1 / now.wide);
    let stands_out = now.arm.is_some() && now.arm_stands_out(&before) > 0.9;
    let light = now.light.all / before.light.all - 1.0;
    Round { set, change: compare(&a, &b), seed, bump, light, stands_out }
}

/// Plays rounds with a set of each kind, on all processors.
fn play(count: u64, seed: u64, setup: Setup) -> Vec<Round> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() as u64);
    std::thread::scope(|scope| {
        let play = |thread| {
            move || {
                let mine = (0..count * SETS.len() as u64).filter(move |i| i % threads == thread);
                mine.map(|i| round((seed << 32) + i, SETS[i as usize % SETS.len()], setup)).collect::<Vec<_>>()
            }
        };
        let all: Vec<_> = (0..threads).map(|t| scope.spawn(play(t))).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    })
}

fn setting(name: &str, usual: u64) -> u64 {
    std::env::var(name).ok().and_then(|n| n.parse().ok()).unwrap_or(usual)
}

/// The value that this share of the values does not exceed.
fn at_share(mut values: Vec<f32>, share: f32) -> f32 {
    values.sort_by(f32::total_cmp);
    values.get(((values.len() as f32 - 1.0) * share) as usize).copied().unwrap_or(0.0)
}

#[test]
fn false_alarms_and_misses() {
    let (count, seed) = (setting("ROUNDS", 10), setting("SEED", 0));
    println!("Per kind of set: % right / % false alarms, {count} rounds each");
    println!("{:26}{}", "", SETS.map(|s| format!("{:>14}", format!("{s:?}"))).concat());
    let (mut alarms, mut quiet, mut missed) = (0, 0, Vec::new());
    let (mut moves_off, mut lights_off, mut arms) = (Vec::new(), Vec::new(), Vec::new());
    for (case, &(name, right, wrong, setup)) in CASES.iter().enumerate() {
        if !std::env::var("ONLY").map_or(true, |only| name.contains(&only)) {
            continue;
        }
        let rounds = play(count, seed * 1000 + case as u64, setup);
        let is_wrong = |r: &Round| r.change.note().is_some_and(|n| wrong.contains(&n));
        let share = |of: &dyn Fn(&Round) -> bool, is: &dyn Fn(&Round) -> bool| {
            let rounds: Vec<_> = rounds.iter().filter(|r| of(r)).collect();
            100.0 * rounds.iter().filter(|r| is(r)).count() as f32 / rounds.len() as f32
        };
        let is_right = |r: &Round| r.change.note() == right;
        let row = SETS.map(|set| {
            let of = |r: &Round| r.set == set;
            format!("{:>7.1} /{:>5.1}", share(&of, &is_right), share(&of, &is_wrong))
        });
        println!("{name:26}{}", row.concat());
        if right == Some(Note::Intruder) {
            let row = SETS.map(|set| {
                let share = share(&|r: &Round| r.set == set && r.stands_out, &is_right);
                format!("{share:>7.1}       ")
            });
            println!("  where it stands out     {}", row.concat());
            arms.extend(rounds.iter().filter(|r| r.stands_out).map(is_right));
        }
        for r in rounds.iter().filter(|r| is_wrong(r)) {
            println!("  false alarm: {:?} {:#x} {:?}", r.set, r.seed, r.change);
        }
        match right {
            None => {
                quiet += rounds.len();
                alarms += rounds.iter().filter(|r| is_wrong(r)).count();
            }
            Some(_) => {
                let least = LEAST_RIGHT.iter().find(|l| name.starts_with(l.0)).unwrap().1;
                let all = share(&|_| true, &is_right);
                if all < least {
                    missed.push(format!("{name}: {all} % right"));
                }
            }
        }
        if ["tiny bump 0.15-0.4 %", "bump 0.4-3 %", "bump and light"].contains(&name) {
            for r in rounds.iter().filter(|r| r.set == Set::Textured) {
                let off = r.change.moved.map(|(x, y)| (x - r.bump.0).hypot(y - r.bump.1));
                moves_off.extend(off);
            }
        }
        if ["light 10-40 %", "light, puppet moves"].contains(&name) {
            let noted = rounds.iter().filter(|r| r.change.note() == right);
            lights_off.extend(noted.map(|r| (r.change.light - r.light).abs()));
        }
    }
    println!("{alarms} false alarms in {quiet} rounds that should be quiet");
    let noticed = 100.0 * arms.iter().filter(|a| **a).count() as f32 / arms.len() as f32;
    println!("{noticed:.1} % of {} arms that stand out are noticed", arms.len());
    let of = |v: &Vec<f32>| [0.5, 0.95, 1.0].map(|s| at_share(v.clone(), s) * 100.0);
    println!("Movement of textured sets is off by {:.3?} % of the width (middle, 95 %, worst)", of(&moves_off));
    println!("Light is off by {:.1?} % (middle, 95 %, worst)", of(&lights_off));
    assert!(alarms * 200 <= quiet, "{alarms} false alarms in {quiet}");
    assert!(arms.is_empty() || noticed > 80.0, "{noticed} % of arms");
    assert!(missed.is_empty(), "{missed:?}");
    assert!(at_share(moves_off, 0.95) < 0.001);
    assert!(at_share(lights_off, 0.95) < 0.05);
}

/// How long it takes: `cargo test --release --test scenes -- --ignored --nocapture`
#[test]
#[ignore = "only means something on a quiet machine, in a release build"]
fn timing() {
    let mut d = Dice(1);
    let mut before = Scene::new(&mut d, Set::Textured, 16.0 / 9.0);
    let mut now = before.clone();
    puppet(&mut d, &mut before, &mut now, 0.1, 0.2);
    bump(&mut d, &mut now, 0.01, 0.02);
    let mut draw = |s: &Scene| s.draw(1920, 1080, 4.0, &mut d);
    let (before, now) = (draw(&before), draw(&now));
    let middle = |f: &dyn Fn()| {
        let time = |_| {
            let start = std::time::Instant::now();
            f();
            start.elapsed().as_secs_f32() * 1000.0
        };
        at_share((0..200).map(time).collect(), 0.5)
    };
    let rgb: Vec<u8> = now.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let look = |channels, pixels: &[u8]| {
        std::hint::black_box(Look::of(1920, 1080, channels, pixels));
    };
    let (a, b) = (Look::of(1920, 1080, 4, &before), Look::of(1920, 1080, 4, &now));
    println!("Look::of 1920x1080 RGBA: {:.2} ms", middle(&|| look(4, &now)));
    println!("Look::of 1920x1080 RGB: {:.2} ms", middle(&|| look(3, &rgb)));
    let run = |b: &Look| {
        std::hint::black_box(compare(&a, b));
    };
    println!("compare, camera moved: {:.2} ms", middle(&|| run(&b)));
    println!("compare, nothing changed: {:.2} ms", middle(&|| run(&a)));
}
