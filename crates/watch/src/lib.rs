//! Notices when something went wrong between two pictures of an animation: the camera was bumped,
//! the light changed, or an arm is in the way.
//!
//! The set stands still and fills most of the picture, so what most places agree on is what
//! happened to the camera and the light. Whatever is left over is the puppets, or an arm. When in
//! doubt nothing is reported: a false alarm disturbs more than a missed one.

/// The longer side of the copy to compare is at most this many pixels.
const LOOK_SIZE: usize = 480;
/// Pixels of a copy count in quarters of a level, so that averaging keeps some of what it gained.
const LEVEL: f32 = 4.0;

/// Smallest movement to report, in pixels of the copy. 0.5 of 480 is 0.1 %.
const SMALLEST_MOVE: f32 = 0.5;
/// What moved must be seen in three corners, each this share of the width and height
/// of all places that can be judged,
const CORNER: f32 = 0.27;
/// and in places this far apart, as a share of the width and of the height.
const SPAN: f32 = 0.87;
/// Light that changed less than this is not worth a note. Webcams drift by 0.02 on their own.
pub const NOTE_LIGHT: f32 = 0.07;
/// Colours that differ by more than this much, and this share of the brightness, are not the same.
const TONE: (f32, f32) = (6.0, 0.04);
/// An intruder covers at least and at most this share of the picture. More is another scene.
pub const INTRUDER_SHARE: std::ops::RangeInclusive<f32> = 0.05..=0.6;

/// A small grey copy of a picture, to compare.
#[derive(Clone)]
pub struct Look {
    /// Size of the picture it was made from. Only looks at pictures of the same size compare.
    size: (u32, u32),
    /// Grey.
    fine: Plane,
    /// Half the size of `fine`, to search for movement quickly.
    half: Plane,
    /// Red, green and blue at a third of the size of `fine`, to tell a hand from wood as bright.
    colour: [Plane; 3],
}

/// What changed from one picture to the next.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Change {
    /// How far the whole picture moved, as a fraction of its width: (right, down). None if it did
    /// not move, or if there is too little to see to tell.
    pub moved: Option<(f32, f32)>,
    /// How much brighter the unmoved scene is than before, 0.1 = 10 % brighter. If only part of it
    /// changed, the average. 0 when not clear.
    pub light: f32,
    /// Share of the picture, 0 to 1, that looks different after taking account of movement and light.
    pub different: f32,
    /// Whether what is different is one large thing that reaches in from an edge, as an arm does.
    pub intruder: bool,
}

/// Something to tell the animator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Note {
    /// The camera moved.
    Moved,
    /// Something large is in the picture.
    Intruder,
    /// The light changed.
    Light,
}

impl Change {
    /// The most important thing to say about this change, if any.
    pub fn note(&self) -> Option<Note> {
        if self.moved.is_some() {
            Some(Note::Moved)
        } else if self.intruder {
            // Before light, because an arm also casts a shadow.
            Some(Note::Intruder)
        } else {
            (self.light.abs() >= NOTE_LIGHT).then_some(Note::Light)
        }
    }
}

impl Look {
    /// From 8-bit RGB or RGBA pixels, row by row. `channels` is 3 or 4. Averages areas, so that
    /// noise goes away. Pixels that do not fit the size give a look that equals nothing.
    pub fn of(width: u32, height: u32, channels: usize, pixels: &[u8]) -> Look {
        let (w, h) = (width as usize, height as usize);
        let fits = w.checked_mul(h).and_then(|n| n.checked_mul(channels)) == Some(pixels.len());
        let (fine, colour) = match channels {
            3 if fits => shrunk::<3>(w, h, pixels),
            4 if fits => shrunk::<4>(w, h, pixels),
            _ => Default::default(),
        };
        Look { size: (width, height), half: fine.halved(), fine, colour }
    }

    /// What it would be without a movement of (x, y) pixels of `fine`, which is `fine` then.
    fn moved_back(&self, (x, y): (f32, f32), fine: Plane) -> Look {
        let coarse = (x / COARSE as f32, y / COARSE as f32);
        let colour = self.colour.each_ref().map(|c| c.moved_back(coarse));
        Look { size: self.size, fine, half: Plane::default(), colour }
    }
}

/// What changed from `before` to `now`. Nothing, if the pictures have different sizes.
pub fn compare(before: &Look, now: &Look) -> Change {
    if before.size != now.size || before.fine.px.is_empty() || now.fine.px.is_empty() {
        return Change::default();
    }
    let moved = movement(before, now);
    let shift = moved.as_ref().map(|m| m.0);
    let mut cells = match moved {
        Some((shift, fine)) => Cells::of(before, &now.moved_back(shift, fine), shift),
        None => Cells::of(before, now, (0.0, 0.0)),
    };
    let width = before.fine.width as f32;
    let (light, different, intruder) = cells.judge();
    Change { moved: shift.map(|(x, y)| (x / width, y / width)), light, different, intruder }
}

/// Grey or one colour of a picture.
#[derive(Clone, Default)]
struct Plane {
    width: usize,
    height: usize,
    px: Vec<i16>,
}

/// Pixels of `fine` along the side of one of `colour`.
const COARSE: usize = 3;

/// The grey copy and the coarser colours. Every pixel is the average of a square of whole pixels, so
/// that all get the same sharpness.
fn shrunk<const N: usize>(w: usize, h: usize, pixels: &[u8]) -> (Plane, [Plane; 3]) {
    let side = w.max(h).div_ceil(LOOK_SIZE).max(1);
    let (width, height) = (w / side, h / side);
    if width == 0 || height == 0 {
        return Default::default();
    }
    let mut fine = Plane { width, height, px: Vec::with_capacity(width * height) };
    let coarse = (width / COARSE, height / COARSE);
    let empty = || vec![0u32; coarse.0 * coarse.1];
    let mut totals = [empty(), empty(), empty()];
    let mut columns = vec![[0u32; 3]; width * side];
    let scale = LEVEL / (256 * side * side) as f32;
    for (y, rows) in pixels.chunks_exact(w * N * side).enumerate() {
        columns.fill([0; 3]);
        for row in rows.chunks_exact(w * N) {
            for (sum, p) in columns.iter_mut().zip(row.as_chunks::<N>().0) {
                *sum = [sum[0] + p[0] as u32, sum[1] + p[1] as u32, sum[2] + p[2] as u32];
            }
        }
        for (x, square) in columns.chunks_exact(side).enumerate() {
            let [r, g, b] = square.iter().fold([0; 3], |s, c| [s[0] + c[0], s[1] + c[1], s[2] + c[2]]);
            fine.px.push(((77 * r + 150 * g + 29 * b) as f32 * scale + 0.5) as i16);
            let at = (x / COARSE, y / COARSE);
            if at.0 < coarse.0 && at.1 < coarse.1 {
                let at = at.1 * coarse.0 + at.0;
                totals[0][at] += r;
                totals[1][at] += g;
                totals[2][at] += b;
            }
        }
    }
    let scale = LEVEL / (side * side * COARSE * COARSE) as f32;
    let colour = totals.map(|sums| {
        let px = sums.iter().map(|sum| (*sum as f32 * scale + 0.5) as i16).collect();
        Plane { width: coarse.0, height: coarse.1, px }
    });
    (fine, colour)
}

impl Plane {
    fn halved(&self) -> Plane {
        let (width, height) = (self.width / 2, self.height / 2);
        let px = (0..width * height)
            .map(|i| {
                let at = i / width * 2 * self.width + i % width * 2;
                let below = at + self.width;
                (self.px[at] + self.px[at + 1] + self.px[below] + self.px[below + 1] + 2) / 4
            })
            .collect();
        Plane { width, height, px }
    }

    /// The picture with a movement of (x, y) pixels undone. At the edges it repeats the last pixel.
    fn moved_back(&self, (x, y): (f32, f32)) -> Plane {
        let (left, top) = (x.floor(), y.floor());
        let (fx, fy) = (x - left, y - top);
        let weights = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
        let inside =
            |at: usize, by: f32, size: usize| (at as i32 + by as i32).clamp(0, size as i32 - 1) as usize;
        let mut px = Vec::with_capacity(self.px.len());
        for row in 0..self.height {
            let upper = &self.px[inside(row, top, self.height) * self.width..][..self.width];
            let lower = &self.px[inside(row, top + 1.0, self.height) * self.width..][..self.width];
            px.extend((0..self.width).map(|col| {
                let (a, b) = (inside(col, left, self.width), inside(col, left + 1.0, self.width));
                let around = [upper[a], upper[b], lower[a], lower[b]];
                let sum: f32 = around.iter().zip(weights).map(|(p, w)| *p as f32 * w).sum();
                (sum + 0.5) as i16
            }));
        }
        Plane { px, ..*self }
    }
}

/// How a square of one picture relates to a square of another, in levels.
#[derive(Clone, Copy, Default)]
struct Match {
    mean: (f32, f32),
    /// Variance of each, and how much they vary together.
    detail: (f32, f32),
    shared: f32,
}

impl Match {
    /// Squares of up to 30 pixels, or the sums overflow.
    fn of(a: &Plane, a_at: (usize, usize), b: &Plane, b_at: (usize, usize), side: usize) -> Match {
        let (mut sa, mut sb, mut saa, mut sbb, mut sab) = (0i32, 0i32, 0i32, 0i32, 0i32);
        for row in 0..side {
            let a = &a.px[(a_at.1 + row) * a.width + a_at.0..][..side];
            let b = &b.px[(b_at.1 + row) * b.width + b_at.0..][..side];
            for (&a, &b) in a.iter().zip(b) {
                let (a, b) = (a as i32, b as i32);
                sa += a;
                sb += b;
                saa += a * a;
                sbb += b * b;
                sab += a * b;
            }
        }
        let n = (side * side) as f64;
        let (ma, mb) = (sa as f64 / n, sb as f64 / n);
        let level = LEVEL as f64;
        let spread = |sum: i32, square: f64| ((sum as f64 / n - square) / (level * level)) as f32;
        Match {
            mean: ((ma / level) as f32, (mb / level) as f32),
            detail: (spread(saa, ma * ma), spread(sbb, mb * mb)),
            shared: spread(sab, ma * mb),
        }
    }

    /// What of the first square's detail the second does not explain, however the light changed.
    fn misfit(&self) -> f32 {
        let explained = self.shared.max(0.0).powi(2) / self.detail.1.max(1e-3);
        (self.detail.0 - explained).max(0.0)
    }
}

/// How far the whole picture moved, in pixels of `fine`, and `fine` with that undone.
fn movement(before: &Look, now: &Look) -> Option<((f32, f32), Plane)> {
    let long = before.half.width.max(before.half.height);
    let (side, reach) = (long / 16, long / 30);
    if side < 4 {
        return None;
    }
    let tiles = tiles(&before.half, side, reach + 1);
    let reach = reach as i32;
    let near = best_shift(&before.half, &now.half, &tiles, side, (0, 0), reach).0;

    let side = side * 2;
    let tiles: Vec<_> = tiles.iter().map(|(x, y)| (x * 2, y * 2)).collect();
    let near = (near.0 * 2, near.1 * 2);
    let (_, shift) = best_shift(&before.fine, &now.fine, &tiles, side, near, 2);
    if shift.0.hypot(shift.1) < SMALLEST_MOVE {
        return None;
    }
    let back = now.fine.moved_back(shift);
    agreed(&before.fine, &now.fine, &back, &tiles, side).then_some((shift, back))
}

/// Corners of squares that cover the picture, far enough from its edges to look `reach` around.
fn tiles(of: &Plane, side: usize, reach: usize) -> Vec<(usize, usize)> {
    let along = |size: usize| {
        let room = size.saturating_sub(2 * reach);
        let count = room / side;
        (0..count).map(move |i| reach + i * (room - side) / (count - 1).max(1))
    };
    along(of.height).flat_map(|y| along(of.width).map(move |x| (x, y))).collect()
}

/// The shift within `reach` of `around` that explains most tiles, whole and with its fraction.
fn best_shift(
    a: &Plane,
    b: &Plane,
    tiles: &[(usize, usize)],
    side: usize,
    around: (i32, i32),
    reach: i32,
) -> ((i32, i32), (f32, f32)) {
    // A tile counts by its share of unexplained detail, so that a bold puppet has no more say than
    // the set around it. This much detail, as a variance, may be noise.
    const FAINT: f32 = 4.0;
    let score = |x: i32, y: i32| {
        let to = |at: usize, by: i32| (at as i32 + by) as usize;
        let misfit = |&(tx, ty): &(usize, usize)| {
            let m = Match::of(a, (tx, ty), b, (to(tx, x), to(ty, y)), side);
            m.misfit() / (m.detail.0 + FAINT)
        };
        // In a repeating pattern many shifts fit alike; the smallest is the likely one.
        tiles.iter().map(misfit).sum::<f32>() + 1e-3 * tiles.len() as f32 * (x as f32).hypot(y as f32)
    };
    let width = 2 * reach + 1;
    let at = |i: i32| (around.0 - reach + i % width, around.1 - reach + i / width);
    let scores: Vec<f32> = (0..width * width).map(|i| score(at(i).0, at(i).1)).collect();
    let best = (0..scores.len()).min_by(|&i, &j| scores[i].total_cmp(&scores[j])).unwrap_or(0);
    // The bottom of a parabola through the best score and its neighbours.
    let fraction = |step: usize, place: i32| {
        if place == 0 || place == width - 1 {
            return 0.0;
        }
        let (low, mid, high) = (scores[best - step], scores[best], scores[best + step]);
        let bend = low - 2.0 * mid + high;
        if bend > 1e-6 { (0.5 * (low - high) / bend).clamp(-0.5, 0.5) } else { 0.0 }
    };
    let (x, y) = at(best as i32);
    let (fx, fy) = (fraction(1, best as i32 % width), fraction(width as usize, best as i32 / width));
    ((x, y), (x as f32 + fx, y as f32 + fy))
}

/// Whether nearly everything that shows movement moved along, in all parts of the picture. `back`
/// is `now` with the movement undone.
fn agreed(before: &Plane, now: &Plane, back: &Plane, tiles: &[(usize, usize)], side: usize) -> bool {
    let fits: Vec<(Match, Match)> =
        tiles.iter().map(|&t| (Match::of(before, t, now, t, side), Match::of(before, t, back, t, side))).collect();
    let mut left: Vec<f32> = fits.iter().map(|(stay, go)| stay.misfit().min(go.misfit())).collect();
    let noise = median(&mut left);
    let (mut moved, mut still, mut other) = (0, 0, 0);
    let mut corners = [false; 4];
    let (mut across, mut down) = ((1.0f32, 0.0f32), (1.0f32, 0.0f32));
    let (Some(first), Some(last)) = (tiles.first(), tiles.last()) else { return false };
    let place = |at: usize, first: usize, last: usize| (at - first) as f32 / (last - first).max(1) as f32;
    for ((stay, go), &(x, y)) in fits.iter().zip(tiles) {
        let gain = stay.misfit() - go.misfit();
        let clear = gain.abs() > 0.3 * noise + 0.3;
        if clear && gain > 0.0 && go.misfit() < 0.5 * stay.misfit() {
            moved += 1;
            let (x, y) = (place(x, first.0, last.0), place(y, first.1, last.1));
            across = (x.min(across.0), x.max(across.1));
            down = (y.min(down.0), y.max(down.1));
            let near_edge = |v: f32| !(CORNER..=1.0 - CORNER).contains(&v);
            if near_edge(x) && near_edge(y) {
                corners[(y > 0.5) as usize * 2 + (x > 0.5) as usize] = true;
            }
        } else if clear && stay.misfit() < 0.5 * go.misfit() {
            still += 1;
        } else if go.misfit() > 4.0 * noise + 4.0 {
            other += 1;
        }
    }
    // Even a large puppet does not reach into three corners and that far apart.
    let everywhere = corners.iter().filter(|c| **c).count() >= 3
        && across.1 - across.0 > SPAN
        && down.1 - down.0 > SPAN;
    everywhere && still * 10 < moved && other < moved
}

/// Side of a cell in pixels of `fine`. The picture is judged cell by cell.
const CELL: usize = 2 * COARSE;

/// The part of the picture that both looks show, in cells.
struct Cells {
    width: usize,
    height: usize,
    cells: Vec<Match>,
    /// The colour of each cell before and now, in levels.
    colours: Vec<(Rgb, Rgb)>,
}

type Rgb = [f32; 3];

fn dot(a: Rgb, b: Rgb) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn minus(a: Rgb, b: Rgb) -> Rgb {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// How far apart two colours are in levels, however bright each is.
fn tone_between(a: Rgb, b: Rgb) -> f32 {
    let along = dot(a, b) / dot(a, a).max(1.0);
    let off = minus(b, a.map(|c| c * along));
    dot(off, off).sqrt()
}

impl Cells {
    fn of(before: &Look, back: &Look, (x, y): (f32, f32)) -> Cells {
        // What a movement brought into view was not there before.
        let along = |size: usize, by: f32| {
            let first = ((-by).max(0.0) / CELL as f32).ceil() as usize;
            let last = size.saturating_sub(by.max(0.0).ceil() as usize) / CELL;
            (first, last.saturating_sub(first))
        };
        let (a, b) = (&before.fine, &back.fine);
        let ((left, width), (top, height)) = (along(a.width, x), along(a.height, y));
        let places = || (0..width * height).map(|i| (left + i % width, top + i / width));
        let grey = |(x, y)| Match::of(a, (x * CELL, y * CELL), b, (x * CELL, y * CELL), CELL);
        let mean = |plane: &Plane, (x, y): (usize, usize)| {
            let at = 2 * y * plane.width + 2 * x;
            let below = at + plane.width;
            let sum: i16 = [at, at + 1, below, below + 1].iter().map(|&i| plane.px[i]).sum();
            sum as f32 / (4.0 * LEVEL)
        };
        let colour = |look: &Look, at| look.colour.each_ref().map(|plane| mean(plane, at));
        let colours = places().map(|at| (colour(before, at), colour(back, at))).collect();
        Cells { width, height, cells: places().map(grey).collect(), colours }
    }

    /// What most of the picture was multiplied by, as a logarithm. 0 if there is no such thing.
    fn common(&self, ratios: impl Iterator<Item = f32>) -> f32 {
        let mut ratios: Vec<f32> = ratios.collect();
        let middle = median(&mut ratios);
        let near = ratios.iter().filter(|r| (*r - middle).abs() < 0.04 + 0.25 * middle.abs()).count();
        if near as f32 >= 0.4 * self.cells.len() as f32 { middle } else { 0.0 }
    }

    /// The light, the share that is different, and whether that is an intruder.
    fn judge(&mut self) -> (f32, f32, bool) {
        let all = self.cells.len() as f32;
        // Near black there is only noise, and white has lost how bright it was.
        let usable = |v: f32| (10.0..=245.0).contains(&v);
        let change = |a: f32, b: f32| (usable(a) && usable(b)).then(|| (b / a).ln());
        let ratio = |c: &Match| change(c.mean.0, c.mean.1);
        let common = self.common(self.cells.iter().filter_map(ratio));
        for c in &mut self.cells {
            c.mean.0 = (c.mean.0 * common.exp()).min(255.0);
        }
        // Each colour by itself, because cameras also change their white balance.
        for i in 0..3 {
            let common = self.common(self.colours.iter().filter_map(|(a, b)| change(a[i], b[i])));
            for (before, _) in &mut self.colours {
                before[i] = (before[i] * common.exp()).min(255.0);
            }
        }
        let noise = self.noise();
        let mut different: Vec<bool> = self
            .cells
            .iter()
            .zip(&self.colours)
            .map(|(c, (before, now))| {
                let brightest = c.mean.0.max(c.mean.1);
                let light = (c.mean.1 - c.mean.0) / (6.0 + 0.08 * brightest);
                let tone = tone_between(*before, *now) / (TONE.0 + TONE.1 * brightest);
                let back = Match { detail: (c.detail.1, c.detail.0), ..*c };
                light.hypot(tone) > 1.0 || c.misfit().max(back.misfit()) > 4.0 * noise + 11.0
            })
            .collect();
        for region in self.regions(&different) {
            if self.only_lit(&region) {
                region.iter().for_each(|&i| different[i] = false);
            }
        }
        let count = different.iter().filter(|d| **d).count();
        let same: Vec<f32> =
            self.cells.iter().zip(&different).filter(|(_, d)| !**d).filter_map(|(c, _)| ratio(c)).collect();
        // A plain set in another light looks like another plain set. If much differs as well, the
        // detail that is left must show that it is the same.
        let doubt = if count as f32 > 0.05 * all { 0.0 } else { noise };
        let light = if same.len() as f32 > 0.6 * all && self.same_scene(&different, doubt) {
            (common + same.iter().sum::<f32>() / same.len() as f32).exp() - 1.0
        } else {
            0.0
        };
        let thick = self.regions(&self.thick(&different));
        let largest = thick.iter().max_by_key(|r| r.len());
        let intruder = self.same_scene(&different, noise)
            && largest.is_some_and(|largest| {
                largest.len() * 2 > thick.iter().map(Vec::len).sum() && self.reaches_in(largest, &different)
            });
        (light, count as f32 / all.max(1.0), intruder)
    }

    /// Groups of marked cells that touch.
    fn regions(&self, marked: &[bool]) -> Vec<Vec<usize>> {
        let mut open = marked.to_vec();
        let mut regions = Vec::new();
        for start in 0..open.len() {
            if !std::mem::take(&mut open[start]) {
                continue;
            }
            let mut region = vec![start];
            let mut next = 0;
            while let Some(&i) = region.get(next) {
                next += 1;
                let (x, y) = (i % self.width, i / self.width);
                for y in y.saturating_sub(1)..(y + 2).min(self.height) {
                    for x in x.saturating_sub(1)..(x + 2).min(self.width) {
                        if std::mem::take(&mut open[y * self.width + x]) {
                            region.push(y * self.width + x);
                        }
                    }
                }
            }
            regions.push(region);
        }
        regions
    }

    /// The marked cells without what is thinner than three of them. A puppet that moved a little
    /// leaves only thin traces, and an arm that touches them must not be taken for a part of it.
    fn thick(&self, marked: &[bool]) -> Vec<bool> {
        let around = |i: usize| {
            let (x, y) = (i % self.width, i / self.width);
            let rows = y.saturating_sub(1)..(y + 2).min(self.height);
            rows.flat_map(move |y| {
                (x.saturating_sub(1)..(x + 2).min(self.width)).map(move |x| y * self.width + x)
            })
        };
        let core: Vec<bool> = (0..marked.len()).map(|i| around(i).all(|j| marked[j])).collect();
        (0..marked.len()).map(|i| around(i).any(|j| core[j])).collect()
    }

    /// Whether a region shows the same things as before in another light, as by a lamp or a shadow.
    fn only_lit(&self, region: &[usize]) -> bool {
        let sum = |f: fn(&Match) -> f32| region.iter().map(|&i| f(&self.cells[i])).sum::<f32>();
        let (a, b, shared) = (sum(|c| c.detail.0), sum(|c| c.detail.1), sum(|c| c.shared));
        shared > 0.6 * (a * b).sqrt() && shared > region.len() as f32
    }

    /// The most variance that noise alone gives most cells, seen where the picture is plainest.
    fn noise(&self) -> f32 {
        let mut plainest: Vec<f32> = self.cells.iter().map(|c| c.detail.0.min(c.detail.1)).collect();
        let fifth = plainest.len() / 5;
        plainest.sort_unstable_by(f32::total_cmp);
        plainest.get(fifth).map_or(0.0, |n| 1.0 + 1.5 * n.min(20.0))
    }

    /// Whether what is not different shows the same things as before. Detail of less variance than
    /// `noise` need not.
    fn same_scene(&self, different: &[bool], noise: f32) -> bool {
        let same = || self.cells.iter().zip(different).filter(|(_, d)| !**d).map(|(c, _)| c);
        let sum = |f: fn(&Match) -> f32| same().map(f).sum::<f32>();
        let detail = (sum(|c| c.detail.0) * sum(|c| c.detail.1)).sqrt();
        sum(|c| c.shared) >= 0.5 * (detail - noise * same().count() as f32)
    }

    /// Whether a region is one large new thing that comes in from an edge.
    fn reaches_in(&self, region: &[usize], different: &[bool]) -> bool {
        let share = region.len() as f32 / self.cells.len().max(1) as f32;
        if !INTRUDER_SHARE.contains(&share) {
            return false;
        }
        let (w, h) = (self.width, self.height);
        let place = |i: usize| (i % w, i / w);
        let at_edge = |i: &&usize| {
            let (x, y) = place(**i);
            x == 0 || y == 0 || x == w - 1 || y == h - 1
        };
        // An arm is long, and about as wide at the edge as elsewhere, because it goes on beyond.
        let crossing: Vec<(usize, usize)> = region.iter().filter(at_edge).map(|&i| place(i)).collect();
        let middle = |f: fn(&(usize, usize)) -> usize| {
            crossing.iter().map(f).sum::<usize>() as f32 / crossing.len().max(1) as f32
        };
        let (from_x, from_y) = (middle(|p| p.0), middle(|p| p.1));
        let away = |&i: &usize| (place(i).0 as f32 - from_x).hypot(place(i).1 as f32 - from_y);
        let long = region.iter().map(away).fold(1.0, f32::max);
        let wide = region.len() as f32 / long;
        // What a moved puppet leaves along its outline is thinner than an arm.
        let thin = 0.1 * w.min(h) as f32;
        if wide < thin || long < 1.8 * wide || (crossing.len() as f32) < 0.6 * wide {
            return false;
        }

        // Where the region ends, was there an edge before? Counted as a share of the change there:
        // none if something new covers the set, all of it if something went away, and about half
        // if a puppet moved, turned or was replaced.
        let (mut outline, mut change) = (0.0, 0.0);
        for &i in region {
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                // From one cell inside to one outside, as the outline runs through cells.
                let at = |by: i32| {
                    let (x, y) = (place(i).0 as i32 + dx * by, place(i).1 as i32 + dy * by);
                    let inside = (0..w as i32).contains(&x) && (0..h as i32).contains(&y);
                    inside.then(|| y as usize * w + x as usize)
                };
                let (Some(inner), Some(next), Some(outer)) = (at(-1), at(1), at(2)) else { continue };
                if different[inner] && !different[next] && !different[outer] {
                    let (before, now) = self.colours[inner];
                    let changed = minus(now, before);
                    let much = dot(changed, changed).sqrt().max(0.1);
                    outline += dot(minus(self.colours[outer].0, before), changed) / much;
                    change += much;
                }
            }
        }
        outline < 0.3 * change
    }
}

fn median(values: &mut [f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let half = values.len() / 2;
    *values.select_nth_unstable_by(half, f32::total_cmp).1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rough surface seen from (x, y), with levels multiplied by `light`.
    fn surface(w: u32, h: u32, (x, y): (i32, i32), light: f32) -> Look {
        let pixels: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = ((i % w) as i32 + x, (i / w) as i32 + y);
                let lump = |size: i32| {
                    let place = (x.div_euclid(size) * 7919 + y.div_euclid(size) * 104729) as u32;
                    (place.wrapping_mul(2654435761) >> 24) as f32
                };
                [((40.0 + 0.3 * lump(23) + 0.2 * lump(9)) * light).min(255.0) as u8; 3]
            })
            .collect();
        Look::of(w, h, 3, &pixels)
    }

    #[test]
    fn a_bump_has_its_direction_and_size() {
        let before = surface(1280, 720, (500, 500), 1.0);
        // To see content further right and down, look from further left and up.
        for (x, y) in [(3, 0), (-3, 0), (0, 3), (0, -3), (20, -11), (-38, 0), (0, 38)] {
            let change = compare(&before, &surface(1280, 720, (500 - x, 500 - y), 1.0));
            let moved = change.moved.unwrap_or_else(|| panic!("{x} {y}: {change:?}"));
            let off = (moved.0 * 1280.0 - x as f32).hypot(moved.1 * 1280.0 - y as f32);
            assert!(off < 0.6, "{x} {y}: off by {off}");
            assert!(change.different < 0.02 && change.light.abs() < 0.02, "{change:?}");
            assert_eq!(change.note(), Some(Note::Moved));
        }
    }

    #[test]
    fn light_is_measured_with_and_without_a_bump() {
        let before = surface(1280, 720, (500, 500), 1.0);
        for light in [0.6, 0.9, 0.99, 1.0, 1.02, 1.15, 1.4] {
            for from in [500, 490] {
                let change = compare(&before, &surface(1280, 720, (from, 500), light));
                assert!((change.light - (light - 1.0)).abs() < 0.02, "{light}: {change:?}");
                assert_eq!(change.moved.is_some(), from != 500);
                assert!(!change.intruder);
            }
        }
    }

    #[test]
    fn the_same_picture_has_not_changed() {
        let look = surface(1920, 1080, (0, 0), 1.0);
        assert_eq!(compare(&look, &look.clone()), Change::default());
        assert_eq!(Change::default().note(), None);
    }

    #[test]
    fn pictures_of_any_size_are_safe() {
        let sizes = (1..40).chain([127, 128, 129, 480, 481, 961]);
        let shapes = sizes.flat_map(|n| [(n, n), (n, 1), (1, n), (n, 97), (1500, n), (n, 1500)]);
        for (w, h) in shapes.chain([(0, 0), (0, 9), (9, 0), (9000, 2), (2, 9000)]) {
            for light in [0.0, 0.5, 5.0] {
                let change = compare(&surface(w, h, (0, 0), 1.0), &surface(w, h, (3, 5), light));
                assert!(change.light.is_finite() && change.different.is_finite(), "{w} {h} {change:?}");
            }
        }
    }

    #[test]
    fn pictures_that_do_not_match_have_not_changed() {
        let look = surface(640, 480, (0, 0), 1.0);
        for other in [
            surface(480, 640, (0, 0), 1.0),
            surface(641, 480, (0, 0), 1.0),
            Look::of(640, 480, 3, &[0; 100]),
            Look::of(640, 480, 2, &[0; 640 * 480 * 2]),
            Look::of(640, 480, 0, &[]),
            Look::of(u32::MAX, u32::MAX, 4, &[]),
        ] {
            assert_eq!(compare(&look, &other), Change::default());
            assert_eq!(compare(&other, &look), Change::default());
        }
    }

    /// A wall and a wooden table with fine lines, and what `arm` puts before them.
    fn room(balance: Rgb, arm: impl Fn(u32, u32) -> Option<Rgb>) -> Look {
        let (w, h) = (1280, 720);
        let pixels: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let line = 1.0 + 0.03 * (y as f32 * 0.9 + (x as f32 * 0.01).sin() * 3.0).sin();
                let table = [190.0, 147.0, 100.0].map(|c| c * line);
                let c = arm(x, y).unwrap_or(if y < 400 { [160.0, 190.0, 196.0] } else { table });
                [0, 1, 2].map(|i| (c[i] * balance[i]).min(255.0) as u8)
            })
            .collect();
        Look::of(w, h, 3, &pixels)
    }

    #[test]
    fn a_hand_as_bright_as_the_wall_and_the_table_is_seen() {
        let before = room([1.0; 3], |_, _| None);
        let (skin, sleeve) = ([212.0, 158.0, 128.0], [52.0, 60.0, 96.0]);
        for balance in [[1.0; 3], [1.06, 1.0, 0.94], [0.95, 1.0, 1.06]] {
            assert_eq!(compare(&before, &room(balance, |_, _| None)).note(), None);
            for middle in [250, 400, 560] {
                for cuff in [1140, 1280] {
                    let arm = |x: u32, y: u32| {
                        let inside = x > 700 && y.abs_diff(middle) < 70;
                        inside.then_some(if x < cuff { skin } else { sleeve })
                    };
                    let change = compare(&before, &room(balance, arm));
                    assert_eq!(change.note(), Some(Note::Intruder), "{middle} {cuff} {change:?}");
                    assert!((change.different - 0.088).abs() < 0.02, "{change:?}");
                    // Not at an edge, it is a puppet.
                    let puppet = |x: u32, y: u32| arm(x + 200, y).filter(|_| x < 1000);
                    assert_eq!(compare(&before, &room(balance, puppet)).note(), None);
                }
            }
        }
    }

    #[test]
    fn a_camera_that_moved_matters_most() {
        let all = Change { moved: Some((0.01, 0.0)), light: 0.2, different: 0.2, intruder: true };
        assert_eq!(all.note(), Some(Note::Moved));
        assert_eq!(Change { moved: None, ..all }.note(), Some(Note::Intruder));
        let light = Change { moved: None, intruder: false, ..all };
        assert_eq!(light.note(), Some(Note::Light));
        assert_eq!(Change { light: -0.2, ..light }.note(), Some(Note::Light));
        assert_eq!(Change { light: 0.03, ..light }.note(), None);
    }
}
