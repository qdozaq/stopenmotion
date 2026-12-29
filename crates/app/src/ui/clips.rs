//! The references in the timeline: rows of clips under the pictures, to move, trim and cut.

use super::Actions;
use super::theme::{self, ACCENT, TEXT};
use super::timeline::{GAP, paint_thumb};
use crate::action::{Action, Selected};
use crate::engine::{Engine, count};
use crate::images::{Images, Size};
use eframe::egui::epaint::Mesh;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Painter, PointerButton, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;
use stopenmotion_core::{Overlay, Project};

/// Of sounds: the words above the waveform.
const SOUND_ROW: f32 = 56.0;
const WORDS: f32 = 17.0;
const SPACE: f32 = 4.0;
/// Always this high, or the picture and Take picture would move with everything that is added. More
/// rows than fit get lower ones.
const MOST: f32 = 84.0;
const EDGE: f32 = 7.0;

#[derive(Default)]
pub struct Clips {
    drag: Option<Drag>,
    /// The clip and time the context menu was opened on.
    menu: Option<(u64, usize)>,
}

#[derive(Clone, Copy)]
enum Drag {
    /// With how far into the clip it was grabbed, in frames.
    Move { id: u64, grip: i64 },
    Trim { id: u64, end: bool },
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Start,
    Middle,
    End,
}

/// They always fit in `MOST`. The words are what one animates to, so sounds with words get their room
/// first, then other sounds, and the rest is for references and subtitles.
fn row_heights(project: &Project, spoken: impl Fn(&Overlay) -> bool) -> Vec<f32> {
    let rows = project.rows();
    let any = |row: usize, is: &dyn Fn(&Overlay) -> bool| project.overlays.iter().any(|o| o.row == row && is(o));
    let (sounds, others): (Vec<usize>, Vec<usize>) = (0..rows).partition(|row| any(*row, &Overlay::is_sound));
    let (words, wordless): (Vec<usize>, Vec<usize>) = sounds.iter().partition(|row| any(**row, &spoken));
    let least = (MOST / rows.max(1) as f32).min(12.0);
    let mut heights = vec![least; rows];
    let mut left = MOST - least * rows as f32;
    for upto in [42.0, SOUND_ROW] {
        for row in words.iter().chain(&wordless) {
            let more = left.min(upto - heights[*row]).max(0.0);
            heights[*row] += more;
            left -= more;
        }
    }
    let rest = if others.is_empty() { &sounds } else { &others };
    rest.iter().for_each(|row| heights[*row] += left / rest.len() as f32);
    heights
}

pub fn height() -> f32 {
    MOST + SPACE
}

/// Where things are on screen.
struct Layout<'a> {
    project: &'a Project,
    /// Left edge of the first slot.
    left: f32,
    cell: f32,
    /// Top and bottom of each row.
    rows: Vec<(f32, f32)>,
}

impl Layout<'_> {
    fn new(engine: &Engine, area: Rect, left: f32, cell: f32) -> Layout<'_> {
        let project = &engine.project;
        let mut top = area.top();
        let spoken = |o: &Overlay| engine.sound(o).and_then(|s| s.words.as_ref()).is_some_and(|w| !w.words.is_empty());
        let rows = row_heights(project, spoken)
            .into_iter()
            .map(|height| {
                top += height;
                (top - height, top)
            })
            .collect();
        Layout { project, left, cell, rows }
    }

    fn x(&self, pos: i64) -> f32 {
        self.left + pos.max(0) as f32 * self.cell
    }

    /// The left edge of what starts at `time`. The live slot counts to the clip that covers it.
    fn start_x(&self, time: i64) -> f32 {
        let live = time == self.project.live_at as i64;
        self.x(if live { time } else { self.project.pos_at(time) })
    }

    /// Where a moment within a frame is.
    fn moment_x(&self, time: f64) -> f32 {
        self.start_x(time.floor() as i64) + time.rem_euclid(1.0) as f32 * self.cell
    }

    fn moment(&self, x: f32) -> f64 {
        let slots = ((x - self.left) / self.cell) as f64;
        self.project.time_at(slots.floor() as i64) as f64 + slots.rem_euclid(1.0)
    }

    fn rect(&self, start: i64, end: Option<i64>, row: usize) -> Rect {
        let last = end.map_or(self.project.last_pos() as i64, |end| self.project.pos_at(end - 1));
        let (top, bottom) = self.rows.get(row).copied().unwrap_or_default();
        let left = self.start_x(start);
        Rect::from_min_max(pos2(left, top + 1.0), pos2((self.x(last + 1) - GAP).max(left + 1.0), bottom - 1.0))
    }

    fn clip_rect(&self, o: &Overlay) -> Rect {
        self.rect(o.start, o.end(self.project.fps), o.row)
    }

    fn slot(&self, x: f32) -> i64 {
        ((x - self.left) / self.cell).floor() as i64
    }

    fn time(&self, x: f32) -> i64 {
        self.project.time_at(self.slot(x))
    }

    /// One past the last for a new row.
    fn row(&self, y: f32) -> usize {
        self.rows.iter().position(|(_, bottom)| y < *bottom).unwrap_or(self.rows.len())
    }

    fn at(&self, p: Pos2) -> Option<(&Overlay, Part)> {
        let clips = self.project.front_first();
        let (o, rect) = clips.into_iter().map(|o| (o, self.clip_rect(o))).find(|(_, r)| r.contains(p))?;
        let edge = EDGE.min(rect.width() / 3.0);
        let part = if o.locked {
            Part::Middle
        } else if p.x < rect.left() + edge {
            Part::Start
        } else if p.x > rect.right() - edge {
            Part::End
        } else {
            Part::Middle
        };
        Some((o, part))
    }
}

impl Clips {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// `left` is where the first slot begins, `cell` how wide one is.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self, ui: &Ui, area: Rect, left: f32, cell: f32, engine: &Engine, images: &mut Images, out: &mut Actions,
    ) {
        let project = &engine.project;
        if project.overlays.is_empty() {
            self.drag = None;
            // It is there from the start, or the picture would shrink with the first sound.
            let place = Rect::from_x_y_ranges(ui.clip_rect().x_range(), area.y_range()).shrink2(vec2(12.0, 6.0));
            ui.painter().rect_stroke(place, 6.0, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
            let text = "Drop a sound here, or a video to animate after";
            ui.painter().text(place.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), theme::WEAK.gamma_multiply(0.8));
            return;
        }
        let layout = Layout::new(engine, area, left, cell);
        let r = ui.interact(area, ui.scope_id().with("clips"), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Reference clips"));

        let painter = ui.painter_at(area.expand2(vec2(0.0, 2.0)).intersect(ui.clip_rect()));
        let here = Rect::from_x_y_ranges(
            layout.x(engine.pos as i64)..=layout.x(engine.pos as i64 + 1) - GAP,
            area.y_range(),
        );
        painter.rect_filled(here, 0.0, Color32::from_white_alpha(14));
        for clip in project.front_first() {
            let rect = layout.clip_rect(clip);
            if !rect.intersects(painter.clip_rect()) {
                continue;
            }
            if clip.is_text() {
                painter.rect_filled(rect, 4.0, Color32::from_rgb(70, 52, 88));
            } else if clip.is_sound() {
                paint_sound(&painter, &layout, rect, clip, engine);
            } else {
                paint_pictures(&painter, &layout, rect, clip, engine, images);
            }
            paint_frame(&painter, rect, clip, engine);
        }
        painter.vline(here.left(), area.y_range(), Stroke::new(1.5, Color32::WHITE));

        self.drag(ui, &r, &layout, &painter, out);
        if r.clicked()
            && let Some(p) = r.interact_pointer_pos()
        {
            out.push(match layout.at(p) {
                Some((clip, _)) => Action::Select { item: Selected::Overlay(clip.id) },
                None => Action::Goto { pos: layout.slot(p.x).max(0) as usize },
            });
        }
        if let Some((clip, part)) = r.hover_pos().and_then(|p| layout.at(p))
            && self.drag.is_none()
        {
            if part != Part::Middle {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
            let said = r.hover_pos().and_then(|p| word_at(engine, clip, layout.moment(p.x)));
            let mut tip = describe(clip, project.fps, said);
            if !project.shows(clip) {
                tip += &format!("\n\nIt belongs to {}.", project.angle_name(clip.angle));
            }
            r.clone().on_hover_text_at_pointer(tip);
        }
        self.menu(&r, &layout, engine, out);
    }

    fn drag(&mut self, ui: &Ui, r: &Response, layout: &Layout, painter: &Painter, out: &mut Actions) {
        if r.drag_started_by(PointerButton::Primary)
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
            && let Some((clip, part)) = layout.at(p)
        {
            out.push(Action::Select { item: Selected::Overlay(clip.id) });
            if !clip.locked {
                self.drag = Some(match part {
                    Part::Middle => Drag::Move { id: clip.id, grip: layout.time(p.x) - clip.start },
                    part => Drag::Trim { id: clip.id, end: part == Part::End },
                });
            }
        }
        let Some(drag) = self.drag else { return };
        let project = layout.project;
        // Escape ends a drag too, but without letting go of the button.
        let dropped = r.drag_stopped() && ui.input(|i| i.pointer.primary_released());
        if let Some(p) = r.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos())) {
            match drag {
                Drag::Move { id, grip } => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    let (start, row) = (layout.time(p.x) - grip, layout.row(p.y));
                    // Nearly at the start is meant to be at the start.
                    let start = if (-2..=1).contains(&start) { 0 } else { start };
                    if let (Some(clip), Some(place)) = (project.overlay(id), project.place(id, start, row)) {
                        let length = clip.duration(project.fps);
                        let mut ghost = layout.rect(place.start, length.map(|l| place.start + l), place.row);
                        if place.new_row {
                            // Between two rows.
                            let below = layout.rows.last().map_or(0.0, |r| r.1);
                            let y = layout.rows.get(place.row).map_or(below, |r| r.0);
                            ghost = Rect::from_x_y_ranges(ghost.x_range(), y - 4.0..=y + 4.0);
                        }
                        paint_ghost(painter, ghost, place.start);
                        if dropped {
                            out.push(Action::MoveOverlay { id, start, row: Some(row) });
                        }
                    }
                }
                Drag::Trim { id, end } => {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                    // The gap between slots nearest the pointer.
                    let gap = ((p.x - layout.left) / layout.cell).round() as i64;
                    let (start, end) = if end {
                        (None, Some(project.time_at(gap - 1) + 1))
                    } else {
                        (Some(project.time_at(gap).max(0)), None)
                    };
                    if let Some(clip) = project.trimmed(id, start, end) {
                        paint_ghost(painter, layout.clip_rect(&clip), clip.start);
                        if dropped {
                            out.push(Action::TrimOverlay { id, start, end });
                        }
                    }
                }
            }
        }
        if r.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            self.drag = None;
        }
    }

    fn menu(&mut self, r: &Response, layout: &Layout, engine: &Engine, out: &mut Actions) {
        if r.secondary_clicked() {
            let clip = r.interact_pointer_pos().and_then(|p| Some((layout.at(p)?.0.id, layout.time(p.x).max(0) as usize)));
            self.menu = clip;
            if let Some((id, _)) = clip {
                out.push(Action::Select { item: Selected::Overlay(id) });
            }
        }
        let project = &engine.project;
        let Some((clip, at)) = self.menu.and_then(|(id, at)| Some((project.overlay(id)?, at))) else { return };
        let id = clip.id;
        let inside = |at: usize| {
            !clip.locked && at as i64 > clip.start && clip.end(project.fps).is_none_or(|end| (at as i64) < end)
        };
        r.context_menu(|ui| {
            ui.set_min_width(210.0);
            ui.weak(&clip.name);
            if let Some((word, start)) = word_at(engine, clip, at as f64 + 0.5) {
                let start = start.floor() as usize;
                if ui.button(format!("Go to “{word}”, frame {}", start + 1)).clicked() {
                    out.push(Action::Goto { pos: project.pos_at(start as i64) as usize });
                }
            }
            let cut = |ui: &mut Ui, text: String, at: usize| {
                ui.add_enabled(inside(at), egui::Button::new(format!("{}  {text}", icon::SCISSORS))).clicked()
            };
            if cut(ui, format!("Cut here, at frame {}", at + 1), at) {
                out.push(Action::CutOverlay { id: Some(id), at: Some(at) });
            }
            let playhead = project.time_of(engine.slot());
            if playhead != at && cut(ui, format!("Cut at the playhead, frame {}", playhead + 1), playhead) {
                out.push(Action::CutOverlay { id: Some(id), at: Some(playhead) });
            }
            let start = egui::Button::new(format!("Move its start to frame {}", playhead + 1));
            if ui.add_enabled(!clip.locked && clip.start != playhead as i64, start).clicked() {
                out.push(Action::MoveOverlay { id, start: playhead as i64, row: None });
            }
            ui.separator();
            let hide = match (clip.is_sound(), clip.visible) {
                (true, true) => "Mute",
                (true, false) => "Unmute",
                (false, true) => "Hide",
                (false, false) => "Show",
            };
            if ui.button(hide).clicked() {
                out.push(Action::PutOverlay { overlay: Overlay { visible: !clip.visible, ..clip.clone() } });
            }
            if ui.button(if clip.locked { "Unlock" } else { "Lock" }).clicked() {
                out.push(Action::PutOverlay { overlay: Overlay { locked: !clip.locked, ..clip.clone() } });
            }
            if ui.add_enabled(!clip.locked, egui::Button::new("Delete")).clicked() {
                out.push(Action::DeleteOverlay { id });
            }
        });
    }
}

/// The word being said at a moment, with when it starts. A pause belongs to the word before it.
fn word_at(engine: &Engine, clip: &Overlay, time: f64) -> Option<(String, f64)> {
    let sound = engine.sound(clip).filter(|_| clip.is_sound())?;
    let said = sound.spoken(clip, &engine.project);
    // Half a second is a long pause.
    let word = said.iter().rfind(|w| w.start <= time && time < w.end + engine.project.fps * 0.5)?;
    Some((word.text.to_owned(), word.start))
}

fn describe(clip: &Overlay, fps: f64, said: Option<(String, f64)>) -> String {
    let from = clip.start + 1;
    let span = match clip.end(fps) {
        Some(end) => format!("Frames {from} to {end}, {}", count((end - clip.start) as usize, "frame", "frames")),
        None => format!("From frame {from} on"),
    };
    let help = if clip.locked {
        "Locked. Right-click to unlock it."
    } else {
        "Drag it to move it, also to another row: the top row is in front. Drag an end to show more or \
         less of it. C cuts it at the playhead."
    };
    let said = said.map_or(String::new(), |(word, start)| {
        format!("“{word}” starts at frame {}\n\n", start.floor() as i64 + 1)
    });
    format!("{said}{}\n{span}\n\n{help}", clip.name)
}

fn paint_ghost(painter: &Painter, rect: Rect, start: i64) {
    painter.rect(rect, 4.0, ACCENT.gamma_multiply(0.25), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
    if rect.height() > 14.0 {
        let at = rect.left_center() + vec2(8.0, 0.0);
        label(painter, at, &format!("Frame {}", start + 1), Color32::WHITE);
    }
}

fn label(painter: &Painter, at: Pos2, text: &str, color: Color32) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(11.0), color);
    let rect = Align2::LEFT_CENTER.anchor_size(at, galley.size());
    painter.rect_filled(rect.expand2(vec2(4.0, 1.0)), 3.0, Color32::from_black_alpha(170));
    painter.galley(rect.min, galley, color);
}

fn paint_pictures(
    painter: &Painter, layout: &Layout, rect: Rect, clip: &Overlay, engine: &Engine, images: &mut Images,
) {
    let inside = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    painter.rect_filled(rect, 4.0, Color32::from_rgb(36, 50, 66));

    // A strip of its pictures, each as many frames wide as it needs.
    let first = clip.start.max(0);
    let width = rect.height() * clip.width.max(1) as f32 / clip.height.max(1) as f32;
    let every = (width / layout.cell).ceil().max(1.0) as i64;
    let sight = inside.clip_rect();
    let skip = ((sight.left() - layout.start_x(first)) / (every as f32 * layout.cell)).floor().max(1.0) as i64 - 1;
    let mut time = first + skip * every;
    while layout.start_x(time) < sight.right() {
        let part = Rect::from_x_y_ranges(layout.start_x(time)..=layout.start_x(time + every), rect.y_range());
        if let Some(index) = clip.source_index(time as usize, engine.project.fps) {
            let path = engine.overlay_path(clip, index);
            if let Some(texture) = images.get(&path, Size::Thumb, 1.0).or_else(|| images.any(&path, 1.0)) {
                paint_thumb(&inside, &texture, part);
            }
        }
        time += every;
    }
}

/// The waveform, and above it the words, each with a mark where it starts.
fn paint_sound(painter: &Painter, layout: &Layout, rect: Rect, clip: &Overlay, engine: &Engine) {
    let inside = painter.with_clip_rect(rect.shrink(1.0).intersect(painter.clip_rect()));
    painter.rect_filled(rect, 4.0, Color32::from_rgb(28, 44, 38));
    let Some(sound) = engine.sound(clip) else { return };
    let (project, sight) = (&engine.project, inside.clip_rect());
    let words = if rect.height() > 2.0 * WORDS { WORDS } else { 0.0 };

    let (middle, half) = ((rect.top() + words + rect.bottom()) / 2.0, (rect.height() - words) / 2.0 - 2.0);
    let mut wave = Mesh::default();
    let mut x = sight.left().floor();
    while x < sight.right() {
        let (from, to) = (layout.moment(x), layout.moment(x + 1.0));
        if let Some(at) = clip.source_at(from, project.fps) {
            let units = (to - from).max(0.0) * clip.step(project.fps);
            // Quiet speech should be seen too.
            let height = (sound.peak(at, at + units).sqrt() * half * clip.volume.max(0.15)).max(0.5);
            let bar = Rect::from_x_y_ranges(x..=x + 1.0, middle - height..=middle + height);
            wave.add_colored_rect(bar, Color32::from_rgb(98, 178, 140));
        }
        x += 1.0;
    }
    inside.add(wave);

    let said = sound.spoken(clip, project);
    let now = project.time_of(engine.slot()) as f64;
    for (i, word) in said.iter().enumerate() {
        let x = layout.moment_x(word.start);
        let next = said.get(i + 1).map_or(rect.right(), |next| layout.moment_x(next.start));
        if next < sight.left() || x > sight.right() {
            continue;
        }
        let current = word.start < now + 1.0 && word.end > now;
        let color = if current { ACCENT } else { Color32::from_gray(225) };
        inside.vline(x, rect.y_range(), Stroke::new(1.0, color.gamma_multiply(if current { 1.0 } else { 0.55 })));
        if words > 0.0 && next - x > 12.0 {
            let room = Rect::from_x_y_ranges(x + 3.0..=next - 1.0, rect.top()..=rect.top() + words);
            let text = inside.with_clip_rect(room.intersect(sight));
            text.text(room.left_center(), Align2::LEFT_CENTER, word.text, FontId::proportional(11.5), color);
        }
    }
}

/// What all clips have: a border, the name, and how they are set.
fn paint_frame(painter: &Painter, rect: Rect, clip: &Overlay, engine: &Engine) {
    let sight = painter.clip_rect();
    let inside = painter.with_clip_rect(rect.intersect(sight));
    let shown = clip.visible && (clip.in_film() || engine.project.show_overlays);
    if !shown || !engine.project.shows(clip) {
        painter.rect_filled(rect, 4.0, Color32::from_black_alpha(170));
    }

    let chosen = engine.selected == Selected::Overlay(clip.id);
    let border = if chosen { Stroke::new(2.0, ACCENT) } else { Stroke::new(1.0, theme::LATER.gamma_multiply(0.7)) };
    painter.rect_stroke(rect, 4.0, border, StrokeKind::Inside);
    if chosen && !clip.locked && rect.width() > 24.0 {
        for x in [rect.left() + 4.0, rect.right() - 4.0] {
            let grip = Rect::from_center_size(pos2(x, rect.center().y), vec2(3.0, rect.height() * 0.45));
            painter.rect_filled(grip, 1.5, ACCENT);
        }
    }
    if rect.width() > 40.0 {
        let mark = match (clip.locked, shown) {
            (true, _) => format!("{}  ", icon::LOCK_SIMPLE),
            (_, false) => format!("{}  ", if clip.is_sound() { icon::SPEAKER_SLASH } else { icon::EYE_SLASH }),
            _ if engine.finding_words(clip) => "Finding words in ".to_owned(),
            _ => String::new(),
        };
        // Stays in sight while part of the clip does.
        let y = if clip.is_sound() { rect.bottom() - 10.0 } else { rect.center().y };
        let at = pos2(rect.left().max(sight.left()) + 12.0, y);
        let name = clip.words.as_ref().map_or(clip.name.as_str(), |w| w.title());
        label(&inside, at, &format!("{mark}{name}"), TEXT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stopenmotion_core::Kind;

    #[test]
    fn rows_always_fit_and_words_stay_readable() {
        // S a sound with words, m one without, r a reference.
        let heights = |rows: &str| {
            let clip = |(row, c): (usize, char)| Overlay {
                row,
                kind: if c == 'r' { Kind::Picture } else { Kind::Sound },
                name: c.into(),
                ..Default::default()
            };
            let project = Project { overlays: rows.chars().enumerate().map(clip).collect(), ..Default::default() };
            row_heights(&project, |o| o.name == "S")
        };
        for rows in ["r", "S", "m", "rS", "rrrS", "Sm", "rSm", "mmS", "rrmmS", "SSS", "rrrrrrrrrS"] {
            let all = heights(rows);
            assert!((all.iter().sum::<f32>() - MOST).abs() < 0.01 && all.iter().all(|h| *h > 5.0), "{rows} {all:?}");
        }
        for rows in ["rS", "rrrS", "mmS", "rrmS", "mS"] {
            assert!(*heights(rows).last().unwrap() > 2.0 * WORDS, "{rows} {:?}", heights(rows));
        }
        assert_eq!(heights("rS"), [28.0, 56.0]);
    }
}
