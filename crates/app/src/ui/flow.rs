//! Puts the rows of a panel in as many columns as there is room for, one after the other, so that a panel is
//! as useful low and wide at the bottom as it is narrow and high at the side.

use eframe::egui::{Context, Id, Rect, Ui, UiBuilder, pos2, vec2};

const GAP: f32 = 20.0;

pub struct Flow<'a> {
    ui: &'a mut Ui,
    /// How high each row was the last time, by which they are divided.
    known: Vec<f32>,
    now: Vec<f32>,
    /// The first row of each column.
    starts: Vec<usize>,
    width: f32,
    /// How far down each column goes.
    down: Vec<f32>,
    top: f32,
    left: f32,
    /// Whether what follows can be used.
    pub enabled: bool,
}

impl Flow<'_> {
    /// No column is narrower than `least`, unless the panel is.
    pub fn show(ui: &mut Ui, least: f32, add: impl FnOnce(&mut Flow)) {
        let id: Id = ui.scope_id().with("heights of the rows");
        let known: Vec<f32> = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let all = ui.available_width();
        let most = ((all + GAP) / (least + GAP)).floor().max(1.0) as usize;
        let starts = divided(&known, most.min(known.len()).max(1));
        let columns = starts.len() as f32;
        let at = ui.cursor().min;
        let mut flow = Flow {
            width: (all - GAP * (columns - 1.0)) / columns,
            down: vec![at.y; starts.len()],
            now: Vec::new(),
            top: at.y,
            left: at.x,
            enabled: true,
            known,
            starts,
            ui,
        };
        add(&mut flow);
        let Flow { ui, now, known, down, .. } = flow;
        let bottom = down.into_iter().fold(at.y, f32::max);
        ui.advance_cursor_after_rect(Rect::from_min_max(at, pos2(at.x + all, (bottom - ui.spacing().item_spacing.y).max(at.y))));
        let changed = now.len() != known.len() || now.iter().zip(&known).any(|(a, b)| (a - b).abs() > 0.5);
        if changed {
            // Divided anew the next time.
            ui.data_mut(|d| d.insert_temp(id, now));
            ui.ctx().request_repaint();
        }
    }

    fn column(&self) -> usize {
        self.starts.iter().rposition(|first| *first <= self.now.len()).unwrap_or(0)
    }

    /// Whether the next row is at the top of a column.
    pub fn at_top(&self) -> bool {
        self.down[self.column()] == self.top
    }

    /// Where the next row will be, without its height.
    pub fn next_left(&self) -> f32 {
        self.left + self.column() as f32 * (self.width + GAP)
    }
    pub fn width(&self) -> f32 {
        self.width
    }
    pub fn ctx(&self) -> &Context {
        self.ui.ctx()
    }

    /// One row, or several that belong together. It is the same one to egui whichever column it is in.
    pub fn add<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> R {
        let column = self.column();
        let at = pos2(self.next_left(), self.down[column]);
        let room = Rect::from_min_size(at, vec2(self.width, f32::INFINITY));
        let mut ui = self.ui.new_child(UiBuilder::new().id_salt(("row", self.now.len())).max_rect(room));
        if !self.enabled {
            ui.disable();
        }
        let result = add(&mut ui);
        let height = ui.min_rect().height();
        let step = if height > 0.0 { height + ui.spacing().item_spacing.y } else { 0.0 };
        self.down[column] += step;
        self.now.push(step);
        result
    }
}

/// The first row of each of at most `columns` columns, so that the highest is as low as it can be.
fn divided(heights: &[f32], columns: usize) -> Vec<usize> {
    let fill = |most: f32| {
        let (mut starts, mut sum) = (vec![0], 0.0);
        for (i, height) in heights.iter().enumerate() {
            if sum + height > most + 0.01 && sum > 0.0 {
                starts.push(i);
                sum = 0.0;
            }
            sum += height;
        }
        starts
    };
    // The best height is the sum of some rows that follow each other.
    let sums = (0..heights.len()).flat_map(|from| {
        heights[from..].iter().scan(0.0, |sum, h| {
            *sum += h;
            Some(*sum)
        })
    });
    let best = sums.filter(|most| fill(*most).len() <= columns).fold(f32::INFINITY, f32::min);
    fill(best)
}

#[cfg(test)]
mod tests {
    use super::divided;

    #[test]
    fn columns_are_about_as_high_as_each_other() {
        assert_eq!(divided(&[30.0; 6], 1), [0]);
        assert_eq!(divided(&[30.0; 6], 2), [0, 3]);
        assert_eq!(divided(&[30.0; 7], 3), [0, 3, 6]);
        assert_eq!(divided(&[200.0, 30.0, 30.0, 30.0], 2), [0, 1]);
        assert_eq!(divided(&[30.0, 0.0, 30.0], 5), [0, 1]);
        assert_eq!(divided(&[], 3), [0]);
    }
}
