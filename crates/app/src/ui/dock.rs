//! Shows the panels where the user has put them: tabs and stacks, the edges between them that can be
//! dragged, dragging a panel elsewhere, and panels in windows of their own.

use super::dialogs::Dialogs;
use super::flow::Flow;
use super::theme::{self, ACCENT, TEXT, WEAK};
use super::{Actions, App, SECTIONS, inspector, now};
use crate::action::{Action, DEFAULT_LAYOUT};
use crate::engine::Engine;
use crate::panels::{self, Group, Node, Pane, Panels, Place, Side};
use eframe::egui::containers::menu::MenuButton;
use eframe::egui::{
    self, Align, Align2, Button, Color32, Context, CursorIcon, FontId, Frame, Id, Key, LayerId, Layout, Margin, Order, Panel, Pos2, Rect,
    Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

/// Height of the bar with the tabs, by which a group is moved.
const TABS: f32 = panels::BAR;
/// How far from the edge of the main window a panel goes along all of it.
const EDGE: f32 = 18.0;
/// Of the line that shows where a panel goes.
const LINE: f32 = 4.0;
/// The least width of a column in a stack, if there is more than one.
const COLUMN: f32 = 260.0;

/// What there is of a drag, and what could be hit with it. Positions are on the screen, because a panel
/// can be dragged from one window to another.
#[derive(Default)]
pub struct Dock {
    drag: Option<Drag>,
    /// Whether what is dragged was still there in this pass.
    held: bool,
    dropped: bool,
    zones: Vec<Zone>,
    /// All windows with panels, those of their own first.
    windows: Vec<(Option<u64>, Rect)>,
    /// Where it would go, from the pass before.
    aim: Option<Aim>,
    /// Where windows were when they opened. Telling the system where they are now would hold them there.
    opened: BTreeMap<u64, Opened>,
    /// When a collapsed group was opened by a click, whose second one must not close it again.
    expanded: Option<Instant>,
    /// One of a stack that was just opened, to bring it into sight.
    reveal: Option<Pane>,
    /// Whether the viewer was drawn in this pass.
    viewer: bool,
}

struct Opened {
    at: Option<[f32; 2]>,
    size: [f32; 2],
    collapsed: bool,
    /// When that changed: until the window has followed, its size means nothing.
    since: Instant,
}

#[derive(Clone, Copy)]
struct Drag {
    pane: Pane,
    /// With its whole group.
    all: bool,
    at: Pos2,
    /// Into a window of its own, whatever is under it, as in Premiere: with ⌘ held down.
    loose: bool,
}

/// A group as it was drawn.
struct Zone {
    window: Option<u64>,
    area: Rect,
    stacked: bool,
    /// Collapsed, and whether upright.
    slim: Option<bool>,
    /// The panels in it that are shown, and where their tabs or sections are.
    panels: Vec<(Pane, Rect)>,
}

/// What happens if it is let go of now.
#[derive(Clone)]
struct Aim {
    window: Option<u64>,
    /// None = there is no room for it here.
    place: Option<Place>,
    /// The landing zone: the group, or the whole window, that it goes to.
    zone: Rect,
    /// The seam that it goes into.
    line: Rect,
    /// The room it will have there.
    room: Rect,
}

impl Dock {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn cancel(&mut self) {
        self.drag = None;
    }

    fn moves(&self, zone: &Zone, pane: Pane) -> bool {
        self.drag.is_some_and(|d| d.pane == pane || d.all && zone.panels.iter().any(|(p, _)| *p == d.pane))
    }

    /// Lets a panel be dragged by its tab or title, or its group by the bar.
    fn grab(&mut self, r: &Response, pane: Pane, all: bool, origin: Vec2) {
        if r.drag_started_by(egui::PointerButton::Primary) {
            self.drag = r.interact_pointer_pos().map(|p| Drag { pane, all, at: p + origin, loose: false });
        }
        if let Some(drag) = self.drag.as_mut().filter(|d| d.pane == pane && d.all == all) {
            self.held |= r.dragged() || r.drag_stopped();
            drag.at = r.interact_pointer_pos().map_or(drag.at, |p| p + origin);
            drag.loose = r.ctx.input(|i| i.modifiers.command);
            self.dropped |= r.drag_stopped();
        }
        if r.dragged() && self.drag.is_some() {
            let refused = self.aim.as_ref().is_some_and(|a| a.place.is_none());
            r.ctx.set_cursor_icon(if refused { CursorIcon::NotAllowed } else { CursorIcon::Grabbing });
        }
    }

    /// Where it would go. Every place in a window leads somewhere, except where it is already.
    fn aim(&self, panels: &Panels, shown: &BTreeSet<Pane>) -> Option<Aim> {
        let Drag { pane, all, at, loose } = self.drag?;
        let under = self.windows.iter().find(|(_, r)| r.contains(at));
        if loose || under.is_none() {
            let own = panels.window_of(pane).filter(|w| all || w.node.panels().len() == 1).map(|w| w.size);
            let size = own.unwrap_or(pane.usual());
            let from = at - vec2(60.0, 14.0);
            let place = Some(Place::Window { at: Some(from.into()), size: Some(size) });
            let room = Rect::from_min_size(from, size.into());
            return Some(Aim { window: under.and_then(|u| u.0), place, zone: Rect::NOTHING, line: Rect::NOTHING, room });
        }
        let (window, whole) = *under?;
        // How large it becomes there, if everything still has room afterwards.
        let landing = |place: &Place| {
            let mut after = panels.clone();
            after.move_to(pane, all, place.clone()).ok()?;
            let shown: BTreeSet<Pane> = shown.iter().copied().filter(|p| window.is_some() || after.window_of(*p).is_none()).collect();
            let tree = after.tree_of(pane);
            let [w, h] = tree.least(&shown);
            let fits = window.is_some() || w <= whole.width() + 0.5 && h <= whole.height() + 0.5;
            tree.size_of(pane, whole.size().into(), &shown).filter(|_| fits)
        };
        let at_side = |place: Place, side: Side, zone: Rect| {
            let size = landing(&place)?;
            let room = part_of(zone, side, size[side.down() as usize]);
            Some(Aim { window, place: Some(place), zone, line: part_of(zone, side, LINE), room })
        };
        let zone = self.zones.iter().find(|z| z.window == window && z.area.contains(at));
        // Along a whole side of the window. A collapsed group there is hardly wider than that.
        let near_edge = if zone.is_some_and(|z| z.slim.is_some()) { 6.0 } else { EDGE };
        if window.is_none() {
            let near = [at.x - whole.left(), whole.right() - at.x, at.y - whole.top(), whole.bottom() - at.y];
            let edge = Side::ALL.into_iter().zip(near).filter(|(_, d)| *d < near_edge);
            if let Some(aim) = edge.into_iter().find_map(|(side, _)| at_side(Place::Edge { side }, side, whole)) {
                return Some(aim);
            }
        }

        let zone = zone?;
        let anchor = zone.panels.first()?.0;
        let own = zone.panels.iter().any(|(p, _)| *p == pane);
        if own && (all || zone.panels.len() == 1) {
            return None;
        }
        let area = zone.area;
        let body = area.with_min_y((area.top() + TABS).min(area.bottom() - 1.0));
        let refused = Some(Aim { window, place: None, zone: area, line: Rect::NOTHING, room: area });
        let into = |before: Option<Pane>, line: Rect, room: Rect| {
            let place = Place::With { panel: anchor, before };
            landing(&place)?;
            Some(Aim { window, place: Some(place), zone: area, line, room })
        };
        let after = |pane: Pane| zone.panels.iter().map(|p| p.0).skip_while(|p| *p != pane).nth(1);
        let has_big = zone.panels.iter().any(|(p, _)| p.fills());

        if zone.slim == Some(true) {
            let next = zone.panels.iter().find(|(_, r)| at.y < r.center().y);
            let y = next.map(|(_, r)| r.top()).or(zone.panels.last().map(|(_, r)| r.bottom())).unwrap_or(area.top());
            let line = Rect::from_x_y_ranges(area.x_range(), y - LINE / 2.0..=y + LINE / 2.0);
            return into(next.map(|n| n.0), line, Rect::NOTHING).or(refused);
        }
        if zone.stacked {
            let near = [(Side::Left, at.x - area.left()), (Side::Right, area.right() - at.x), (Side::Bottom, area.bottom() - at.y)];
            let beside = near.into_iter().find(|(side, d)| *d < if side.down() { 24.0 } else { (area.width() * 0.2).min(56.0) });
            if let Some(aim) = beside.and_then(|(side, _)| at_side(Place::Beside { panel: anchor, side, size: self.share(panels, pane, anchor, side, area) }, side, area)) {
                return Some(aim);
            }
            // Between two of them: the one that is nearest, and which half of it.
            let (near, rect) = *zone.panels.iter().min_by(|a, b| a.1.distance_to_pos(at).total_cmp(&b.1.distance_to_pos(at)))?;
            let below = at.y > rect.center().y;
            let y = if below { rect.bottom() } else { rect.top() }.clamp(body.top() + 2.0, body.bottom() - 2.0);
            let line = Rect::from_x_y_ranges(rect.x_range().shrink(4.0), y - LINE / 2.0..=y + LINE / 2.0);
            return into(if below { after(near) } else { Some(near) }, line, Rect::NOTHING).or(refused);
        }
        let seam = |x: f32| Rect::from_x_y_ranges(x - LINE / 2.0..=x + LINE / 2.0, area.top()..=area.top() + TABS);
        // Among the tabs.
        if at.y < body.top() || zone.slim.is_some() {
            let next = zone.panels.iter().find(|(_, r)| at.x < r.center().x);
            let x = next.map(|(_, r)| r.left()).or(zone.panels.last().map(|(_, r)| r.right())).unwrap_or(area.left());
            let room = if zone.slim.is_some() { Rect::NOTHING } else { body };
            return into(next.map(|n| n.0), seam(x.max(area.left() + LINE / 2.0)), room).or(refused);
        }
        // At the nearest side. In the middle it joins the group, but nothing covers the picture or the timeline.
        let (x, y) = ((at.x - body.left()) / body.width(), (at.y - body.top()) / body.height());
        let mut sides: Vec<_> = Side::ALL.into_iter().zip([x, 1.0 - x, y, 1.0 - y]).collect();
        sides.sort_by(|a, b| a.1.total_cmp(&b.1));
        if !has_big && sides[0].1 > 0.27 {
            let x = zone.panels.last().map_or(area.left(), |(_, r)| r.right());
            return if own { None } else { into(None, seam(x), body).or(refused) };
        }
        let beside = |side| at_side(Place::Beside { panel: anchor, side, size: self.share(panels, pane, anchor, side, area) }, side, area);
        sides.into_iter().find_map(|(side, _)| beside(side)).or(refused)
    }

    fn share(&self, panels: &Panels, pane: Pane, anchor: Pane, side: Side, area: Rect) -> Option<f32> {
        Some(panels.share(pane, anchor, side, if side.down() { area.height() } else { area.width() }))
    }
}

const TAB_FONT: FontId = FontId::proportional(12.0);

fn tab_width(ui: &Ui, pane: Pane) -> f32 {
    ui.painter().layout_no_wrap(pane.title().to_owned(), TAB_FONT, TEXT).size().x + 22.0
}

fn small_button(symbol: &str) -> Button<'_> {
    Button::new(RichText::new(symbol).size(16.0).color(WEAK)).frame(false).min_size(vec2(24.0, 24.0))
}

/// The way a group goes when it is collapsed to this side, or comes back.
fn arrow(away: Side, back: bool) -> &'static str {
    match (away, back) {
        (Side::Left, false) | (Side::Right, true) => icon::CARET_DOUBLE_LEFT,
        (Side::Right, false) | (Side::Left, true) => icon::CARET_DOUBLE_RIGHT,
        (Side::Top, false) | (Side::Bottom, true) => icon::CARET_DOUBLE_UP,
        (Side::Bottom, false) | (Side::Top, true) => icon::CARET_DOUBLE_DOWN,
    }
}

/// The strip along one side.
fn part_of(area: Rect, side: Side, size: f32) -> Rect {
    match side {
        Side::Left => area.with_max_x(area.left() + size),
        Side::Right => area.with_min_x(area.right() - size),
        Side::Top => area.with_max_y(area.top() + size),
        Side::Bottom => area.with_min_y(area.bottom() - size),
    }
    .intersect(area)
}

/// How the points of a window lie on the screen. The backend does not always know.
fn origin(ctx: &Context) -> Vec2 {
    ctx.input(|i| i.viewport().inner_rect).map_or(Vec2::ZERO, |r| r.min.to_vec2())
}

/// Those that have something to show, wherever they are.
fn useful(engine: &Engine) -> BTreeSet<Pane> {
    let hidden = &engine.settings.panels.hidden;
    Pane::ALL.into_iter().filter(|p| !hidden.contains(p) && (*p != Pane::Angles || !engine.project.angles.is_empty())).collect()
}

/// Those that are in the main window.
fn docked(engine: &Engine) -> BTreeSet<Pane> {
    let panels = &engine.settings.panels;
    let with_big = |p: Pane| panels.main.group_of(p).is_some_and(|g| g.panels.iter().any(|p| p.fills() && panels.window_of(*p).is_none()));
    useful(engine).into_iter().filter(|p| panels.window_of(*p).is_none() && (engine.ui.inspector || with_big(*p))).collect()
}

/// The panels of a group that are shown, and which is in front.
fn front(group: &Group, shown: &BTreeSet<Pane>) -> (Vec<Pane>, Option<Pane>) {
    let all: Vec<Pane> = group.panels.iter().copied().filter(|p| shown.contains(p)).collect();
    let front = group.front.filter(|f| all.contains(f)).or(all.first().copied());
    (all, front)
}

impl App {
    /// All panels, in the room that is left of the main window and in windows of their own.
    pub(super) fn docks(&mut self, ui: &mut Ui, out: &mut Actions) {
        self.dock.zones.clear();
        self.dock.windows.clear();
        (self.dock.held, self.dock.viewer) = (false, false);
        self.own_windows(ui.ctx(), out);

        let area = ui.available_rect_before_wrap();
        self.dock.windows.push((None, area.translate(origin(ui.ctx()))));
        ui.painter().rect_filled(area, 0.0, theme::BACKDROP);
        let shown = docked(&self.engine);
        let tree = self.engine.settings.panels.main.clone();
        self.node(ui, area, &tree, Side::Top, None, &mut Vec::new(), &shown, out);
        if !self.dock.viewer {
            // They are in the viewer else, and an export has to be seen.
            self.messages(ui, out);
        }
        self.paint_drag(ui.ctx(), None);

        self.dock.aim = self.dock.aim(&self.engine.settings.panels, &useful(&self.engine));
        if self.dock.drag.is_some() {
            ui.ctx().request_repaint();
        }
        if std::mem::take(&mut self.dock.dropped)
            && let (Some(drag), Some(Aim { place: Some(to), .. })) = (self.dock.drag.take(), self.dock.aim.take())
        {
            out.push(Action::MovePanel { panel: drag.pane, to, group: drag.all });
        }
        if !self.dock.held {
            self.dock.drag = None;
        }
    }

    fn own_windows(&mut self, ctx: &Context, out: &mut Actions) {
        let shown = useful(&self.engine);
        let windows: Vec<_> = self.engine.settings.panels.windows.iter().filter(|w| w.node.has(&shown)).cloned().collect();
        self.dock.opened.retain(|id, _| windows.iter().any(|w| w.id == *id));
        for window in windows {
            let collapsed = window.node.is_collapsed(&shown);
            let wanted = if collapsed { [window.size[0], TABS] } else { window.size };
            let new = Opened { at: window.at, size: wanted, collapsed, since: Instant::now() };
            let opened = self.dock.opened.entry(window.id).or_insert(new);
            let follow = opened.collapsed != collapsed;
            if follow {
                (opened.collapsed, opened.since) = (collapsed, Instant::now());
            }
            let (at, size, settled) = (opened.at, opened.size, opened.since.elapsed().as_secs_f32() > 1.0);
            let titles: Vec<_> = window.node.panels().into_iter().filter(|p| shown.contains(p)).map(Pane::title).collect();
            let mut builder = ViewportBuilder::default()
                .with_title(titles.join(", "))
                .with_inner_size(size)
                .with_min_inner_size(if collapsed { [160.0, TABS] } else { window.node.least(&shown) })
                .with_drag_and_drop(true);
            if let Some(at) = at {
                builder = builder.with_position(at);
            }
            let id = ViewportId::from_hash_of(("panels", window.id));
            ctx.show_viewport_immediate(id, builder, |ui, class| {
                let ctx = ui.ctx().clone();
                // Without windows of the system it is drawn in the main one.
                let inside = class == ViewportClass::EmbeddedWindow;
                if !inside {
                    self.gesture(&ctx);
                    self.flip.notice(&ctx, &self.engine.settings.shortcuts);
                    self.keys(&ctx, out);
                    self.dropped_files(&ctx, out);
                }
                if self.engine.ui.dialog.is_some() {
                    ui.disable();
                }
                let area = ui.available_rect_before_wrap();
                ui.painter().rect_filled(area, 0.0, theme::PANEL);
                self.dock.windows.push((Some(window.id), area.translate(origin(&ctx))));
                if collapsed {
                    self.slim(ui, area.with_max_y(area.top() + TABS), &window.node, false, Side::Top, Some(window.id), &shown, out);
                } else {
                    self.node(ui, area, &window.node, Side::Top, Some(window.id), &mut Vec::new(), &shown, out);
                }
                ui.advance_cursor_after_rect(area);
                self.paint_drag(&ctx, Some(window.id));
                if inside {
                    return;
                }
                if follow {
                    ctx.send_viewport_cmd(ViewportCommand::InnerSize(wanted.into()));
                }
                self.show_focus(&ctx);
                self.show_cursor(&ctx);
                let info = ctx.input(|i| i.viewport().clone());
                if info.close_requested() {
                    out.push(Action::CloseWindow { window: window.id });
                } else if let (Some(outer), Some(inner)) = (info.outer_rect, info.inner_rect)
                    && !info.minimized.unwrap_or(false)
                {
                    // While it is collapsed it keeps the height it will have again.
                    let size = match (settled, collapsed) {
                        (false, _) => window.size.into(),
                        (true, true) => vec2(inner.width().round(), window.size[1]),
                        (true, false) => inner.size().round(),
                    };
                    let at = outer.min.round();
                    let known = window.at.is_some_and(|a| Pos2::from(a).distance(at) < 1.0) && (Vec2::from(window.size) - size).length() < 1.0;
                    if !known && size.min_elem() > 50.0 {
                        out.push(Action::PlaceWindow { window: window.id, at: Some(at.into()), size: size.into() });
                    }
                }
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self, ui: &mut Ui, area: Rect, node: &Node, away: Side, window: Option<u64>, path: &mut Vec<usize>, shown: &BTreeSet<Pane>,
        out: &mut Actions,
    ) {
        let (parts, down) = match node {
            Node::Group(group) if group.collapsed => {
                return self.slim(ui, area.with_max_y(area.top() + TABS), node, false, away, window, shown, out);
            }
            Node::Group(group) => return self.group(ui, area, group, away, window, shown, out),
            Node::Row(parts) => (parts, false),
            Node::Column(parts) => (parts, true),
        };
        let total = if down { area.height() } else { area.width() };
        let panels::Split { here, collapsed, wanted, flexible, sizes } = panels::split(parts, down, total, shown);
        let mut from = if down { area.top() } else { area.left() };
        let mut edges = Vec::new();
        for (n, size) in sizes.iter().enumerate() {
            let rect = if down { Rect::from_x_y_ranges(area.x_range(), from..=from + size) } else { Rect::from_x_y_ranges(from..=from + size, area.y_range()) };
            from += size;
            let node = &parts[here[n]].node;
            // To where it goes when it is collapsed.
            let to_start = n < flexible || n == flexible && n + 1 < sizes.len();
            let away = match (down, to_start) {
                (true, true) => Side::Top,
                (true, false) => Side::Bottom,
                (false, true) => Side::Left,
                (false, false) => Side::Right,
            };
            if collapsed[n] {
                self.slim(ui, rect, node, !down, away, window, shown, out);
            } else {
                path.push(here[n]);
                self.node(ui, rect, node, away, window, path, shown, out);
                path.pop();
            }
            if n + 1 < sizes.len() {
                edges.push(from);
            }
        }
        // After what they lie between, so that they are on top of it.
        for (n, at) in edges.into_iter().enumerate() {
            let (cross, along) = if down { (area.x_range(), at) } else { (area.y_range(), at) };
            let strip = |half: f32| {
                let across = along - half..=along + half;
                if down { Rect::from_x_y_ranges(cross, across) } else { Rect::from_x_y_ranges(across, cross) }
            };
            // The one that changes; the flexible one takes the rest. What is collapsed between them moves along.
            let open = |i: &usize| !collapsed[*i];
            let Some(changes) = (if n < flexible { (0..=n).rev().find(open) } else { (n + 1..sizes.len()).find(open) }) else {
                ui.painter().rect_filled(strip(0.5), 0.0, theme::LINE);
                continue;
            };
            let titles = parts[here[changes]].node.panels().into_iter().find(|p| shown.contains(p)).map_or("", Pane::title);
            let r = ui.interact(strip(4.0), ui.scope_id().with(("edge", window, &*path, here[n])), Sense::drag());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, format!("Resize {titles}")));
            let active = (r.hovered() || r.dragged()) && !self.dock.dragging();
            ui.painter().rect_filled(strip(if active { 1.0 } else { 0.5 }), 0.0, if active { ACCENT } else { theme::LINE });
            if active {
                ui.ctx().set_cursor_icon(if down { CursorIcon::ResizeVertical } else { CursorIcon::ResizeHorizontal });
            }
            // Where the pointer is counts, not how far it went: past the limit it has to come back first.
            if r.dragged()
                && let Some(p) = r.interact_pointer_pos()
            {
                let p = if down { p.y } else { p.x };
                let start = |n: usize| sizes[..n].iter().sum::<f32>() + if down { area.top() } else { area.left() };
                let wish = if changes <= n { p - start(changes) - (start(n + 1) - start(changes + 1)) } else { start(changes + 1) - p - (start(changes) - start(n + 1)) };
                let most = sizes[changes] + sizes[flexible] - wanted[flexible].1;
                let new = wish.clamp(wanted[changes].1, most.max(wanted[changes].1)).round();
                if (new - sizes[changes]).abs() >= 1.0 {
                    // All of them as they are seen, not as they would be with more room.
                    let mut all: Vec<f32> = parts.iter().map(|p| p.size).collect();
                    for (n, i) in here.iter().enumerate().filter(|(n, _)| *n != flexible && !collapsed[*n]) {
                        all[*i] = sizes[n];
                    }
                    all[here[changes]] = new;
                    out.push(Action::SizePanels { window, path: path.clone(), sizes: all });
                }
            }
        }
    }

    /// What is collapsed: a bar with the titles of all its groups, or upright a strip. A click opens it again.
    #[allow(clippy::too_many_arguments)]
    fn slim(&mut self, ui: &mut Ui, area: Rect, node: &Node, upright: bool, away: Side, window: Option<u64>, shown: &BTreeSet<Pane>, out: &mut Actions) {
        let groups = node.groups(shown);
        let share = if upright { vec2(0.0, area.height()) } else { vec2(area.width(), 0.0) } / groups.len().max(1) as f32;
        for (i, group) in groups.into_iter().enumerate() {
            let size = if upright { vec2(area.width(), share.y) } else { vec2(share.x, area.height()) };
            let rect = Rect::from_min_size(area.min + share * i as f32, size);
            self.slim_group(ui, rect, group, upright, away, window, shown, out);
            if i > 0 {
                let line = if upright { rect.with_max_y(rect.top() + 1.0) } else { rect.with_max_x(rect.left() + 1.0) };
                ui.painter().rect_filled(line, 0.0, theme::LINE);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn slim_group(&mut self, ui: &mut Ui, area: Rect, group: &Group, upright: bool, away: Side, window: Option<u64>, shown: &BTreeSet<Pane>, out: &mut Actions) {
        let (all, Some(first)) = front(group, shown) else { return };
        let origin = origin(ui.ctx());
        let salt = ("group", if group.stacked { all[0] } else { first });
        let mut ui = ui.new_child(UiBuilder::new().id_salt(salt).max_rect(area).layout(Layout::top_down(Align::Min)));
        ui.set_clip_rect(area.intersect(ui.clip_rect()));
        let several = all.len() > 1;
        let grip = ui.interact(area, ui.scope_id().with("bar"), Sense::CLICK | Sense::DRAG);
        grip.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} group", all[0].title())));
        let lit = grip.hovered() && !self.dock.dragging();
        ui.painter().rect_filled(area, 0.0, if lit { theme::LINE } else { theme::SUNKEN });
        if lit {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        self.dock.grab(&grip, first, several, origin);
        grip.context_menu(|ui| pane_menu(ui, &self.engine, first, several, group, window, out));

        // The button that opens it is where the one was that closed it, or as near as can be.
        let button = if upright { area.with_max_y(area.top() + TABS) } else { area.with_min_x(area.right() - 60.0) };
        let mut tools = ui.new_child(UiBuilder::new().id_salt("tools").max_rect(button.shrink2(vec2(if upright { 1.0 } else { 4.0 }, 0.0))).layout(Layout::right_to_left(Align::Center)));
        tools.spacing_mut().item_spacing.x = 2.0;
        if upright {
            let below = button.translate(vec2(0.0, TABS)).shrink2(vec2(1.0, 0.0));
            let mut menu = ui.new_child(UiBuilder::new().id_salt("menu").max_rect(below).layout(Layout::right_to_left(Align::Center)));
            self.menu_button(&mut menu, first, group, window, out);
        } else {
            self.menu_button(&mut tools, first, group, window, out);
        }
        let expand = tools.add(small_button(arrow(away, true))).on_hover_text("Expand").accessible_name(format!("{} group: expand", all[0].title()));
        if expand.clicked() || grip.clicked() {
            self.dock.expanded = Some(Instant::now());
            out.push(Action::CollapsePanels { panel: first, on: false });
        }
        grip.on_hover_text("Click to expand, drag to move");

        let room = if upright { area.with_min_y(button.bottom() + TABS) } else { area.with_max_x(tools.min_rect().left()) };
        let lengths: Vec<f32> = all.iter().map(|p| tab_width(&ui, *p)).collect();
        let length = if upright { room.height() } else { room.width() };
        let squeeze = (length / lengths.iter().sum::<f32>()).min(1.0);
        let mut zone = Zone { window, area: area.translate(origin), stacked: false, slim: Some(upright), panels: Vec::new() };
        let mut from = 0.0;
        for (pane, length) in all.iter().zip(lengths.iter().map(|l| l * squeeze)) {
            let rect = if upright {
                Rect::from_min_size(room.min + vec2(0.0, from), vec2(room.width(), length))
            } else {
                Rect::from_min_size(room.min + vec2(from, 0.0), vec2(length, room.height()))
            };
            from += length;
            let r = ui.interact(rect, ui.scope_id().with(("title", pane)), Sense::click_and_drag());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, false, format!("{} panel", pane.title())));
            if r.hovered() {
                ui.painter().rect_filled(rect, 0.0, theme::RAISED);
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let color = if r.hovered() { TEXT } else { WEAK };
            let mut job = egui::text::LayoutJob::simple_singleline(pane.title().to_owned(), TAB_FONT, color);
            job.wrap = egui::text::TextWrapping::truncate_at_width((length - 12.0).max(8.0));
            let text = ui.painter().layout_job(job);
            let size = text.size();
            if upright {
                // Read from top to bottom, as on the back of a book.
                let at = pos2(rect.center().x + size.y / 2.0, rect.center().y - size.x / 2.0);
                ui.painter().add(egui::epaint::TextShape::new(at, text, color).with_angle(std::f32::consts::FRAC_PI_2));
            } else {
                ui.painter().galley(rect.center() - size / 2.0, text, color);
            }
            if r.clicked() {
                (self.dock.expanded, self.dock.reveal) = (Some(Instant::now()), Some(*pane));
                out.push(Action::ShowPanel { panel: *pane, on: true });
            }
            self.dock.grab(&r, *pane, false, origin);
            r.context_menu(|ui| pane_menu(ui, &self.engine, *pane, false, group, window, out));
            r.on_hover_text(format!("{}. Click to expand, drag to move.", pane.title()));
            zone.panels.push((*pane, rect.translate(origin)));
        }
        self.dock.zones.push(zone);
    }

    /// The menu of a panel wherever one right-clicks in it, except on what has opened a menu of its own. After
    /// all that is in it, to know that.
    #[allow(clippy::too_many_arguments)]
    fn body_menu(&self, ui: &Ui, rect: Rect, pane: Pane, all: bool, group: &Group, window: Option<u64>, out: &mut Actions) {
        let rect = rect.intersect(ui.clip_rect());
        // It only says where the menu is, and takes nothing away from what is there.
        let r = ui.interact(rect, ui.scope_id().with(("body", pane, all)), Sense::hover());
        let menu = egui::Popup::context_menu(&r);
        let at = ui.input(|i| i.pointer.secondary_clicked().then(|| i.pointer.interact_pos()).flatten());
        let free = menu.is_open() || !egui::Popup::is_any_open(ui.ctx());
        let here = free && at.is_some_and(|at| rect.contains(at)) && ui.rect_contains_pointer(rect);
        menu.open_memory(here.then_some(egui::SetOpenCommand::Bool(true))).show(|ui| {
            let title = if all { "Panel group" } else { pane.title() };
            ui.weak(title);
            pane_menu(ui, &self.engine, pane, all, group, window, out);
        });
    }

    fn menu_button(&self, tools: &mut Ui, first: Pane, group: &Group, window: Option<u64>, out: &mut Actions) {
        let name = if group.stacked { "Panel group menu".to_owned() } else { format!("{} panel menu", first.title()) };
        MenuButton::from_button(small_button(icon::DOTS_THREE_VERTICAL))
            .ui(tools, |ui| pane_menu(ui, &self.engine, first, group.stacked, group, window, out))
            .0
            .on_hover_text("Panel menu")
            .accessible_name(name);
    }

    /// Whether a double click collapses a group. Not the one that has just opened it.
    fn closes(&self, r: &Response) -> bool {
        r.double_clicked() && self.dock.expanded.is_none_or(|at| at.elapsed().as_secs_f32() > 0.6)
    }

    #[allow(clippy::too_many_arguments)]
    fn group(&mut self, ui: &mut Ui, area: Rect, group: &Group, away: Side, window: Option<u64>, shown: &BTreeSet<Pane>, out: &mut Actions) {
        let (all, Some(first)) = front(group, shown) else { return };
        let origin = origin(ui.ctx());
        let clip = area.intersect(ui.clip_rect());
        // By the panel, so that it stays the same one to egui wherever it goes.
        let salt = ("group", if group.stacked { all[0] } else { first });
        let mut ui = ui.new_child(UiBuilder::new().id_salt(salt).max_rect(area).layout(Layout::top_down(Align::Min)));
        ui.set_clip_rect(clip);
        ui.painter().rect_filled(area, 0.0, theme::PANEL);
        let mut zone = Zone { window, area: area.translate(origin), stacked: group.stacked, slim: None, panels: Vec::new() };

        // Under the tabs: what is free of it moves the whole group. Everything it does is in its menu too, so it
        // is no control that one could go to with the keyboard.
        let bar = Rect::from_min_size(area.min, vec2(area.width(), TABS));
        let several = all.len() > 1;
        let grip = ui.interact(bar, ui.scope_id().with("bar"), Sense::CLICK | Sense::DRAG);
        grip.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} group", all[0].title())));
        let lit = grip.hovered() && !self.dock.dragging();
        ui.painter().rect_filled(bar, 0.0, if lit { theme::LINE } else { theme::SUNKEN });
        if lit {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        self.dock.grab(&grip, first, several, origin);
        grip.context_menu(|ui| pane_menu(ui, &self.engine, first, several, group, window, out));
        let mut tools = ui.new_child(UiBuilder::new().id_salt("tools").max_rect(bar.shrink2(vec2(4.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
        tools.spacing_mut().item_spacing.x = 2.0;
        self.menu_button(&mut tools, first, group, window, out);
        let collapse = tools.add(small_button(arrow(away, false))).on_hover_text("Collapse to the title. Double-clicking the title does the same.");
        if collapse.accessible_name(format!("{} group: collapse", all[0].title())).clicked() || self.closes(&grip) {
            out.push(Action::CollapsePanels { panel: first, on: true });
        }

        if group.stacked {
            let at = bar.left_center() + vec2(9.0, 0.0);
            ui.painter().text(at, Align2::LEFT_CENTER, icon::DOTS_SIX, FontId::proportional(16.0), if lit { TEXT } else { WEAK });
            grip.on_hover_text("Drag to move these panels together, double-click to collapse them. Drag a title to move one.");
            let inner = area.with_min_y(bar.bottom()).shrink2(vec2(10.0, 2.0));
            ui.scope_builder(UiBuilder::new().id_salt("stack").max_rect(inner), |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    // Room for the scroll bar, whether it is there or not, or all would move when it comes.
                    ui.set_width(ui.available_width() - 12.0);
                    let mut sections = Vec::new();
                    Flow::show(ui, COLUMN, |flow| {
                        for pane in &all {
                            let line = !flow.at_top();
                            let rect = flow.add(|ui| {
                                let rect = ui.scope(|ui| {
                                    if line {
                                        ui.separator();
                                    }
                                    ui.push_id(pane, |ui| self.section(ui, *pane, group, window, origin, out));
                                });
                                rect.response.rect
                            });
                            let rect = Rect::from_min_size(rect.min, vec2(flow.width(), rect.height())).expand2(vec2(8.0, 4.0));
                            sections.push((*pane, rect));
                            zone.panels.push((*pane, rect.translate(origin)));
                        }
                    });
                    for (pane, rect) in sections {
                        self.body_menu(ui, rect, pane, false, group, window, out);
                    }
                });
            });
            self.body_menu(&ui, area.with_min_y(bar.bottom()), first, true, group, window, out);
            self.dock.zones.push(zone);
            return;
        }
        if lit {
            grip.on_hover_text(if several { "Drag to move these panels together, double-click to collapse them" } else { "Drag to move the panel, double-click to collapse it" });
        }

        // The buttons of the panel are beside the tabs, or below them if they would hide one.
        let widths: Vec<f32> = all.iter().map(|p| tab_width(&ui, *p)).collect();
        let needed: f32 = widths.iter().sum();
        let below = several && area.width() < needed + 156.0;
        if !below {
            inspector::buttons(&mut tools, &self.engine, first, out);
        }
        let room = tools.min_rect().left();
        let squeeze = ((room - bar.left()) / needed).min(1.0);
        let mut tabs = ui.new_child(UiBuilder::new().id_salt("tabs").max_rect(bar.with_max_x(room)).layout(Layout::left_to_right(Align::Center)));
        tabs.set_clip_rect(bar.with_max_x(room).intersect(clip));
        tabs.spacing_mut().item_spacing.x = 0.0;
        for (pane, width) in all.iter().zip(widths) {
            let r = self.tab(&mut tabs, *pane, width * squeeze, *pane == first, several, origin, out);
            zone.panels.push((*pane, r.rect.translate(origin)));
            r.context_menu(|ui| pane_menu(ui, &self.engine, *pane, false, group, window, out));
        }
        self.dock.zones.push(zone);

        let mut rest = area.with_min_y(bar.bottom());
        if below && inspector::has_buttons(&self.engine, first) {
            let row = Rect::from_min_size(rest.min, vec2(rest.width(), 28.0));
            let builder = UiBuilder::new().id_salt("buttons").max_rect(row.shrink2(vec2(10.0, 0.0))).layout(Layout::right_to_left(Align::Center));
            inspector::buttons(&mut ui.new_child(builder), &self.engine, first, out);
            rest.min.y = row.bottom() - 4.0;
        }
        ui.scope_builder(UiBuilder::new().id_salt("content").max_rect(rest), |ui| {
            ui.set_clip_rect(rest.intersect(clip));
            self.content(ui, first, out);
        });
        self.body_menu(&ui, rest, first, false, group, window, out);
    }

    #[allow(clippy::too_many_arguments)]
    fn tab(&mut self, ui: &mut Ui, pane: Pane, width: f32, front: bool, several: bool, origin: Vec2, out: &mut Actions) -> Response {
        let mut job = egui::text::LayoutJob::simple_singleline(pane.title().to_owned(), TAB_FONT, if front { TEXT } else { WEAK });
        job.wrap = egui::text::TextWrapping::truncate_at_width((width - 12.0).max(8.0));
        let text = ui.painter().layout_job(job);
        let (rect, r) = ui.allocate_exact_size(vec2(width, TABS), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, front, format!("{} panel", pane.title())));
        if front || r.hovered() {
            ui.painter().rect_filled(rect, 0.0, if front { theme::PANEL } else { theme::RAISED });
        }
        if front && several {
            ui.painter().rect_filled(rect.with_min_y(rect.bottom() - 2.0), 0.0, ACCENT);
        }
        let at = rect.center() - text.size() / 2.0;
        ui.painter().galley(at, text, TEXT);
        if self.closes(&r) {
            out.push(Action::CollapsePanels { panel: pane, on: true });
        } else if r.clicked() {
            out.push(Action::ShowPanel { panel: pane, on: true });
        }
        if r.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        self.dock.grab(&r, pane, false, origin);
        r.on_hover_text(format!("{}. Drag to move, double-click to collapse, right-click for more.", pane.title()))
    }

    /// One panel of a stack: a title that opens and closes it, with room for buttons at its right end,
    /// which stay when it is closed.
    fn section(&mut self, ui: &mut Ui, pane: Pane, group: &Group, window: Option<u64>, origin: Vec2, out: &mut Actions) {
        let name = SECTIONS.iter().find(|s| s.0 == pane).map_or("", |s| s.1);
        let open = !self.engine.settings.collapsed.contains(name);
        let title = inspector::title(&self.engine, pane);
        ui.add_space(4.0);
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click_and_drag());
        let verb = if open { "Collapse" } else { "Expand" };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{verb} {title}")));
        let color = if r.hovered() { Color32::WHITE } else { TEXT };
        let caret = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
        let font = FontId::proportional(13.0);
        let x = ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, caret, font.clone(), color).right();
        // Its buttons are at the right, whatever the title is.
        let mut tools = ui.new_child(UiBuilder::new().id_salt("tools").max_rect(rect).layout(Layout::right_to_left(Align::Center)));
        if rect.width() < 220.0 {
            tools.spacing_mut().item_spacing.x = 0.0;
        }
        inspector::buttons(&mut tools, &self.engine, pane, out);
        let room = if inspector::has_buttons(&self.engine, pane) { tools.min_rect().left() } else { rect.right() } - x - 11.0;
        let mut job = egui::text::LayoutJob::simple_singleline(title.to_owned(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(10.0));
        let text = ui.painter().layout_job(job);
        let (at, wide) = (pos2(x + 7.0, rect.center().y - text.size().y / 2.0), text.size().x);
        ui.painter().galley(at, text, color);
        let x = at.x + wide;
        if r.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if r.hovered() && wide + 22.0 < room {
            ui.painter().text(pos2(x + 8.0, rect.center().y), Align2::LEFT_CENTER, icon::DOTS_SIX_VERTICAL, FontId::proportional(14.0), WEAK);
        }
        self.dock.grab(&r, pane, false, origin);
        if r.clicked() {
            out.push(Action::CollapseSection { section: name.to_owned(), on: open });
        }
        r.context_menu(|ui| pane_menu(ui, &self.engine, pane, false, group, window, out));
        r.on_hover_text(format!("{verb}. Drag to move the panel, right-click for more."));
        let reveal = self.dock.reveal.take_if(|p| *p == pane).is_some();
        if inspector::just_chosen(ui, &self.engine, pane, out) || reveal {
            ui.scroll_to_rect_animation(rect, Some(Align::TOP), egui::style::ScrollAnimation::none());
        }
        if open {
            self.contents(ui, pane, out);
        }
    }

    /// What is under a tab, with the room it was given.
    fn content(&mut self, ui: &mut Ui, pane: Pane, out: &mut Actions) {
        let frame = Frame::new().fill(theme::PANEL).inner_margin(Margin::symmetric(10, 6));
        match pane {
            Pane::Viewer => {
                self.dock.viewer = true;
                Panel::bottom("now").frame(frame).exact_size(now::height(&self.engine, ui.max_rect().width())).resizable(false).show(ui, |ui| {
                    self.now.show(ui, &self.engine, out);
                });
                self.picture(ui, out);
            }
            Pane::Graph => self.graph.show(ui, &self.engine, out),
            Pane::Timeline => self.timeline.show(ui, &self.engine, &mut self.images, out),
            _ => {
                let inner = ui.max_rect().shrink2(vec2(10.0, 6.0));
                ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                        inspector::just_chosen(ui, &self.engine, pane, out);
                        ui.set_width(ui.available_width() - if pane == Pane::Angles { 8.0 } else { 12.0 });
                        self.contents(ui, pane, out);
                    });
                });
            }
        }
    }

    /// Of those that can be as high as they like.
    fn contents(&mut self, ui: &mut Ui, pane: Pane, out: &mut Actions) {
        if pane != Pane::Angles {
            return inspector::show(ui, &self.engine, pane, out);
        }
        if let Some(angle) = self.angles.show(ui, &self.engine, &mut self.images, out) {
            self.dialogs.rename_angle(angle, self.engine.project.angle_name(angle));
        }
    }

    /// Shows where a panel would go: the zone it lands in, a line at the seam, and the room it gets.
    fn paint_drag(&self, ctx: &Context, window: Option<u64>) {
        let Some(drag) = self.dock.drag else { return };
        let origin = origin(ctx);
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique(("drag", window))));
        // What is on its way is faint where it was.
        for zone in self.dock.zones.iter().filter(|z| z.window == window) {
            for (_, rect) in zone.panels.iter().filter(|(p, _)| self.dock.moves(zone, *p)) {
                painter.rect_filled(rect.intersect(zone.area).translate(-origin), 0.0, Color32::from_black_alpha(130));
            }
        }
        let mut says = "";
        if let Some(aim) = &self.dock.aim {
            says = match aim.place {
                None => "No room here",
                Some(Place::Window { .. }) => "New window",
                _ => "",
            };
            if aim.window == window {
                let shift = |rect: Rect| rect.translate(-origin);
                if aim.zone.is_positive() {
                    painter.rect_stroke(shift(aim.zone), 0.0, Stroke::new(1.0, ACCENT.gamma_multiply(0.7)), StrokeKind::Inside);
                }
                if aim.place.is_none() {
                    painter.rect_filled(shift(aim.zone), 0.0, Color32::from_black_alpha(110));
                } else if aim.room.is_positive() {
                    painter.rect_filled(shift(aim.room), 0.0, ACCENT.gamma_multiply(0.16));
                }
                if says == "New window" {
                    painter.rect_stroke(shift(aim.room), 4.0, Stroke::new(1.5, ACCENT), StrokeKind::Inside);
                }
                if aim.line.is_positive() {
                    painter.rect_filled(shift(aim.line), LINE / 2.0, ACCENT);
                }
            }
        }
        if self.dock.windows.iter().find(|(_, r)| r.contains(drag.at)).is_some_and(|(w, _)| *w == window) {
            let count = if drag.all { self.dock.zones.iter().find(|z| z.panels.iter().any(|(p, _)| *p == drag.pane)).map_or(1, |z| z.panels.len()) } else { 1 };
            let title = if count > 1 { format!("{count} panels") } else { drag.pane.title().to_owned() };
            let text = if says.is_empty() { title } else { format!("{title}  ·  {says}") };
            let text = painter.layout_no_wrap(text, FontId::proportional(12.0), theme::ON_ACCENT);
            // Beside the pointer, and never out of sight.
            let size = text.size() + vec2(16.0, 8.0);
            let most = ctx.content_rect().max - size - vec2(4.0, 4.0);
            let chip = Rect::from_min_size((drag.at - origin + vec2(14.0, 12.0)).min(most), size);
            painter.rect_filled(chip, 5.0, ACCENT);
            painter.galley(chip.min + vec2(8.0, 4.0), text, theme::ON_ACCENT);
        }
    }

    /// Esc, while a panel is dragged. True if it was for that.
    pub(super) fn cancel_drag(&mut self, ctx: &Context) -> bool {
        let cancel = self.dock.dragging() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        if cancel {
            self.dock.cancel();
        }
        cancel
    }
}

/// All that dragging does, without dragging. `all`: with the whole group.
fn pane_menu(ui: &mut Ui, engine: &Engine, pane: Pane, all: bool, group: &Group, window: Option<u64>, out: &mut Actions) {
    let panels = &engine.settings.panels;
    let shown = if window.is_some() { useful(engine) } else { docked(engine) };
    ui.set_min_width(170.0);
    let several = group.panels.iter().filter(|p| shown.contains(p)).count() > 1;
    if several {
        ui.weak("Show group as");
        let big = group.panels.iter().find(|p| p.fills());
        for (on, symbol, name) in [(true, icon::ROWS, "Stack"), (false, icon::TABS, "Tabs")] {
            let button = Button::selectable(group.stacked == on && !group.collapsed, format!("{symbol}  {name}"));
            let r = ui.add_enabled(!on || big.is_none(), button).accessible_name(name);
            if r.clicked() {
                out.push(Action::StackPanels { panel: pane, on });
            }
            if let Some(big) = big {
                r.on_disabled_hover_text(format!("{} needs all the room, so it cannot be part of a stack", big.title()));
            }
        }
    }
    let name = match (group.collapsed, several) {
        (true, _) => "Expand",
        (false, true) => "Collapse group",
        (false, false) => "Collapse panel",
    };
    if ui.button(format!("{}  {name}", if group.collapsed { icon::ARROWS_OUT_LINE_VERTICAL } else { icon::ARROWS_IN_LINE_VERTICAL })).accessible_name(name).clicked() {
        out.push(Action::CollapsePanels { panel: pane, on: !group.collapsed });
    }
    ui.separator();
    let mut go = |to| out.push(Action::MovePanel { panel: pane, to, group: all });
    if ui.button("Open in new window").clicked() {
        go(Place::Window { at: None, size: None });
    }
    if window.is_some() && ui.button("Return to main window").clicked() {
        go(Place::Back);
    }
    ui.menu_button("Move to", |ui| {
        for (side, name) in Side::ALL.into_iter().zip(["Left side", "Right side", "Top", "Bottom"]) {
            if ui.button(name).clicked() {
                go(Place::Edge { side });
            }
        }
    });
    ui.menu_button("Group with", |ui| {
        let others = Pane::ALL.into_iter().filter(|p| !group.panels.contains(p) && useful(engine).contains(p));
        for other in others {
            let stacked = panels.tree_of(other).group_of(other).is_some_and(|g| g.stacked);
            if ui.add_enabled(!(stacked && if all { group.panels.iter().any(|p| p.fills()) } else { pane.fills() }), Button::new(other.title())).clicked() {
                go(Place::With { panel: other, before: None });
            }
        }
    });
    ui.separator();
    let close: Vec<Pane> = if all { group.panels.clone() } else { vec![pane] };
    let name = if close.len() > 1 { "Close these panels" } else { "Close panel" };
    if ui.add_enabled(!close.contains(&Pane::Viewer), Button::new(name)).clicked() {
        out.extend(close.into_iter().map(|panel| Action::ShowPanel { panel, on: false }));
    }
}

/// The same for a panel that has a menu of its own where it was clicked.
pub fn panel_entry(ui: &mut Ui, engine: &Engine, pane: Pane, out: &mut Actions) {
    let panels = &engine.settings.panels;
    let Some(group) = panels.tree_of(pane).group_of(pane) else { return };
    ui.separator();
    ui.menu_button(format!("{} panel", pane.title()), |ui| {
        pane_menu(ui, engine, pane, false, group, panels.window_of(pane).map(|w| w.id), out);
    });
}

/// Whether a panel can be seen, and not only its title.
pub fn is_open(engine: &Engine, pane: Pane) -> bool {
    let panels = &engine.settings.panels;
    let group = panels.tree_of(pane).group_of(pane);
    let front = |g: &Group| g.stacked || g.panels.iter().filter(|p| !panels.hidden.contains(p)).count() < 2 || g.front == Some(pane);
    useful(engine).contains(&pane) && (docked(engine).contains(&pane) || panels.window_of(pane).is_some()) && group.is_some_and(|g| !g.collapsed && front(g))
}

/// Saved layouts, and which panels are open.
pub fn layout_menu(ui: &mut Ui, engine: &Engine, dialogs: &mut Dialogs, out: &mut Actions) {
    let settings = &engine.settings;
    let button = Button::new(format!("{}  Layout", icon::LAYOUT));
    MenuButton::from_button(button)
        .ui(ui, |ui| {
            ui.set_min_width(210.0);
            ui.weak("Layouts");
            if ui.add(Button::selectable(settings.layout.is_none(), {
                if settings.layout.is_none() && settings.panels != Panels::default() { format!("{DEFAULT_LAYOUT} (changed)") } else { DEFAULT_LAYOUT.into() }
            })).on_hover_text("The layout the app comes with").accessible_name(DEFAULT_LAYOUT).clicked() {
                out.push(Action::UseLayout { name: None });
            }
            for layout in &settings.layouts {
                let chosen = settings.layout.as_ref() == Some(&layout.name);
                let changed = chosen && (layout.panels != settings.panels || layout.collapsed != settings.collapsed);
                let text = if changed { format!("{} (changed)", layout.name) } else { layout.name.clone() };
                let tip = if changed { "Click to go back to it as it was saved" } else { "Arranges the panels as they were saved" };
                if ui.add(Button::selectable(chosen, text)).on_hover_text(tip).accessible_name(&layout.name).clicked() {
                    out.push(Action::UseLayout { name: Some(layout.name.clone()) });
                }
            }
            ui.separator();
            if let Some(name) = &settings.layout
                && ui.button(format!("Update “{name}”")).on_hover_text("Saves the panels as they are now under this name").clicked()
            {
                out.push(Action::SaveLayout { name: name.clone() });
            }
            if ui.button("Save layout as…").clicked() {
                dialogs.name_layout(&format!("Layout {}", settings.layouts.len() + 1));
            }
            if !settings.layouts.is_empty() {
                ui.menu_button("Delete layout", |ui| {
                    for layout in &settings.layouts {
                        if ui.button(&layout.name).accessible_name(format!("Delete {}", layout.name)).clicked() {
                            out.push(Action::DeleteLayout { name: layout.name.clone() });
                        }
                    }
                });
            }
            ui.separator();
            ui.weak("Panels");
            for pane in Pane::ALL.into_iter().filter(|p| *p != Pane::Viewer && (*p != Pane::Angles || !engine.project.angles.is_empty())) {
                let mut on = !settings.panels.hidden.contains(&pane);
                if ui.checkbox(&mut on, pane.title()).accessible_name(format!("Show {}", pane.title())).changed() {
                    out.push(Action::ShowPanel { panel: pane, on });
                }
            }
        })
        .0
        .on_hover_text("Saved layouts and open panels")
        .accessible_name("Layout");
}
