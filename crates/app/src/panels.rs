//! Which panels there are and where they are: a tree of rows, columns and groups in the main window, and
//! one for each window of its own. No drawing here; that is `ui::dock`.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;

/// A panel. "Pane" because egui has a `Panel` of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pane {
    Viewer,
    Timeline,
    Layer,
    Onion,
    Shot,
    Markers,
    Angles,
}

impl Pane {
    pub const ALL: [Pane; 7] = [Pane::Viewer, Pane::Timeline, Pane::Layer, Pane::Onion, Pane::Shot, Pane::Markers, Pane::Angles];

    pub fn title(self) -> &'static str {
        match self {
            Pane::Viewer => "Viewer",
            Pane::Timeline => "Timeline",
            Pane::Layer => "Layer",
            Pane::Onion => "Onion skinning",
            Pane::Shot => "Shot",
            Pane::Markers => "Markers",
            Pane::Angles => "Angles",
        }
    }

    /// Those that need all the room they get. They cannot be sections of a stack.
    pub fn fills(self) -> bool {
        matches!(self, Pane::Viewer | Pane::Timeline)
    }

    /// The least it can be used in, with its tab.
    fn least(self) -> [f32; 2] {
        match self {
            Pane::Viewer => [480.0, 220.0],
            Pane::Timeline => [420.0, 236.0],
            Pane::Angles => [140.0, 120.0],
            _ => [256.0, 90.0],
        }
    }

    /// What it gets when nothing else is known.
    pub fn usual(self) -> [f32; 2] {
        match self {
            Pane::Viewer => [800.0, 480.0],
            Pane::Timeline => [640.0, 300.0],
            Pane::Angles => [176.0, 300.0],
            Pane::Layer => [294.0, 420.0],
            _ => [294.0, 240.0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];
    pub fn down(self) -> bool {
        matches!(self, Side::Top | Side::Bottom)
    }
    fn first(self) -> bool {
        matches!(self, Side::Left | Side::Top)
    }
}

/// Where a panel can go. Groups are named by any panel in them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// Into the group of another, before one of that group or at its end.
    With { panel: Pane, before: Option<Pane> },
    /// On one side of the group of another. `size` is its width or height, in points.
    Beside { panel: Pane, side: Side, size: Option<f32> },
    /// Along a whole side of the main window.
    Edge { side: Side },
    /// Into a window of its own.
    Window { at: Option<[f32; 2]>, size: Option<[f32; 2]> },
    /// Out of its window, to where it was before.
    Back,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Group {
    pub panels: Vec<Pane>,
    /// The tab in front.
    #[serde(default)]
    pub front: Option<Pane>,
    /// All of them one below the other, instead of behind each other.
    #[serde(default)]
    pub stacked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Part {
    /// Its share of the row or column, in points. One part, see [`flexible`], gets what is left instead.
    pub size: f32,
    pub node: Node,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Node {
    Row(Vec<Part>),
    Column(Vec<Part>),
    Group(Group),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Window {
    pub id: u64,
    /// On the screen, in points; None = wherever the system puts it.
    pub at: Option<[f32; 2]>,
    pub size: [f32; 2],
    pub node: Node,
}

/// Every panel is in `main` exactly once, also while it is in a window or hidden: that is where it comes
/// back to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Panels {
    pub main: Node,
    #[serde(default)]
    pub windows: Vec<Window>,
    #[serde(default)]
    pub hidden: BTreeSet<Pane>,
}

/// A layout the user has saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Layout {
    pub name: String,
    pub panels: Panels,
    /// Sections that are closed.
    #[serde(default)]
    pub collapsed: BTreeSet<String>,
}

fn group(panels: &[Pane], stacked: bool) -> Node {
    Node::Group(Group { panels: panels.to_vec(), front: None, stacked })
}

impl Default for Panels {
    fn default() -> Self {
        let part = |size, node| Part { size, node };
        let side = group(&[Pane::Layer, Pane::Onion, Pane::Shot, Pane::Markers], true);
        let upper = vec![part(176.0, group(&[Pane::Angles], false)), part(800.0, group(&[Pane::Viewer], false)), part(294.0, side)];
        let main = Node::Column(vec![part(480.0, Node::Row(upper)), part(300.0, group(&[Pane::Timeline], false))]);
        Panels { main, windows: Vec::new(), hidden: BTreeSet::new() }
    }
}

impl Node {
    pub fn panels(&self) -> Vec<Pane> {
        match self {
            Node::Group(g) => g.panels.clone(),
            Node::Row(parts) | Node::Column(parts) => parts.iter().flat_map(|p| p.node.panels()).collect(),
        }
    }

    pub fn has(&self, among: &BTreeSet<Pane>) -> bool {
        self.panels().iter().any(|p| among.contains(p))
    }

    pub fn group_of(&self, pane: Pane) -> Option<&Group> {
        match self {
            Node::Group(g) => Some(g).filter(|g| g.panels.contains(&pane)),
            Node::Row(parts) | Node::Column(parts) => parts.iter().find_map(|p| p.node.group_of(pane)),
        }
    }

    fn group_of_mut(&mut self, pane: Pane) -> Option<&mut Group> {
        match self {
            Node::Group(g) => Some(g).filter(|g| g.panels.contains(&pane)),
            Node::Row(parts) | Node::Column(parts) => parts.iter_mut().find_map(|p| p.node.group_of_mut(pane)),
        }
    }

    /// The parts of the row or column that is reached by these numbers.
    fn parts_mut(&mut self, path: &[usize]) -> Option<&mut Vec<Part>> {
        match (self, path) {
            (Node::Row(parts) | Node::Column(parts), []) => Some(parts),
            (Node::Row(parts) | Node::Column(parts), [i, rest @ ..]) => parts.get_mut(*i)?.node.parts_mut(rest),
            _ => None,
        }
    }

    fn keep(&mut self, wanted: &mut dyn FnMut(Pane) -> bool) {
        match self {
            Node::Group(g) => g.panels.retain(|p| wanted(*p)),
            Node::Row(parts) | Node::Column(parts) => parts.iter_mut().for_each(|p| p.node.keep(wanted)),
        }
    }

    fn take_out(&mut self, pane: Pane) {
        self.keep(&mut |p| p != pane);
        self.tidy();
    }

    /// Without empty groups, rows of one, and rows within rows.
    fn tidy(&mut self) {
        let down = matches!(self, Node::Column(_));
        match self {
            Node::Group(g) => {
                g.front = g.front.filter(|f| g.panels.contains(f));
                g.stacked &= !g.panels.iter().any(|p| p.fills());
            }
            Node::Row(parts) | Node::Column(parts) => {
                for mut part in std::mem::take(parts) {
                    part.node.tidy();
                    part.size = if part.size.is_finite() { part.size.clamp(40.0, 8000.0) } else { 294.0 };
                    match part.node {
                        Node::Group(g) if g.panels.is_empty() => {}
                        Node::Row(inner) if !down => parts.extend(inner),
                        Node::Column(inner) if down => parts.extend(inner),
                        node => parts.push(Part { size: part.size, node }),
                    }
                }
                match parts.len() {
                    0 => *self = group(&[], false),
                    1 => *self = parts.remove(0).node,
                    _ => {}
                }
            }
        }
    }

    /// Puts something on one side of this. `size` is that of what is new.
    fn wrap(&mut self, side: Side, new: Node, size: f32) {
        let old = std::mem::replace(self, group(&[], false));
        let mut parts = vec![Part { size, node: new }, Part { size, node: old }];
        if !side.first() {
            parts.reverse();
        }
        *self = if side.down() { Node::Column(parts) } else { Node::Row(parts) };
    }

    fn insert_beside(&mut self, anchor: Pane, side: Side, new: Node, size: f32) -> bool {
        match self {
            Node::Group(g) if g.panels.contains(&anchor) => {
                self.wrap(side, new, size);
                true
            }
            Node::Group(_) => false,
            Node::Row(parts) | Node::Column(parts) => {
                parts.iter_mut().find(|p| p.node.group_of(anchor).is_some()).is_some_and(|p| p.node.insert_beside(anchor, side, new, size))
            }
        }
    }

    /// The least width and height in which everything of it that is shown can be used.
    pub fn least(&self, shown: &BTreeSet<Pane>) -> [f32; 2] {
        match self {
            Node::Group(g) => g.panels.iter().filter(|p| shown.contains(p)).map(|p| p.least()).fold([0.0, 0.0], |a, b| [a[0].max(b[0]), a[1].max(b[1])]),
            Node::Row(parts) => parts.iter().map(|p| p.node.least(shown)).fold([0.0, 0.0], |a, b| [a[0] + b[0], a[1].max(b[1])]),
            Node::Column(parts) => parts.iter().map(|p| p.node.least(shown)).fold([0.0, 0.0], |a, b| [a[0].max(b[0]), a[1] + b[1]]),
        }
    }
}

/// Which of these parts takes what the others leave: the one with the viewer, or the timeline, or the last.
pub fn flexible(parts: &[&Part], shown: &BTreeSet<Pane>) -> usize {
    let with = |pane: Pane| parts.iter().position(|p| shown.contains(&pane) && p.node.group_of(pane).is_some());
    with(Pane::Viewer).or_else(|| with(Pane::Timeline)).unwrap_or(parts.len().saturating_sub(1))
}

/// How long each part becomes: `wanted` with the least it can be.
pub fn lengths(wanted: &[(f32, f32)], flexible: usize, total: f32) -> Vec<f32> {
    let least: f32 = wanted.iter().map(|w| w.1).sum();
    if least >= total {
        // Not enough room for all: everyone gives up as much.
        return wanted.iter().map(|w| w.1 * total / least.max(1.0)).collect();
    }
    let mut sizes: Vec<f32> = wanted.iter().map(|(size, least)| size.max(*least)).collect();
    sizes[flexible] = wanted[flexible].1;
    let sum: f32 = sizes.iter().sum();
    if sum > total {
        let part = (total - least) / (sum - least);
        sizes.iter_mut().zip(wanted).for_each(|(size, (_, least))| *size = least + (*size - least) * part);
    } else {
        sizes[flexible] += total - sum;
    }
    sizes
}

impl Panels {
    pub fn window_of(&self, pane: Pane) -> Option<&Window> {
        self.windows.iter().find(|w| w.node.group_of(pane).is_some())
    }

    /// Where it is now, not where it would go back to.
    pub fn tree_of(&self, pane: Pane) -> &Node {
        self.window_of(pane).map_or(&self.main, |w| &w.node)
    }

    fn tree_of_mut(&mut self, pane: Pane) -> &mut Node {
        match self.windows.iter().position(|w| w.node.group_of(pane).is_some()) {
            Some(i) => &mut self.windows[i].node,
            None => &mut self.main,
        }
    }

    pub fn move_to(&mut self, pane: Pane, to: Place) -> Result<(), String> {
        let title = pane.title();
        match to {
            Place::With { panel, before } => {
                if panel == pane && before.is_none_or(|b| b == pane) {
                    return Ok(());
                }
                // Itself as the one to join means the group it is in.
                let mates = &self.tree_of(panel).group_of(panel).ok_or("no such group")?.panels;
                let Some(anchor) = mates.iter().copied().find(|p| *p != pane) else { return Ok(()) };
                if pane.fills() && self.tree_of(anchor).group_of(anchor).is_some_and(|g| g.stacked) {
                    return Err(format!("{title} cannot be part of a stack. Show those panels as tabs first."));
                }
                self.leave(pane, anchor);
                let group = self.tree_of_mut(anchor).group_of_mut(anchor).ok_or("no such group")?;
                let at = before.and_then(|b| group.panels.iter().position(|p| *p == b)).unwrap_or(group.panels.len());
                group.panels.insert(at, pane);
                group.front = Some(pane);
            }
            Place::Beside { panel, side, size } => {
                let mates = &self.tree_of(panel).group_of(panel).ok_or("no such group")?.panels;
                let Some(anchor) = mates.iter().copied().find(|p| *p != pane) else { return Ok(()) };
                self.leave(pane, anchor);
                let size = size.filter(|s| s.is_finite()).unwrap_or(pane.usual()[side.down() as usize]);
                self.tree_of_mut(anchor).insert_beside(anchor, side, group(&[pane], false), size);
            }
            Place::Edge { side } => {
                self.leave_windows(pane);
                self.main.take_out(pane);
                self.main.wrap(side, group(&[pane], false), pane.usual()[side.down() as usize]);
            }
            Place::Window { at, size } => {
                self.leave_windows(pane);
                let id = self.windows.iter().map(|w| w.id).max().unwrap_or(0) + 1;
                let size = size.unwrap_or(pane.usual());
                self.windows.push(Window { id, at, size, node: group(&[pane], false) });
            }
            Place::Back => self.leave_windows(pane),
        }
        self.hidden.remove(&pane);
        self.sanitize();
        Ok(())
    }

    fn leave_windows(&mut self, pane: Pane) {
        self.windows.iter_mut().for_each(|w| w.node.take_out(pane));
    }

    /// Takes a panel out from where it is, on its way to where `anchor` is.
    fn leave(&mut self, pane: Pane, anchor: Pane) {
        self.leave_windows(pane);
        if self.window_of(anchor).is_none() {
            self.main.take_out(pane);
        }
    }

    pub fn show(&mut self, pane: Pane, on: bool) -> Result<(), String> {
        if on {
            self.hidden.remove(&pane);
            if let Some(group) = self.tree_of_mut(pane).group_of_mut(pane) {
                group.front = Some(pane);
            }
        } else if pane == Pane::Viewer {
            return Err("The viewer cannot be closed".into());
        } else {
            self.hidden.insert(pane);
        }
        Ok(())
    }

    pub fn stack(&mut self, pane: Pane, on: bool) -> Result<(), String> {
        let group = self.tree_of_mut(pane).group_of_mut(pane).ok_or("no such group")?;
        if on && let Some(big) = group.panels.iter().find(|p| p.fills()) {
            return Err(format!("{} cannot be part of a stack", big.title()));
        }
        group.stacked = on;
        Ok(())
    }

    /// Sets the sizes of the parts of a row or column, which is reached by `path` from the top.
    pub fn size(&mut self, window: Option<u64>, path: &[usize], sizes: &[f32]) -> Result<(), String> {
        let node = match window {
            None => Some(&mut self.main),
            Some(id) => self.windows.iter_mut().find(|w| w.id == id).map(|w| &mut w.node),
        };
        let parts = node.and_then(|n| n.parts_mut(path)).ok_or("There is no such row or column")?;
        if parts.len() != sizes.len() || sizes.iter().any(|s| !s.is_finite()) {
            return Err(format!("It has {} parts, and each needs a size", parts.len()));
        }
        parts.iter_mut().zip(sizes).for_each(|(part, size)| part.size = size.clamp(40.0, 8000.0));
        Ok(())
    }

    /// Makes something usable of whatever was in the file.
    pub fn sanitize(&mut self) {
        let mut seen = BTreeSet::new();
        self.main.keep(&mut |p| seen.insert(p));
        self.main.tidy();
        if !seen.contains(&Pane::Viewer) {
            self.main = Panels::default().main;
        } else {
            for pane in Pane::ALL.into_iter().filter(|p| !seen.contains(p)) {
                let side = if pane == Pane::Timeline { Side::Bottom } else { Side::Right };
                self.main.wrap(side, group(&[pane], false), pane.usual()[side.down() as usize]);
            }
            self.main.tidy();
        }
        let (mut seen, mut ids) = (BTreeSet::new(), BTreeSet::new());
        for window in &mut self.windows {
            window.node.keep(&mut |p| seen.insert(p));
            window.node.tidy();
            window.at = window.at.filter(|at| at.iter().all(|v| v.abs() < 100_000.0));
            window.size = window.size.map(|v| if v.is_finite() { v.clamp(140.0, 8000.0) } else { 400.0 });
        }
        self.windows.retain(|w| !w.node.panels().is_empty() && ids.insert(w.id));
        self.hidden.remove(&Pane::Viewer);
    }
}

/// Reads what an older or newer version may have written differently: that alone starts over, not all settings.
pub fn lenient<'de, D: Deserializer<'de>, T: Default + serde::de::DeserializeOwned>(from: D) -> Result<T, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Pane::*;

    /// Such as "[Angles|Viewer|(Layer Shot)]/Timeline": rows in brackets, columns with slashes, + is a stack.
    fn draw(node: &Node) -> String {
        let all = |parts: &[Part], by: &str| parts.iter().map(|p| draw(&p.node)).collect::<Vec<_>>().join(by);
        match node {
            Node::Group(g) => format!("({})", g.panels.iter().map(|p| format!("{p:?}")).collect::<Vec<_>>().join(if g.stacked { "+" } else { " " })),
            Node::Row(parts) => format!("[{}]", all(parts, "|")),
            Node::Column(parts) => format!("{{{}}}", all(parts, "/")),
        }
    }
    fn moved(p: &mut Panels, pane: Pane, to: Place) -> String {
        p.move_to(pane, to).unwrap();
        // Whatever is done, nothing gets lost.
        let mut all = p.main.panels();
        all.sort();
        assert_eq!(all, Pane::ALL);
        draw(&p.main)
    }

    #[test]
    fn panels_go_where_they_are_put() {
        let mut p = Panels::default();
        assert_eq!(draw(&p.main), "{[(Angles)|(Viewer)|(Layer+Onion+Shot+Markers)]/(Timeline)}");
        // Within a stack, beside it, and into a group as a tab.
        assert_eq!(moved(&mut p, Shot, Place::With { panel: Layer, before: Some(Layer) }), "{[(Angles)|(Viewer)|(Shot+Layer+Onion+Markers)]/(Timeline)}");
        let beside = |panel, side| Place::Beside { panel, side, size: Some(200.0) };
        assert_eq!(moved(&mut p, Onion, beside(Viewer, Side::Left)), "{[(Angles)|(Onion)|(Viewer)|(Shot+Layer+Markers)]/(Timeline)}");
        assert_eq!(moved(&mut p, Markers, beside(Onion, Side::Bottom)), "{[(Angles)|{(Onion)/(Markers)}|(Viewer)|(Shot+Layer)]/(Timeline)}");
        assert_eq!(moved(&mut p, Angles, Place::With { panel: Markers, before: None }), "{[{(Onion)/(Markers Angles)}|(Viewer)|(Shot+Layer)]/(Timeline)}");
        // The inspector as high as the window.
        assert_eq!(moved(&mut p, Layer, Place::Edge { side: Side::Right }), "[{[{(Onion)/(Markers Angles)}|(Viewer)|(Shot)]/(Timeline)}|(Layer)]");
        // One of a group beside the rest of it, and a group of one beside itself: nothing.
        assert_eq!(moved(&mut p, Angles, beside(Angles, Side::Top)), "[{[{(Onion)/(Angles)/(Markers)}|(Viewer)|(Shot)]/(Timeline)}|(Layer)]");
        let before = p.clone();
        moved(&mut p, Angles, beside(Angles, Side::Top));
        assert_eq!(p, before);
        // What needs all the room cannot be in a stack.
        p.stack(Shot, true).unwrap();
        assert!(p.move_to(Timeline, Place::With { panel: Shot, before: None }).is_err());
        assert!(p.stack(Timeline, true).is_err() && p.show(Viewer, false).is_err());
    }

    #[test]
    fn a_window_gives_back_what_was_in_it() {
        let mut p = Panels::default();
        let window = || Place::Window { at: Some([10.0, 20.0]), size: None };
        moved(&mut p, Onion, window());
        moved(&mut p, Viewer, window());
        assert_eq!((p.windows.len(), p.window_of(Onion).map(|w| w.id), p.window_of(Viewer).map(|w| w.id)), (2, Some(1), Some(2)));
        // Another one joins it there. The old place of both stays free.
        moved(&mut p, Shot, Place::Beside { panel: Onion, side: Side::Right, size: None });
        assert_eq!(draw(&p.windows[0].node), "[(Onion)|(Shot)]");
        assert_eq!(p.main, Panels::default().main);
        moved(&mut p, Onion, Place::Back);
        moved(&mut p, Shot, Place::Back);
        moved(&mut p, Viewer, Place::Back);
        assert_eq!(p, Panels::default());
        // From a window to somewhere else than before.
        moved(&mut p, Markers, window());
        assert_eq!(moved(&mut p, Markers, Place::With { panel: Timeline, before: Some(Timeline) }), "{[(Angles)|(Viewer)|(Layer+Onion+Shot)]/(Markers Timeline)}");
        assert!(p.windows.is_empty());
    }

    #[test]
    fn whatever_is_in_the_file_becomes_usable() {
        let mut p: Panels = serde_json::from_str(r#"{"main":{"row":[{"size":-5,"node":{"group":{"panels":["viewer","shot","viewer"],"stacked":true}}},
            {"size":1e30,"node":{"column":[]}},{"size":9,"node":{"group":{"panels":["shot"]}}}]},
            "windows":[{"id":1,"at":[1e9,0],"size":[1,1],"node":{"group":{"panels":["onion","onion"]}}},{"id":1,"at":null,"size":[1,1],"node":{"group":{"panels":["onion"]}}}],
            "hidden":["viewer"]}"#).unwrap();
        p.sanitize();
        let mut all = p.main.panels();
        all.sort();
        assert_eq!((all, p.windows.len(), p.hidden.len()), (Pane::ALL.to_vec(), 1, 0));
        assert!(!p.main.group_of(Viewer).unwrap().stacked);
        assert_eq!((p.windows[0].at, p.windows[0].size), (None, [140.0, 140.0]));
        let once = p.clone();
        p.sanitize();
        assert_eq!(p, once);
    }

    #[test]
    fn one_part_takes_what_the_others_leave() {
        let wanted = [(176.0, 140.0), (800.0, 420.0), (294.0, 256.0)];
        assert_eq!(lengths(&wanted, 1, 1440.0), [176.0, 970.0, 294.0]);
        // Less room: the others give in only when the viewer is at its least.
        assert_eq!(lengths(&wanted, 1, 890.0), [176.0, 420.0, 294.0]);
        let tight = lengths(&wanted, 1, 850.0);
        assert!((tight.iter().sum::<f32>() - 850.0).abs() < 0.01 && tight[1] == 420.0 && tight[0] >= 140.0 && tight[2] >= 256.0, "{tight:?}");
        assert!((lengths(&wanted, 1, 400.0).iter().sum::<f32>() - 400.0).abs() < 0.01);
    }
}
