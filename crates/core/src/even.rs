//! Evening out brightness: how much brighter or darker to show each frame so that small changes
//! in exposure or lighting do not flicker, while fades and cuts stay as they are.
//!
//! Frames are compared with the one before at the same places in the picture. The middle one of
//! those differences is what happened to the light: most of an animation set stands still, so
//! whatever moves is outvoted. (An average would dim the set whenever something white walks in.)

/// Brightness is measured on a grid of this many columns and rows.
pub const GRID: (usize, usize) = (64, 36);

/// How far around a frame to look, in frames. Further leaves less flicker but blurs quick fades.
const REACH: usize = 12;
/// Changes from one frame to the next beyond this factor (as a logarithm) are meant to be there.
const LARGEST_STEP: f32 = 0.5;
/// Two frames whose places differ by more than this from each other's trend show different scenes.
const SCENE_CHANGE: f32 = 0.2;

/// What to multiply each frame's pixel values by. `levels` has the brightness (0 to 255) of each
/// frame at the places of the grid, or None for a frame that could not be measured.
pub fn gains(levels: &[Option<&[f32]>]) -> Vec<f32> {
    let mut gains = vec![1.0; levels.len()];
    // Frames of one scene, with the logarithm of how bright the light is compared to its start.
    let mut scene: Vec<(usize, f32)> = Vec::new();
    let mut last: Option<&[f32]> = None;
    for (i, level) in levels.iter().enumerate() {
        let Some(level) = *level else { continue };
        let light = scene.last().map_or(0.0, |s| s.1);
        match last.map_or(Some(0.0), |last| step(last, level)) {
            Some(step) => scene.push((i, light + step)),
            None => {
                even_out(&scene, &mut gains);
                scene = vec![(i, 0.0)];
            }
        }
        last = Some(level);
    }
    even_out(&scene, &mut gains);
    gains
}

/// How much the light changed between two frames; None if they show different scenes.
fn step(a: &[f32], b: &[f32]) -> Option<f32> {
    // Near black there is only noise, and white has lost how bright it was.
    let usable = 10.0..=245.0;
    let mut changes: Vec<f32> = a
        .iter()
        .zip(b)
        .filter(|(a, b)| usable.contains(*a) && usable.contains(*b))
        .map(|(a, b)| (b / a).ln())
        .collect();
    if changes.len() < a.len() / 20 {
        return Some(0.0);
    }
    let middle = median(&mut changes);
    changes.iter_mut().for_each(|c| *c = (*c - middle).abs());
    (middle.abs() <= LARGEST_STEP && median(&mut changes) <= SCENE_CHANGE).then_some(middle)
}

fn median(values: &mut [f32]) -> f32 {
    let half = values.len() / 2;
    *values.select_nth_unstable_by(half, f32::total_cmp).1
}

/// Sets the gains that put the frames of one scene on a smooth curve.
fn even_out(scene: &[(usize, f32)], gains: &mut [f32]) {
    for (at, (frame, light)) in scene.iter().enumerate() {
        let from = at.saturating_sub(REACH);
        let near = &scene[from..scene.len().min(at + REACH + 1)];
        // A line through the frames around this one, the nearest counting most. A plain average
        // would bend the start and end of a fade.
        let (mut sum, mut x, mut y, mut xx, mut xy) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for (i, (_, light)) in near.iter().enumerate() {
            let away = (from + i) as f32 - at as f32;
            let weight = (1.0 - (away / (REACH + 1) as f32).powi(2)).powi(2);
            sum += weight;
            x += weight * away;
            y += weight * light;
            xx += weight * away * away;
            xy += weight * away * light;
        }
        // With few frames a slope is as likely flicker as fade, so it takes some to earn one.
        const DOUBT: f32 = 15.0;
        let slope = (xy - x * y / sum) / (xx - x * x / sum + DOUBT);
        let smooth = (y - slope * x) / sum;
        gains[*frame] = (smooth - light).clamp(-LARGEST_STEP, LARGEST_STEP).exp();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A textured set in light `light`, with something bright covering `cover` of it, moving.
    fn shot(seed: usize, i: usize, light: f32, cover: f32) -> Vec<f32> {
        let n = GRID.0 * GRID.1;
        let covered = (n as f32 * cover) as usize;
        (0..n)
            .map(|p| {
                let set = 50.0 + (p * (7919 + seed * 31) % 101) as f32;
                let thing = (p + n - (i * 97) % n) % n < covered;
                ((if thing { 200.0 } else { set }) * light).min(255.0)
            })
            .collect()
    }
    fn flicker(i: usize) -> f32 {
        1.0 + 0.12 * (((i * i * 7 + i * 5) % 19) as f32 / 9.0 - 1.0)
    }
    fn run(shots: &[Vec<f32>]) -> Vec<f32> {
        gains(&shots.iter().map(|s| Some(s.as_slice())).collect::<Vec<_>>())
    }
    /// Largest change between neighbours, as a fraction.
    fn worst(lights: impl IntoIterator<Item = f32>) -> f32 {
        let lights: Vec<f32> = lights.into_iter().collect();
        lights.windows(2).map(|w| (w[1] / w[0] - 1.0).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn flicker_goes_even_while_things_move() {
        let shots: Vec<_> = (0..40).map(|i| shot(1, i, flicker(i), 0.25)).collect();
        let before = worst((0..40).map(flicker));
        let after = worst(run(&shots).iter().enumerate().map(|(i, g)| flicker(i) * g));
        assert!(before > 0.15 && after < 0.02, "{before} -> {after}");
    }

    #[test]
    fn something_white_walking_in_changes_nothing() {
        let shots: Vec<_> = (0..20).map(|i| shot(1, i, 1.0, i as f32 * 0.02)).collect();
        for g in run(&shots) {
            assert!((g - 1.0).abs() < 0.01, "{g}");
        }
    }

    #[test]
    fn a_fade_stays_a_fade() {
        let light = |i: usize| 1.0 - 0.02 * i as f32;
        let gains = run(&(0..30).map(|i| shot(1, i, light(i), 0.1)).collect::<Vec<_>>());
        let ratio = (light(29) * gains[29]) / (light(0) * gains[0]);
        assert!((ratio / light(29) - 1.0).abs() < 0.08, "{ratio}");
        assert!(gains[8..22].iter().all(|g| (g - 1.0).abs() < 0.02), "{gains:?}");
    }

    #[test]
    fn cuts_and_switched_lights_are_kept() {
        let cut: Vec<_> = (0..20).map(|i| shot(if i < 10 { 1 } else { 2 }, 0, 1.0, 0.0)).collect();
        let switched: Vec<_> = (0..20).map(|i| shot(1, 0, if i < 10 { 0.5 } else { 1.0 }, 0.0)).collect();
        for shots in [cut, switched] {
            assert!(run(&shots).iter().all(|g| (g - 1.0).abs() < 1e-3));
        }
    }

    #[test]
    fn short_dark_and_missing_are_safe() {
        assert!(gains(&[]).is_empty());
        assert_eq!(gains(&[None, None]), [1.0, 1.0]);
        let (a, b) = (shot(1, 0, 1.0, 0.0), shot(1, 0, 1.2, 0.0));
        assert_eq!(run(std::slice::from_ref(&a)), [1.0]);
        let two = gains(&[Some(&a), None, Some(&b)]);
        assert_eq!(two[1], 1.0);
        assert!((1.2 * two[2] / two[0] - 1.0).abs() < 0.05, "{two:?}");
        assert_eq!(run(&[vec![0.0; 2304], vec![3.0; 2304], vec![255.0; 2304]]), [1.0; 3]);
    }
}
