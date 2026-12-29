//! The graph editor: how a property of the chosen layer changes over time, with its keyframes and the handles
//! of the curves between them.

use super::Actions;
use super::canvas::toggled;
use super::motion::{self, paint_key, scale_of};
use super::theme::{self, ACCENT, TEXT, WEAK};
use crate::action::Action;
use crate::engine::Engine;
use crate::shortcuts::Command;
use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, FontId, Layout, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    pos2, vec2,
};
use egui_phosphor::regular as icon;
use stopenmotion_core::animate::Moving;
use stopenmotion_core::{Easing, Interpolation, KeyRef, Keyframe, LayerKeyframes, Overlay, Property, Value};

const BAR: f32 = 32.0;
const RULER: f32 = 20.0;
const GUTTER: f32 = 48.0;
const GRAB: f32 = 9.0;
const COLORS: [Color32; 2] = [Color32::from_rgb(255, 122, 108), Color32::from_rgb(122, 214, 140)];

#[derive(Default)]
pub struct Graph {
    layer: u64,
    property: Option<Property>,
    /// The selection that was last looked at, to show what was just selected elsewhere.
    seen: Vec<KeyRef>,
    /// First and last frame in sight; None = all keyframes.
    span: Option<(f64, f64)>,
    /// That, while something is dragged: or it would follow what is dragged, and that would never arrive.
    held: Option<(f64, f64)>,
    /// Lowest and highest value in sight. It stays while something is dragged.
    range: (f64, f64),
    drag: Option<Drag>,
    on_keys: bool,
}

enum Drag {
    /// Keyframes, from this frame and value, on this axis.
    Keys { moving: Moving, from: (i64, f64), axis: Option<usize> },
    Handle { layer: Box<Overlay>, handle: Handle, joined: bool },
    /// From this frame and value.
    Marquee { from: (f64, f64) },
    Scrub,
}

/// A handle of the curve after keyframe `segment`: that of its start or its end.
#[derive(Clone, Copy, PartialEq)]
struct Handle {
    segment: usize,
    end: bool,
}

/// Between frames and values, and the screen.
#[derive(Clone, Copy)]
struct View {
    plot: Rect,
    span: (f64, f64),
    range: (f64, f64),
}

impl View {
    fn x(&self, frame: f64) -> f32 {
        // In the middle of a frame, as in the timeline.
        self.plot.left() + ((frame - self.span.0) / (self.span.1 - self.span.0)) as f32 * self.plot.width()
    }
    fn y(&self, value: f64) -> f32 {
        self.plot.bottom() - ((value - self.range.0) / (self.range.1 - self.range.0)) as f32 * self.plot.height()
    }
    fn at(&self, frame: f64, value: f64) -> Pos2 {
        pos2(self.x(frame), self.y(value))
    }
    fn frame(&self, x: f32) -> f64 {
        self.span.0 + ((x - self.plot.left()) / self.plot.width()) as f64 * (self.span.1 - self.span.0)
    }
    fn value(&self, y: f32) -> f64 {
        self.range.0 + ((self.plot.bottom() - y) / self.plot.height()) as f64 * (self.range.1 - self.range.0)
    }
    fn of(&self, p: Pos2) -> (f64, f64) {
        (self.frame(p.x), self.value(p.y))
    }
}

/// What is shown: a property of a layer, in the units that the fields have.
struct Shown<'a> {
    engine: &'a Engine,
    layer: &'a Overlay,
    property: Property,
    /// The numbers it has. One, if x and y are always the same.
    axes: Vec<usize>,
}

impl<'a> Shown<'a> {
    fn new(engine: &'a Engine, layer: &'a Overlay, property: Property) -> Shown<'a> {
        let same = property == Property::Scale && layer.keyframes.scale.iter().all(|k| k.value.get(0) == k.value.get(1));
        let axes = if property.axes() == 2 && !same { vec![0, 1] } else { vec![0] };
        Shown { engine, layer, property, axes }
    }
    fn keys(&self) -> &'a [Keyframe] {
        &self.layer.keyframes[self.property]
    }
    fn written(&self, value: Value, axis: usize) -> f64 {
        let (zero, unit) = scale_of(self.engine, self.layer, self.property, axis);
        ((value.get(axis) - zero) * unit) as f64
    }
    fn at(&self, frame: f64, axis: usize) -> f64 {
        self.written(self.layer.value(self.property, frame), axis)
    }
    fn key(&self, i: usize) -> KeyRef {
        KeyRef { layer: self.layer.id, property: self.property, frame: self.frame(i) }
    }
    fn frame(&self, i: usize) -> i64 {
        self.layer.start + self.keys()[i].at
    }
    fn color(&self, axis: usize) -> Color32 {
        if self.axes.len() == 1 { ACCENT } else { COLORS[axis] }
    }

    /// The axis on which a segment changes most: that is where its handles are.
    fn main_axis(&self, segment: usize) -> usize {
        let by = |axis: usize| (self.written(self.keys()[segment + 1].value, axis) - self.written(self.keys()[segment].value, axis)).abs();
        self.axes.iter().copied().max_by(|a, b| by(*a).total_cmp(&by(*b)).then(b.cmp(a))).unwrap_or(0)
    }

    /// Those that can be seen and dragged: beside selected keyframes.
    fn handles(&self) -> Vec<Handle> {
        let chosen = |i: usize| self.engine.is_keyed(self.key(i));
        let segments = (0..self.keys().len().saturating_sub(1)).filter(|i| self.keys()[*i].easing != Easing::Hold);
        segments.flat_map(|i| [(false, i), (true, i + 1)].into_iter().filter(|(_, key)| chosen(*key)).map(move |(end, _)| Handle { segment: i, end })).collect()
    }

    /// The keyframe a handle belongs to, and where the handle is, as frames and values.
    fn place(&self, h: Handle) -> ((f64, f64), (f64, f64)) {
        let (axis, keys) = (self.main_axis(h.segment), self.keys());
        let point = |i: usize| (self.frame(i) as f64, self.written(keys[i].value, axis));
        let (a, b) = (point(h.segment), point(h.segment + 1));
        let c = keys[h.segment].easing.as_custom().map(f64::from);
        let (x, y) = if h.end { (c[2], c[3]) } else { (c[0], c[1]) };
        (if h.end { b } else { a }, (a.0 + (b.0 - a.0) * x, a.1 + (b.1 - a.1) * y))
    }

    /// Values that go by per frame along a handle.
    fn slope(&self, h: Handle) -> Option<f64> {
        let (key, handle) = self.place(h);
        ((handle.0 - key.0).abs() > 1e-6).then(|| (handle.1 - key.1) / (handle.0 - key.0))
    }

    /// The handle at the other side of the same keyframe.
    fn opposite(&self, h: Handle) -> Option<Handle> {
        let segment = if h.end { Some(h.segment + 1).filter(|s| s + 1 < self.keys().len()) } else { h.segment.checked_sub(1) }?;
        let other = Handle { segment, end: !h.end };
        (self.keys()[segment].easing != Easing::Hold && self.main_axis(segment) == self.main_axis(h.segment)).then_some(other)
    }

    /// Whether the curve goes through the keyframe without a kink, and not just because it stops there.
    fn is_joined(&self, h: Handle) -> bool {
        let slopes = self.slope(h).zip(self.opposite(h).and_then(|o| self.slope(o)));
        slopes.is_some_and(|(a, b)| a.abs() > 1e-4 && (a - b).abs() < a.abs().max(b.abs()) * 0.03)
    }

    /// Its easing with a handle elsewhere.
    fn pulled(&self, h: Handle, to: (f64, f64)) -> Easing {
        let (axis, keys) = (self.main_axis(h.segment), self.keys());
        let point = |i: usize| (self.frame(i) as f64, self.written(keys[i].value, axis));
        let (a, b) = (point(h.segment), point(h.segment + 1));
        let mut c = keys[h.segment].easing.as_custom();
        let i = if h.end { 2 } else { 0 };
        c[i] = ((to.0 - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) as f32;
        // Where nothing changes, there is only time.
        if (b.1 - a.1).abs() > 1e-6 {
            c[i + 1] = ((to.1 - a.1) / (b.1 - a.1)).clamp(-10.0, 10.0) as f32;
        }
        Easing::Custom(c)
    }
}

/// A round number to count by, so that there is room for each.
fn step(span: f64, room: f32, each: f32) -> f64 {
    let least = span / (room / each).max(1.0) as f64;
    let ten = 10f64.powf(least.max(1e-9).log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|n| n * ten).find(|s| *s >= least).unwrap_or(ten * 10.0)
}

impl Graph {
    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, theme::SUNKEN);
        let layer = engine.chosen().filter(|o| !o.is_sound());
        let Some(layer) = layer.filter(|o| !o.keyframes.is_empty()) else {
            self.drag = None;
            let text = if layer.is_some() { "No keyframes. The diamond beside a property in the Layer panel adds one." } else { "No layer selected" };
            let mut job = egui::text::LayoutJob::simple(text.into(), FontId::proportional(13.0), WEAK, area.width() - 24.0);
            job.halign = Align::Center;
            let text = ui.painter().layout_job(job);
            ui.painter().galley(area.center() - vec2(0.0, text.size().y / 2.0), text, WEAK);
            return;
        };
        if self.layer != layer.id {
            *self = Graph { layer: layer.id, seen: self.seen.clone(), ..Default::default() };
        }
        let has = |p: Property| !layer.keyframes[p].is_empty();
        if self.seen != engine.keyed {
            self.seen = engine.keyed.clone();
            let chosen = || engine.keyed.iter().filter(|k| k.layer == layer.id).map(|k| k.property);
            if !chosen().any(|p| Some(p) == self.property) {
                self.property = chosen().next().or(self.property);
            }
        }
        let Some(property) = self.property.filter(|p| has(*p)).or_else(|| layer.keyframes.animated().next()) else { return };
        self.property = Some(property);

        let bar = Rect::from_min_size(area.min, vec2(area.width(), BAR));
        ui.painter().rect_filled(bar, 0.0, theme::PANEL);
        let mut line = ui.new_child(UiBuilder::new().id_salt("bar").max_rect(bar.shrink2(vec2(8.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        self.bar(&mut line, engine, layer, property, out);

        let shown = Shown::new(engine, layer, property);
        let plot = Rect::from_min_max(pos2(area.left() + GUTTER, bar.bottom() + RULER), area.max - vec2(10.0, 8.0));
        if plot.width() > 30.0 && plot.height() > 20.0 {
            self.plot(ui, plot, &shown, out);
        }
    }

    fn bar(&mut self, ui: &mut Ui, engine: &Engine, layer: &Overlay, property: Property, out: &mut Actions) {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding.x = 7.0;
        let animated: Vec<Property> = layer.keyframes.animated().collect();
        if ui.available_width() > 420.0 {
            for p in animated {
                if ui.selectable_label(p == property, p.name()).accessible_name(format!("Graph of {}", p.name().to_lowercase())).clicked() {
                    self.property = Some(p);
                }
            }
        } else {
            let combo = egui::ComboBox::from_id_salt("graph property").width(92.0).selected_text(property.name());
            let menu = combo.show_ui(ui, |ui| animated.into_iter().for_each(|p| _ = ui.selectable_value(&mut self.property, Some(p), p.name())));
            menu.response.accessible_name("Property");
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let fit = egui::Button::new(egui::RichText::new(icon::ARROWS_OUT_LINE_HORIZONTAL).size(15.0)).min_size(vec2(26.0, 24.0));
            if ui.add_enabled(self.span.is_some(), fit).on_hover_text("Fits all keyframes").accessible_name("Fit graph").clicked() {
                self.span = None;
            }
            ui.add_space(4.0);
            interpolations(ui, engine, out);
        });
    }

    fn plot(&mut self, ui: &mut Ui, plot: Rect, shown: &Shown, out: &mut Actions) {
        let (engine, keys) = (shown.engine, shown.keys());
        let (first, last) = (shown.frame(0) as f64, shown.frame(keys.len() - 1) as f64);
        let margin = ((last - first) * 0.06).max(if last > first { 1.0 } else { 6.0 });
        let mut span = self.held.filter(|_| self.drag.is_some()).or(self.span).unwrap_or((first - margin, last + margin));
        let whole = plot.expand2(vec2(0.0, RULER)).with_max_y(plot.bottom());
        let r = ui.interact(whole.with_min_x(plot.left() - 6.0), ui.scope_id().with("plot"), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "Graph"));
        if ui.rect_contains_pointer(whole)
            && let Some(p) = r.hover_pos().filter(|_| self.drag.is_none())
        {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            let by = if scroll.x.abs() > scroll.y.abs() { scroll.x } else { scroll.y };
            if zoom != 1.0 || by != 0.0 {
                let view = View { plot, span, range: self.range };
                let (at, k) = (view.frame(p.x), 1.0 / zoom.clamp(0.2, 5.0) as f64);
                let moved = f64::from(by / plot.width()) * (span.1 - span.0);
                span = (at - (at - span.0) * k - moved, at + (span.1 - at) * k - moved);
                let size = (span.1 - span.0).clamp(4.0, 20_000.0);
                span.1 = span.0 + size;
                self.span = Some(span);
            }
        }
        if self.drag.is_none() {
            self.range = range(shown, span, plot);
            // With the handles, or one could not get back at them.
            let more = (self.range.1 - self.range.0) * f64::from((12.0 / plot.height()).min(0.2));
            for (_, handle) in shown.handles().into_iter().filter(|_| !shown.layer.locked).map(|h| shown.place(h)) {
                if (span.0..=span.1).contains(&handle.0) && !(self.range.0..=self.range.1).contains(&handle.1) {
                    self.range = (self.range.0.min(handle.1 - more), self.range.1.max(handle.1 + more));
                }
            }
        }
        self.held = Some(span);
        let view = View { plot, span, range: self.range };
        let painter = ui.painter_at(whole.with_min_x(plot.left() - GUTTER));
        self.paint_ground(&painter, &view, shown);

        let inside = painter.with_clip_rect(plot.expand2(vec2(6.0, 6.0)).intersect(painter.clip_rect()));
        for &axis in shown.axes.iter().rev() {
            let color = shown.color(axis);
            let points = (0..=plot.width() as usize / 2).map(|i| plot.left() + i as f32 * 2.0).map(|x| view.at(view.frame(x), shown.at(view.frame(x), axis)));
            inside.line(points.collect(), Stroke::new(1.8, color));
            // What it is at each frame, which is all that is ever shown of it.
            if plot.width() as f64 / (span.1 - span.0) > 7.0 {
                for frame in span.0.ceil() as i64..=span.1 as i64 {
                    inside.circle_filled(view.at(frame as f64, shown.at(frame as f64, axis)), 2.2, color);
                }
            }
            if shown.axes.len() > 1 {
                let at = view.at(span.1, shown.at(span.1, axis)) + vec2(-4.0, -3.0);
                inside.text(at, Align2::RIGHT_BOTTOM, ["x", "y"][axis], FontId::proportional(12.0), color);
            }
        }
        let handles = if shown.layer.locked { Vec::new() } else { shown.handles() };
        for h in &handles {
            let (key, handle) = shown.place(*h);
            let (key, handle) = (view.at(key.0, key.1), view.at(handle.0, handle.1));
            inside.line_segment([key, handle], Stroke::new(1.0, WEAK));
            inside.circle(handle, 4.5, Color32::WHITE, Stroke::new(1.0, Color32::BLACK));
            // For whoever cannot see where it is.
            let name = format!("Handle {} frame {}", if h.end { "into" } else { "out of" }, shown.frame(h.segment + usize::from(h.end)) + 1);
            let r = ui.interact(Rect::from_center_size(handle, vec2(18.0, 18.0)).intersect(whole), ui.scope_id().with(("handle", h.segment, h.end)), Sense::hover());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, &name));
        }
        let sight = plot.expand(8.0);
        for i in 0..keys.len() {
            for &axis in &shown.axes {
                let at = view.at(shown.frame(i) as f64, shown.written(keys[i].value, axis));
                if !sight.contains(at) {
                    continue;
                }
                paint_key(&inside, at, motion::how(shown.layer, shown.key(i)), engine.is_keyed(shown.key(i)), motion::SIZE);
                if keys.len() < 200 {
                    let name = format!("{} keyframe{} at frame {}", shown.property.name(), if shown.axes.len() > 1 { [" x", " y"][axis] } else { "" }, shown.frame(i) + 1);
                    let r = ui.interact(Rect::from_center_size(at, vec2(16.0, 16.0)), ui.scope_id().with(("key", keys[i].at, axis)), Sense::hover());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, &name));
                }
            }
        }
        self.point(ui, &r, &view, shown, &handles, &painter, out);
    }

    fn paint_ground(&self, painter: &egui::Painter, view: &View, shown: &Shown) {
        let plot = view.plot;
        painter.rect_filled(plot, 0.0, Color32::from_rgb(24, 24, 26));
        let line = Stroke::new(1.0, theme::LINE.gamma_multiply(0.7));
        let font = FontId::proportional(11.0);
        let by = step(view.span.1 - view.span.0, plot.width(), 46.0).max(1.0);
        // By the numbers that the timeline has, which begin at 1.
        let mut number = ((view.span.0 + 1.0) / by).ceil() * by;
        while number - 1.0 <= view.span.1 {
            let x = view.x(number - 1.0);
            if number < 1.0 && shown.frame(0) >= 0 {
                // The film begins at 1.
                number += by;
                continue;
            }
            painter.vline(x, plot.y_range(), line);
            painter.text(pos2(x.min(plot.right() - 6.0), plot.top() - RULER / 2.0), Align2::CENTER_CENTER, number + 0.0, font.clone(), WEAK);
            number += by;
        }
        let by = step(view.range.1 - view.range.0, plot.height(), 30.0);
        let mut value = (view.range.0 / by).ceil() * by;
        while value <= view.range.1 {
            let zero = value.abs() < by / 100.0;
            painter.hline(plot.x_range(), view.y(value), if zero { Stroke::new(1.0, theme::HOVER) } else { line });
            let text = format!("{}{}", (value * 1000.0).round() / 1000.0 + 0.0, motion::unit(shown.property));
            painter.text(pos2(plot.left() - 8.0, view.y(value)), Align2::RIGHT_CENTER, text, font.clone(), WEAK);
            value += by;
        }
        let now = shown.engine.time() as f64;
        if (view.span.0..=view.span.1).contains(&now) {
            let x = view.x(now);
            painter.vline(x, plot.y_range(), Stroke::new(1.5, Color32::WHITE));
            let tip = [vec2(-5.0, -7.0), vec2(5.0, -7.0), vec2(0.0, 0.0)].map(|v| pos2(x, plot.top()) + v).to_vec();
            painter.add(egui::Shape::convex_polygon(tip, Color32::WHITE, Stroke::NONE));
        }
    }

    /// What the pointer does.
    #[allow(clippy::too_many_arguments)]
    fn point(&mut self, ui: &Ui, r: &egui::Response, view: &View, shown: &Shown, handles: &[Handle], painter: &egui::Painter, out: &mut Actions) {
        let (engine, keys) = (shown.engine, shown.keys());
        let modifiers = ui.input(|i| i.modifiers);
        // The nearest handle or keyframe here. A handle wins, as a keyframe can also be found in the timeline.
        let handle_at = |p: Pos2| {
            let near = handles.iter().map(|h| (view.at(shown.place(*h).1.0, shown.place(*h).1.1).distance(p), *h));
            near.filter(|n| n.0 <= GRAB).min_by(|a, b| a.0.total_cmp(&b.0)).map(|n| n.1)
        };
        let key_at = |p: Pos2| {
            let all = (0..keys.len()).flat_map(|i| shown.axes.iter().map(move |axis| (i, *axis)));
            let near = all.map(|(i, axis)| (view.at(shown.frame(i) as f64, shown.written(keys[i].value, axis)).distance(p), i, axis));
            near.filter(|n| n.0 <= GRAB).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, i, axis)| (i, axis))
        };
        let on_curve = |p: Pos2| shown.axes.iter().any(|axis| (view.y(shown.at(view.frame(p.x), *axis)) - p.y).abs() < 7.0);
        let on_ruler = |p: Pos2| p.y < view.plot.top();
        let goto = |p: Pos2| Action::Goto { pos: engine.project.pos_at((view.frame(p.x).round() as i64).max(0)).max(0) as usize };

        if r.drag_started_by(PointerButton::Primary)
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = Some(match (handle_at(p), key_at(p)) {
                _ if on_ruler(p) => Drag::Scrub,
                (Some(handle), _) => Drag::Handle { layer: Box::new(shown.layer.clone()), handle, joined: shown.is_joined(handle) },
                (None, Some((i, axis))) => {
                    let key = shown.key(i);
                    let keys = match () {
                        _ if engine.is_keyed(key) => engine.keyed.clone(),
                        _ if modifiers.shift => toggled(&engine.keyed, [key]),
                        _ => vec![key],
                    };
                    let from = (key.frame, shown.written(shown.keys()[i].value, axis));
                    let moving = Moving::new(&engine.project, &keys);
                    out.push(Action::SelectKeyframes { keys });
                    Drag::Keys { moving, from, axis: (shown.axes.len() > 1).then_some(axis) }
                }
                (None, None) => Drag::Marquee { from: view.of(p) },
            });
        }
        if r.clicked()
            && let Some(p) = r.interact_pointer_pos()
        {
            match key_at(p) {
                _ if on_ruler(p) => out.push(goto(p)),
                Some((i, _)) => {
                    let key = [shown.key(i)];
                    out.push(Action::SelectKeyframes { keys: if modifiers.shift { toggled(&engine.keyed, key) } else { key.to_vec() } });
                }
                None if handle_at(p).is_some() => {}
                None if r.double_clicked() && on_curve(p) && !shown.layer.locked => {
                    let frame = view.frame(p.x).round() as i64;
                    out.push(Action::SetKeyframe { id: shown.layer.id, property: shown.property, frame: Some(frame), value: None, easing: None });
                    out.push(Action::SelectKeyframes { keys: vec![KeyRef { frame, ..shown.key(0) }] });
                }
                None if !modifiers.shift => out.push(Action::SelectKeyframes { keys: Vec::new() }),
                None => {}
            }
        }
        if let Some(p) = r.hover_pos().filter(|_| self.drag.is_none()) {
            ui.ctx().set_cursor_icon(match () {
                _ if on_ruler(p) => CursorIcon::PointingHand,
                _ if handle_at(p).is_some() || key_at(p).is_some() => CursorIcon::Grab,
                _ if on_curve(p) => CursorIcon::PointingHand,
                _ => CursorIcon::Crosshair,
            });
            if let Some((i, _)) = key_at(p).filter(|_| handle_at(p).is_none()) {
                let how = motion::how(shown.layer, shown.key(i)).map_or("Custom", Interpolation::name);
                let value = motion::text(engine, shown.layer, shown.property, shown.keys()[i].value);
                r.clone().on_hover_text_at_pointer(format!("Frame {}  {value}  ({how})\nDrag to change. Shift keeps the frame or the value.", shown.frame(i) + 1));
            } else if handle_at(p).is_none() && on_curve(p) && !on_ruler(p) {
                r.clone().on_hover_text_at_pointer("Double-click to add a keyframe");
            }
        }
        let released = r.drag_stopped() && ui.input(|i| i.pointer.primary_released());
        if let (Some(drag), Some(p)) = (&self.drag, r.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos()))) {
            let to = view.of(p);
            match drag {
                Drag::Scrub => {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                    let goto = goto(p);
                    if goto != (Action::Goto { pos: engine.pos }) {
                        out.push(goto);
                    }
                }
                Drag::Keys { moving, from, axis } => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    let start = view.at(from.0 as f64, from.1);
                    // With Shift only the way it has gone farther.
                    let (over, up) = (!modifiers.shift || (p.x - start.x).abs() >= (p.y - start.y).abs(), !modifiers.shift || (p.y - start.y).abs() > (p.x - start.x).abs());
                    let by = if over { to.0.round() as i64 - from.0 } else { 0 };
                    let unit = scale_of(engine, shown.layer, shown.property, 0).1;
                    let more = if up && (p.y - start.y).abs() > 2.0 { (to.1 - from.1) as f32 / unit } else { 0.0 };
                    let (layers, keys) = moving.to(by, &|property, v| match axis {
                        _ if property != shown.property => v,
                        Some(axis) => v.with(*axis, v.get(*axis) + more),
                        None => (0..property.axes()).fold(v, |v, axis| v.with(axis, v.get(axis) + more)),
                    });
                    let news = layers.iter().any(|l| engine.project.overlay(l.id).is_some_and(|o| o.keyframes != l.keyframes));
                    if news {
                        out.push(Action::PutKeyframes { layers, select: Some(keys) });
                    }
                }
                Drag::Handle { layer, handle, joined } => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    let before = Shown { layer, axes: shown.axes.clone(), ..*shown };
                    let mut keyframes = layer.keyframes.clone();
                    let track = &mut keyframes[shown.property];
                    track[handle.segment].easing = before.pulled(*handle, to);
                    // Without a kink before, without one after. Alt makes one.
                    if let (true, false, Some(other)) = (*joined, modifiers.alt, before.opposite(*handle)) {
                        let ((t, v), (x, _)) = before.place(other);
                        let slope = (to.1 - v) / if (to.0 - t).abs() > 0.05 { to.0 - t } else { 0.05 };
                        track[other.segment].easing = before.pulled(other, (x, v + (x - t) * slope));
                    }
                    if keyframes != shown.layer.keyframes {
                        out.push(Action::PutKeyframes { layers: vec![LayerKeyframes { id: layer.id, keyframes }], select: None });
                    }
                }
                Drag::Marquee { from } => {
                    let around = Rect::from_two_pos(view.at(from.0, from.1), p);
                    painter.rect(around, 0.0, ACCENT.gamma_multiply(0.12), Stroke::new(1.0, ACCENT), StrokeKind::Inside);
                    if released {
                        let inside = |i: usize| shown.axes.iter().any(|axis| around.contains(view.at(shown.frame(i) as f64, shown.written(shown.keys()[i].value, *axis))));
                        let found = (0..shown.keys().len()).filter(|i| inside(*i)).map(|i| shown.key(i));
                        let before = if modifiers.shift { engine.keyed.clone() } else { Vec::new() };
                        out.push(Action::SelectKeyframes { keys: before.into_iter().chain(found).collect() });
                    }
                }
            }
        }
        if r.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            self.drag = None;
        }
        if r.secondary_clicked()
            && let Some(p) = r.interact_pointer_pos()
        {
            let key = key_at(p).map(|(i, _)| shown.key(i));
            self.on_keys = key.is_some();
            out.extend(key.filter(|k| !engine.is_keyed(*k)).map(|k| Action::SelectKeyframes { keys: vec![k] }));
        }
        if self.on_keys {
            r.context_menu(|ui| {
                ui.set_min_width(190.0);
                motion::key_entries(ui, engine, out);
            });
        }
    }
}

/// The lowest and highest value there is to see, with some room.
fn range(shown: &Shown, span: (f64, f64), plot: Rect) -> (f64, f64) {
    let samples = (0..=60).map(|i| span.0 + (span.1 - span.0) * f64::from(i) / 60.0);
    let keys = (0..shown.keys().len()).map(|i| shown.frame(i) as f64).filter(|f| (span.0..=span.1).contains(f));
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for frame in samples.chain(keys) {
        for axis in &shown.axes {
            let v = shown.at(frame, *axis);
            (low, high) = (low.min(v), high.max(v));
        }
    }
    let least = if shown.property == Property::Rotation { 10.0 } else { 5.0 };
    let more = ((high - low) * f64::from((26.0 / plot.height()).min(0.3))).max(if high - low < 1e-3 { least } else { 0.0 });
    (low - more, high + more)
}

/// A button for each kind, for the selected keyframes.
pub fn interpolations(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let (now, any) = (engine.keyed_how(), !engine.keyed.is_empty());
    let down = ui.layout().prefer_right_to_left();
    let mut all = Interpolation::ALL;
    if down {
        all.reverse();
    }
    for how in all {
        let tip = match how {
            Interpolation::Linear => "Linear: an even speed on either side".to_owned(),
            Interpolation::Ease => engine.hint("Easy ease: slows to a stop and speeds up from it", Command::EasyEase),
            Interpolation::Smooth => "Smooth (auto Bézier): goes through without stopping".to_owned(),
            Interpolation::Hold => "Hold: stays, and jumps at the next keyframe".to_owned(),
        };
        let r = ui.add_enabled(any, egui::Button::selectable(now == Some(how), "").min_size(vec2(26.0, 24.0)));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, any, now == Some(how), how.name()));
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(if any { 1.0 } else { 0.4 });
        let color = if now == Some(how) { ACCENT } else { TEXT };
        paint_key(&painter, r.rect.center(), Some(how), color == ACCENT, 5.0);
        if r.on_hover_text(tip).on_disabled_hover_text("Select keyframes first").clicked() {
            out.push(Action::InterpolateKeyframes { keys: None, how });
        }
    }
}
