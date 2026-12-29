//! Shows the panels where the user has put them: tabs and stacks, the edges between them that can be
//! dragged, dragging a panel elsewhere, and panels in windows of their own.

use super::dialogs::Dialogs;
use super::theme::{self, ACCENT, TEXT, WEAK};
use super::{Actions, App, SECTIONS, inspector, now};
use crate::action::{Action, DEFAULT_LAYOUT};
use crate::engine::Engine;
use crate::panels::{self, Group, Node, Pane, Panels, Place, Side};
use eframe::egui::containers::menu::MenuButton;
use eframe::egui::{
    self, Align, Align2, Button, Color32, Context, CursorIcon, FontId, Frame, Id, Key, LayerId, Layout, Margin, Order, Panel, Pos2, Rect,
    Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, ViewportBuilder, ViewportClass, ViewportId, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::{BTreeMap, BTreeSet};

/// Height of the row with the tabs.
const TABS: f32 = 26.0;
/// How far from the edge of the main window a panel goes along all of it.
const EDGE: f32 = 14.0;

/// What there is of a drag, and what could be hit with it. Positions are on the screen, because a panel
/// can be dragged from one window to another.
#[derive(Default)]
pub struct Dock {
    drag: Option<(Pane, Pos2)>,
    /// Whether the panel that is dragged was still there in this pass.
    held: bool,
    dropped: bool,
    zones: Vec<Zone>,
    /// All windows with panels, those of their own first.
    windows: Vec<(Option<u64>, Rect)>,
    /// Where it would go, from the pass before.
    target: Option<Target>,
    /// Where windows were when they opened. Telling the system where they are now would hold them there.
    opened: BTreeMap<u64, (Option<[f32; 2]>, [f32; 2])>,
}

/// A group as it was drawn.
struct Zone {
    window: Option<u64>,
    area: Rect,
    stacked: bool,
    /// The panels in it that are shown, and where their tabs or sections are.
    panels: Vec<(Pane, Rect)>,
}

#[derive(Clone)]
struct Target {
    window: Option<u64>,
    place: Place,
    preview: Rect,
    /// It is a line between two others.
    line: bool,
}

impl Dock {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn cancel(&mut self) {
        self.drag = None;
    }

    /// Lets a panel be dragged by its tab or title.
    fn grab(&mut self, r: &Response, pane: Pane, origin: Vec2) {
        if r.drag_started_by(egui::PointerButton::Primary) {
            self.drag = r.interact_pointer_pos().map(|p| (pane, p + origin));
        }
        if let Some((dragged, at)) = &mut self.drag
            && *dragged == pane
        {
            self.held |= r.dragged() || r.drag_stopped();
            *at = r.interact_pointer_pos().map_or(*at, |p| p + origin);
            self.dropped |= r.drag_stopped();
        }
        if r.dragged() {
            r.ctx.set_cursor_icon(CursorIcon::Grabbing);
        } else if r.hovered() {
            r.ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
    }

    /// Where a panel would go if it were let go of now.
    fn aim(&self, panels: &Panels, shown: &BTreeSet<Pane>) -> Option<Target> {
        let (pane, at) = self.drag?;
        let Some((window, all)) = self.windows.iter().find(|(_, r)| r.contains(at)) else {
            // Out of every window: into one of its own, under the pointer.
            let alone = panels.window_of(pane).filter(|w| w.node.panels().len() == 1).map(|w| w.size);
            let place = Place::Window { at: Some((at - vec2(60.0, 14.0)).into()), size: alone };
            return Some(Target { window: None, place, preview: Rect::NOTHING, line: false });
        };
        let target = |place, preview, line| Some(Target { window: *window, place, preview, line });
        // A narrow part of the picture is still better than none, but not one that nothing fits in.
        let fits = |place: &Place| {
            let mut after = panels.clone();
            after.move_to(pane, place.clone()).is_ok() && {
                let [w, h] = after.tree_of(pane).least(shown);
                window.is_some() || w <= all.width() + 0.5 && h <= all.height() + 0.5
            }
        };
        if window.is_none() {
            let near = [at.x - all.left(), all.right() - at.x, at.y - all.top(), all.bottom() - at.y];
            for (side, _) in Side::ALL.into_iter().zip(near).filter(|(_, d)| *d < EDGE) {
                let place = Place::Edge { side };
                if fits(&place) {
                    return target(place, part_of(*all, side, pane.usual()[side.down() as usize]), false);
                }
            }
        }
        let zone = self.zones.iter().find(|z| z.window == *window && z.area.contains(at))?;
        let first = zone.panels.first()?.0;
        let alone = zone.panels.len() == 1 && first == pane;
        if alone {
            return None;
        }
        let area = zone.area;
        let joins = !(zone.stacked && pane.fills());
        // Among the tabs.
        if !zone.stacked && at.y < area.top() + TABS {
            let next = zone.panels.iter().find(|(_, r)| at.x < r.center().x);
            let x = next.or(zone.panels.last()).map_or(area.left(), |(_, r)| if next.is_some() { r.left() } else { r.right() });
            let line = Rect::from_x_y_ranges(x - 1.5..=x + 1.5, area.top()..=area.top() + TABS);
            return target(Place::With { panel: first, before: next.map(|n| n.0) }, line, true);
        }
        // Along a side.
        let (wide, high) = ((area.width() * 0.25).min(110.0), if zone.stacked { 14.0 } else { (area.height() * 0.25).min(80.0) });
        let near = [(at.x - area.left()) / wide, (area.right() - at.x) / wide, (at.y - area.top()) / high, (area.bottom() - at.y) / high];
        let mut sides: Vec<_> = Side::ALL.into_iter().zip(near).filter(|(_, d)| *d < 1.0).collect();
        sides.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (side, _) in sides {
            let half = if side.down() { area.height() } else { area.width() } / 2.0;
            let picture = zone.panels.iter().any(|(p, _)| *p == Pane::Viewer);
            let size = if picture { half.min(pane.usual()[side.down() as usize]) } else { half };
            let place = Place::Beside { panel: first, side, size: Some(size) };
            if fits(&place) {
                return target(place, part_of(area, side, size), false);
            }
        }
        if zone.stacked {
            let next = zone.panels.iter().find(|(_, r)| at.y < r.center().y);
            let y = next.or(zone.panels.last()).map_or(area.top(), |(_, r)| if next.is_some() { r.top() } else { r.bottom() });
            let y = y.clamp(area.top() + 2.0, area.bottom() - 2.0);
            let line = Rect::from_x_y_ranges(area.x_range().shrink(6.0), y - 1.5..=y + 1.5);
            return target(Place::With { panel: first, before: next.map(|n| n.0) }, line, true).filter(|_| joins);
        }
        if zone.panels.iter().any(|(p, _)| *p == Pane::Viewer) {
            // On the picture it stays loose, as in Photoshop: a tab over the picture would hide it.
            let size = pane.usual();
            let from = at - vec2(60.0, 14.0);
            let place = Place::Window { at: Some(from.into()), size: None };
            return target(place, Rect::from_min_size(from, size.into()).intersect(area), false);
        }
        target(Place::With { panel: first, before: None }, area.with_min_y(area.top() + TABS), false)
    }
}

const TAB_FONT: FontId = FontId::proportional(12.0);

fn tab_width(ui: &Ui, pane: Pane) -> f32 {
    ui.painter().layout_no_wrap(pane.title().to_owned(), TAB_FONT, TEXT).size().x + 22.0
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
        self.dock.held = false;
        self.own_windows(ui.ctx(), out);

        let area = ui.available_rect_before_wrap();
        self.dock.windows.push((None, area.translate(origin(ui.ctx()))));
        ui.painter().rect_filled(area, 0.0, theme::BACKDROP);
        let shown = docked(&self.engine);
        let tree = self.engine.settings.panels.main.clone();
        self.node(ui, area, &tree, None, &mut Vec::new(), &shown, out);
        self.paint_drag(ui.ctx(), None);

        let panels = &self.engine.settings.panels;
        self.dock.target = self.dock.aim(panels, &useful(&self.engine));
        if self.dock.drag.is_some() {
            ui.ctx().request_repaint();
        }
        if std::mem::take(&mut self.dock.dropped)
            && let (Some((panel, _)), Some(target)) = (self.dock.drag.take(), self.dock.target.take())
        {
            out.push(Action::MovePanel { panel, to: target.place });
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
            let (at, size) = *self.dock.opened.entry(window.id).or_insert((window.at, window.size));
            let titles: Vec<_> = window.node.panels().into_iter().filter(|p| shown.contains(p)).map(Pane::title).collect();
            let mut builder = ViewportBuilder::default()
                .with_title(titles.join(", "))
                .with_inner_size(size)
                .with_min_inner_size(window.node.least(&shown))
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
                    self.flip.notice(&ctx);
                    self.keys(&ctx, out);
                    self.dropped_files(&ctx, out);
                }
                if self.engine.ui.dialog.is_some() {
                    ui.disable();
                }
                let area = ui.available_rect_before_wrap();
                ui.painter().rect_filled(area, 0.0, theme::PANEL);
                self.dock.windows.push((Some(window.id), area.translate(origin(&ctx))));
                self.node(ui, area, &window.node, Some(window.id), &mut Vec::new(), &shown, out);
                ui.advance_cursor_after_rect(area);
                self.paint_drag(&ctx, Some(window.id));
                if inside {
                    return;
                }
                self.show_focus(&ctx);
                self.show_cursor(&ctx);
                let info = ctx.input(|i| i.viewport().clone());
                if info.close_requested() {
                    out.push(Action::CloseWindow { window: window.id });
                } else if let (Some(outer), Some(inner)) = (info.outer_rect, info.inner_rect)
                    && !info.minimized.unwrap_or(false)
                {
                    let (at, size) = (outer.min.round(), inner.size().round());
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
        &mut self, ui: &mut Ui, area: Rect, node: &Node, window: Option<u64>, path: &mut Vec<usize>, shown: &BTreeSet<Pane>, out: &mut Actions,
    ) {
        let (parts, down) = match node {
            Node::Group(group) => return self.group(ui, area, group, window, shown, out),
            Node::Row(parts) => (parts, false),
            Node::Column(parts) => (parts, true),
        };
        let axis = down as usize;
        let here: Vec<usize> = (0..parts.len()).filter(|i| parts[*i].node.has(shown)).collect();
        if here.is_empty() {
            return;
        }
        let some: Vec<_> = here.iter().map(|i| &parts[*i]).collect();
        let flexible = panels::flexible(&some, shown);
        let wanted: Vec<_> = some.iter().map(|p| (p.size, p.node.least(shown)[axis])).collect();
        let total = if down { area.height() } else { area.width() };
        let sizes = panels::lengths(&wanted, flexible, total);
        let mut from = if down { area.top() } else { area.left() };
        let mut edges = Vec::new();
        for (n, size) in sizes.iter().enumerate() {
            let rect = if down { Rect::from_x_y_ranges(area.x_range(), from..=from + size) } else { Rect::from_x_y_ranges(from..=from + size, area.y_range()) };
            from += size;
            path.push(here[n]);
            self.node(ui, rect, &some[n].node, window, path, shown, out);
            path.pop();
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
            // The one that changes; the flexible one takes the rest.
            let changes = if n < flexible { n } else { n + 1 };
            let titles = some[changes].node.panels().into_iter().find(|p| shown.contains(p)).map_or("", Pane::title);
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
                let wish = if changes == n { p - start(n) } else { start(n + 1) + sizes[n + 1] - p };
                let most = sizes[changes] + sizes[flexible] - wanted[flexible].1;
                let new = wish.clamp(wanted[changes].1, most.max(wanted[changes].1)).round();
                if (new - sizes[changes]).abs() >= 1.0 {
                    // All of them as they are seen, not as they would be with more room.
                    let mut all: Vec<f32> = parts.iter().map(|p| p.size).collect();
                    for (n, i) in here.iter().enumerate().filter(|(n, _)| *n != flexible) {
                        all[*i] = sizes[n];
                    }
                    all[here[changes]] = new;
                    out.push(Action::SizePanels { window, path: path.clone(), sizes: all });
                }
            }
        }
    }

    fn group(&mut self, ui: &mut Ui, area: Rect, group: &Group, window: Option<u64>, shown: &BTreeSet<Pane>, out: &mut Actions) {
        let (all, Some(first)) = front(group, shown) else { return };
        let origin = origin(ui.ctx());
        let clip = area.intersect(ui.clip_rect());
        // By the panel, so that it stays the same one to egui wherever it goes.
        let salt = ("group", if group.stacked { all[0] } else { first });
        let mut ui = ui.new_child(UiBuilder::new().id_salt(salt).max_rect(area).layout(Layout::top_down(Align::Min)));
        ui.set_clip_rect(clip);
        ui.painter().rect_filled(area, 0.0, theme::PANEL);
        let mut zone = Zone { window, area: area.translate(origin), stacked: group.stacked, panels: Vec::new() };

        if group.stacked {
            let inner = area.shrink2(vec2(10.0, 4.0));
            ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    // Room for the scroll bar, whether it is there or not, or all would move when it comes.
                    ui.set_width(ui.available_width() - 12.0);
                    for (i, pane) in all.iter().enumerate() {
                        let top = ui.cursor().top();
                        ui.push_id(pane, |ui| self.section(ui, *pane, group, window, origin, out));
                        if i + 1 < all.len() {
                            ui.separator();
                        }
                        let rect = Rect::from_x_y_ranges(area.x_range(), top..=ui.cursor().top());
                        zone.panels.push((*pane, rect.translate(origin)));
                    }
                });
            });
            self.dock.zones.push(zone);
            return;
        }

        let bar = Rect::from_min_size(area.min, vec2(area.width(), TABS));
        ui.painter().rect_filled(bar, 0.0, theme::SUNKEN);
        let mut tools = ui.new_child(UiBuilder::new().id_salt("tools").max_rect(bar.shrink2(vec2(4.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
        tools.spacing_mut().item_spacing.x = 2.0;
        let menu = Button::new(RichText::new(icon::DOTS_THREE_VERTICAL).size(16.0).color(WEAK)).frame(false).min_size(vec2(24.0, 24.0));
        MenuButton::from_button(menu)
            .ui(&mut tools, |ui| self.pane_menu(ui, first, group, window, out))
            .0
            .on_hover_text("Panel menu")
            .accessible_name(format!("{} panel menu", first.title()));
        // The buttons of the panel are beside the tabs, or below them if they would hide one.
        let widths: Vec<f32> = all.iter().map(|p| tab_width(&ui, *p)).collect();
        let needed: f32 = widths.iter().sum();
        let below = all.len() > 1 && area.width() < needed + 130.0;
        if !below {
            inspector::buttons(&mut tools, &self.engine, first, out);
        }
        let room = tools.min_rect().left();
        let squeeze = ((room - bar.left()) / needed).min(1.0);
        let mut tabs = ui.new_child(UiBuilder::new().id_salt("tabs").max_rect(bar.with_max_x(room)).layout(Layout::left_to_right(Align::Center)));
        tabs.set_clip_rect(bar.with_max_x(room).intersect(clip));
        tabs.spacing_mut().item_spacing.x = 0.0;
        for (pane, width) in all.iter().zip(widths) {
            let r = self.tab(&mut tabs, *pane, width * squeeze, *pane == first, all.len() > 1, origin, out);
            zone.panels.push((*pane, r.rect.translate(origin)));
            r.context_menu(|ui| self.pane_menu(ui, *pane, group, window, out));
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
        if r.clicked() {
            out.push(Action::ShowPanel { panel: pane, on: true });
        }
        self.dock.grab(&r, pane, origin);
        r.on_hover_text(format!("{}. Drag to move the panel, right-click for more.", pane.title()))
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
        ui.painter().text(pos2(x + 7.0, rect.center().y), Align2::LEFT_CENTER, title, font, color);
        self.dock.grab(&r, pane, origin);
        if r.clicked() {
            out.push(Action::CollapseSection { section: name.to_owned(), on: open });
        }
        r.context_menu(|ui| self.pane_menu(ui, pane, group, window, out));
        r.on_hover_text(format!("{verb}. Drag to move the panel, right-click for more."));
        let mut tools = ui.new_child(UiBuilder::new().id_salt("tools").max_rect(rect).layout(Layout::right_to_left(Align::Center)));
        inspector::buttons(&mut tools, &self.engine, pane, out);
        if inspector::just_chosen(ui, &self.engine, pane, out) {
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
                Panel::bottom("now").frame(frame).exact_size(now::height(&self.engine)).resizable(false).show(ui, |ui| {
                    self.now.show(ui, &self.engine, out);
                });
                self.picture(ui, out);
            }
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

    /// All that dragging does, without dragging.
    fn pane_menu(&self, ui: &mut Ui, pane: Pane, group: &Group, window: Option<u64>, out: &mut Actions) {
        let panels = &self.engine.settings.panels;
        let shown = if window.is_some() { useful(&self.engine) } else { docked(&self.engine) };
        ui.set_min_width(170.0);
        let mut go = |to| out.push(Action::MovePanel { panel: pane, to });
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
            let others = Pane::ALL.into_iter().filter(|p| !group.panels.contains(p) && useful(&self.engine).contains(p));
            for other in others {
                let stacked = panels.tree_of(other).group_of(other).is_some_and(|g| g.stacked);
                if ui.add_enabled(!(stacked && pane.fills()), Button::new(other.title())).clicked() {
                    go(Place::With { panel: other, before: None });
                }
            }
        });
        let several = group.panels.iter().filter(|p| shown.contains(p)).count() > 1;
        if several && !group.panels.iter().any(|p| p.fills()) {
            let name = if group.stacked { "Show as tabs" } else { "Show as stack" };
            if ui.button(name).clicked() {
                out.push(Action::StackPanels { panel: pane, on: !group.stacked });
            }
        }
        ui.separator();
        if ui.add_enabled(pane != Pane::Viewer, Button::new("Close panel")).clicked() {
            out.push(Action::ShowPanel { panel: pane, on: false });
        }
    }

    /// Shows where a panel would go, in the window where that is.
    fn paint_drag(&self, ctx: &Context, window: Option<u64>) {
        let Some((pane, at)) = self.dock.drag else { return };
        let origin = origin(ctx);
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique(("drag", window))));
        if let Some(target) = self.dock.target.as_ref().filter(|t| t.window == window) {
            let rect = target.preview.translate(-origin);
            if target.line {
                painter.rect_filled(rect, 1.0, ACCENT);
            } else if rect.is_positive() {
                painter.rect_filled(rect, 4.0, ACCENT.gamma_multiply(0.22));
                painter.rect_stroke(rect, 4.0, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
                if matches!(target.place, Place::Window { .. }) {
                    painter.text(rect.center(), Align2::CENTER_CENTER, "New window", FontId::proportional(13.0), Color32::WHITE);
                }
            }
        }
        if self.dock.windows.iter().find(|(_, r)| r.contains(at)).is_some_and(|(w, _)| *w == window) {
            let text = painter.layout_no_wrap(pane.title().to_owned(), FontId::proportional(12.0), theme::ON_ACCENT);
            let chip = Rect::from_min_size(at - origin + vec2(12.0, 10.0), text.size() + vec2(16.0, 8.0));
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
