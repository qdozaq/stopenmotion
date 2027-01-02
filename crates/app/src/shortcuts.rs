//! What can be done with a key, and with which one. The keyboard, the hints on buttons and in menus, the page
//! with all shortcuts and agents go by this one table and by what the user has changed.

use eframe::egui::{Key, Modifiers};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::sync::OnceLock;

const MAC: bool = cfg!(target_os = "macos");

/// A key with those that are held down with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    pub key: Key,
    /// ⌘ on a Mac, Ctrl elsewhere.
    pub command: bool,
    pub shift: bool,
    pub alt: bool,
    /// Only on a Mac, where it is another key than the one above.
    pub ctrl: bool,
}

impl Keys {
    pub fn new(key: Key, m: Modifiers) -> Keys {
        Keys { key, command: m.command, shift: m.shift, alt: m.alt, ctrl: MAC && m.ctrl }
    }

    /// Whether it is Shift or another one that does nothing by itself.
    pub fn is_only_held(self) -> bool {
        is_modifier(self.key)
    }

    /// Why it cannot be used, if so.
    pub fn problem(self) -> Option<&'static str> {
        let Keys { key, command, shift, alt, ctrl } = self;
        if is_modifier(key) {
            return Some("That key is only for use with others");
        }
        match key {
            Key::Escape => Some("Esc always cancels"),
            Key::Tab => Some("Tab always goes to the next control"),
            Key::C | Key::X | Key::V if command && !shift && !alt && !ctrl => Some("That is for the clipboard"),
            Key::Q | Key::H if MAC && command => Some("macOS uses that itself"),
            _ => None,
        }
    }

    /// As it is shown, such as ⇧⌘Z.
    pub fn label(self) -> String {
        let key = match self.key {
            Key::ArrowLeft => "←",
            Key::ArrowRight => "→",
            Key::ArrowUp => "↑",
            Key::ArrowDown => "↓",
            Key::Enter => "⏎",
            Key::Backspace => "⌫",
            Key::Delete if MAC => "⌦",
            Key::Comma => ",",
            Key::Period => ".",
            Key::Plus => "+",
            Key::Minus => "−",
            Key::Equals => "=",
            Key::Semicolon => ";",
            Key::Colon => ":",
            Key::Quote => "'",
            Key::Slash => "/",
            Key::Backslash => "\\",
            Key::Backtick => "`",
            Key::OpenBracket => "[",
            Key::CloseBracket => "]",
            Key::PageUp => "Page Up",
            Key::PageDown => "Page Down",
            key => key.name(),
        };
        let held = if MAC { ["⌃", "⌥", "⇧", "⌘"] } else { ["", "Alt+", "Shift+", "Ctrl+"] };
        let on = [self.ctrl, self.alt, self.shift, self.command];
        let mut text: String = held.iter().zip(on).filter(|(_, on)| *on).map(|(name, _)| *name).collect();
        text += key;
        text
    }
}

fn is_modifier(key: Key) -> bool {
    ["Shift", "Control", "Alt", "Super", "Meta", "Fn", "CapsLock", "Copy", "Cut", "Paste"].iter().any(|name| key.name().starts_with(name))
}

/// As in the settings and for agents, such as Cmd+Shift+Z.
impl std::fmt::Display for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let command = if MAC { "Cmd+" } else { "Ctrl+" };
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+"), (self.command, command)] {
            f.write_str(if on { name } else { "" })?;
        }
        f.write_str(self.key.name())
    }
}

impl std::str::FromStr for Keys {
    type Err = String;
    fn from_str(text: &str) -> Result<Keys, String> {
        let wrong = || format!("{text:?} is no key. Such as D, Space, F5, Left, Comma, Shift+K or Cmd+Shift+Z");
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        // The key + itself.
        if text.trim_end().ends_with('+') {
            parts.truncate(parts.len() - 2);
            parts.push("Plus");
        }
        let name = parts.pop().ok_or_else(wrong)?;
        let key = Key::from_name(name).or_else(|| Key::from_name(&name.to_uppercase()));
        let mut keys = Keys { key: key.ok_or_else(wrong)?, command: false, shift: false, alt: false, ctrl: false };
        for part in parts {
            match part.to_lowercase().as_str() {
                "cmd" | "command" | "⌘" => keys.command = true,
                "ctrl" | "control" if MAC => keys.ctrl = true,
                "ctrl" | "control" => keys.command = true,
                "shift" => keys.shift = true,
                "alt" | "option" => keys.alt = true,
                _ => return Err(wrong()),
            }
        }
        Ok(keys)
    }
}

impl Serialize for Keys {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for Keys {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Keys, D::Error> {
        String::deserialize(from)?.parse().map_err(serde::de::Error::custom)
    }
}
impl schemars::JsonSchema for Keys {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Keys".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string", "description": "Such as D, Space, F5, Left, Comma, Shift+K or Cmd+Shift+Z" })
    }
}

macro_rules! commands {
    ($($group:literal { $($name:ident $title:literal $keys:expr,)* })*) => {
        /// Something that a key can do.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, schemars::JsonSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum Command { $($($name,)*)* }

        const ALL: &[(Command, &str, &str, &[&str])] = &[$($((Command::$name, $group, $title, &$keys),)*)*];
    };
}

commands! {
    "Capture" {
        Capture "Capture frame" ["Space"],
        PlayLastSecond "Play last second" ["Enter"],
        Flip "Flip to last frame (tap: auto)" ["F"],
        Live "Go to live view" ["L"],
        Retake "Retake frame" ["T"],
        VoiceTrigger "Voice trigger" ["H"],
    }
    "Playback" {
        Play "Play / stop" ["P"],
        StepBack "Previous frame" ["Left"],
        StepForward "Next frame" ["Right"],
        JumpBack "Back ten frames" ["Shift+Left"],
        JumpForward "Forward ten frames" ["Shift+Right"],
        First "First frame" ["Home"],
        Last "End of the film" ["End"],
        SetIn "Set in point" ["I"],
        SetOut "Set out point" ["O"],
        Slower "Lower frame rate" ["OpenBracket"],
        Faster "Higher frame rate" ["CloseBracket"],
        PlayAll "Play all layers / film only" ["A"],
    }
    "Frames" {
        Delete "Delete" ["Backspace", "Delete"],
        Duplicate "Duplicate frame or layer" ["Cmd+D"],
        HoldLonger "Hold longer" ["Plus", "Equals"],
        HoldShorter "Hold shorter" ["Minus"],
        MoveEarlier "Move earlier" ["Comma"],
        MoveLater "Move later" ["Period"],
        AddMarker "Add or remove marker" ["M"],
        NextMarker "Next marker" ["N"],
    }
    "Layers" {
        SelectTool "Selection tool" ["V"],
        Pen "Pen: motion path" ["B"],
        Split "Split layer at playhead" ["C"],
        LayerForward "Bring layer forward" ["Cmd+CloseBracket"],
        LayerBackward "Send layer backward" ["Cmd+OpenBracket"],
    }
    "Sketch" {
        Draw "Draw on a layer" ["Q"],
        Eraser "Eraser" ["J"],
        BrushSmaller "Smaller brush" ["Shift+OpenBracket"],
        BrushLarger "Larger brush" ["Shift+CloseBracket"],
        RepeatSketch "Copy previous sketch to this frame" [],
        BlankSketch "Blank sketch" [],
    }
    "Animation" {
        AddKeyframe "Add keyframe" ["Y"],
        EasyEase "Easy ease" ["F9"],
        PreviousKeyframe "Previous keyframe" ["Alt+Left"],
        NextKeyframe "Next keyframe" ["Alt+Right"],
        Graph "Graph editor" ["G"],
    }
    "View" {
        Onion "Onion skinning" ["S"],
        Grid "Grid" ["D"],
        Layers "References" ["R"],
        Deflicker "Deflicker" ["E"],
        Monitor "Monitor view" ["Z"],
        Fit "Zoom timeline to fit" ["W"],
        SidePanels "Side panels" [],
    }
    "Angles" {
        Angle1 "Angle 1" ["1"],
        Angle2 "Angle 2" ["2"],
        Angle3 "Angle 3" ["3"],
        Angle4 "Angle 4" ["4"],
        Angle5 "Angle 5" ["5"],
        Angle6 "Angle 6" ["6"],
        Angle7 "Angle 7" ["7"],
        Angle8 "Angle 8" ["8"],
        Angle9 "Angle 9" ["9"],
    }
    "Project" {
        Undo "Undo" ["Cmd+Z", "U", "Ctrl+Z"],
        Redo "Redo" ["Cmd+Shift+Z", "Cmd+Y", "Ctrl+Shift+Z"],
        NewProject "New project" ["Cmd+N"],
        Projects "Projects" ["Cmd+O"],
        Import "Import images" ["Cmd+I"],
        Export "Export" ["Cmd+E", "X"],
        Settings "Settings" ["Cmd+Comma"],
        ShowShortcuts "Keyboard shortcuts" ["K"],
    }
}

pub struct Entry {
    pub command: Command,
    pub group: &'static str,
    pub title: &'static str,
    pub keys: Vec<Keys>,
}

/// All of them, by group, with the keys they come with.
pub fn all() -> &'static [Entry] {
    static ENTRIES: OnceLock<Vec<Entry>> = OnceLock::new();
    ENTRIES.get_or_init(|| {
        let entry = |(command, group, title, keys): &(Command, &'static str, &'static str, &[&str])| Entry {
            command: *command,
            group,
            title,
            // Without a command key of its own, Ctrl is that one, and some are there twice.
            keys: keys.iter().filter_map(|k| k.parse().ok()).fold(Vec::new(), |mut all, k| {
                if !all.contains(&k) {
                    all.push(k);
                }
                all
            }),
        };
        ALL.iter().map(entry).collect()
    })
}

impl Command {
    fn entry(self) -> &'static Entry {
        &all()[self as usize]
    }
    pub fn title(self) -> &'static str {
        self.entry().title
    }
    /// Whether it goes on for as long as the key is held down.
    pub fn repeats(self) -> bool {
        use Command::*;
        matches!(self, PreviousKeyframe | NextKeyframe | StepBack | StepForward | JumpBack | JumpForward | MoveEarlier | MoveLater | HoldLonger | HoldShorter | BrushSmaller | BrushLarger | Undo | Redo)
    }
    pub fn angle(self) -> Option<usize> {
        (self as usize).checked_sub(Command::Angle1 as usize).filter(|n| *n < 9)
    }
}

/// What the user has changed: all keys of a command, none if it has lost them.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(transparent)]
pub struct Shortcuts(BTreeMap<Command, Vec<Keys>>);

/// Whatever another version has written that this one does not know is left out.
impl<'de> Deserialize<'de> for Shortcuts {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Shortcuts, D::Error> {
        let value = serde_json::Value::deserialize(from)?;
        let read = |(command, keys): (&String, &serde_json::Value)| {
            let command = serde_json::from_value(command.as_str().into()).ok()?;
            let keys = keys.as_array()?.iter().filter_map(|k| k.as_str()?.parse().ok()).filter(|k: &Keys| k.problem().is_none());
            Some((command, keys.collect()))
        };
        Ok(Shortcuts(value.as_object().into_iter().flatten().filter_map(read).collect()))
    }
}

impl Shortcuts {
    pub fn keys(&self, command: Command) -> Vec<Keys> {
        match self.0.get(&command) {
            Some(keys) => keys.clone(),
            // One that the user has given to another is gone.
            None => command.entry().keys.iter().copied().filter(|k| !self.0.values().any(|taken| taken.contains(k))).collect(),
        }
    }

    pub fn is_changed(&self, command: Command) -> bool {
        self.keys(command) != command.entry().keys
    }
    pub fn any_changed(&self) -> bool {
        all().iter().any(|e| self.is_changed(e.command))
    }

    /// The first of its keys as it is shown; empty if it has none.
    pub fn label(&self, command: Command) -> String {
        self.keys(command).first().map(|k| k.label()).unwrap_or_default()
    }

    /// A hint with the key after it, such as "Play (P)".
    pub fn hint(&self, text: &str, command: Command) -> String {
        match self.label(command) {
            key if key.is_empty() => text.to_owned(),
            key => format!("{text} ({key})"),
        }
    }

    pub fn owner(&self, keys: Keys) -> Option<Command> {
        all().iter().map(|e| e.command).find(|c| self.keys(*c).contains(&keys))
    }

    /// What a key does. With Shift or Alt it does the same as without, unless it has been given something of its
    /// own: some keyboards need them to write the character.
    pub fn command(&self, key: Key, modifiers: Modifiers) -> Option<Command> {
        let exact = Keys::new(key, modifiers);
        self.owner(exact).or_else(|| self.owner(Keys { shift: false, alt: false, ctrl: false, ..exact }))
    }

    /// Whether one of its keys is held down.
    pub fn is_down(&self, command: Command, input: &eframe::egui::InputState) -> bool {
        self.keys(command).iter().any(|k| input.key_down(k.key) && input.modifiers.command == k.command)
    }
    pub fn is_pressed(&self, command: Command, input: &eframe::egui::InputState) -> bool {
        self.keys(command).iter().any(|k| input.key_pressed(k.key) && input.modifiers.command == k.command)
    }

    /// What another command gets instead when this one takes its key: if it was the only one, the one that
    /// becomes free, if any does.
    pub fn instead(&self, command: Command, keys: &[Keys], from: Command) -> Vec<Keys> {
        let left: Vec<Keys> = self.keys(from).into_iter().filter(|k| !keys.contains(k)).collect();
        if !left.is_empty() {
            return left;
        }
        self.keys(command).into_iter().find(|k| !keys.contains(k)).into_iter().collect()
    }

    /// Gives a command these keys and no others. Those that another one has are only taken with `replace`.
    pub fn set(&mut self, command: Command, mut keys: Vec<Keys>, replace: bool) -> Result<(), String> {
        let mut seen = Vec::new();
        keys.retain(|k| !seen.contains(k) && { seen.push(*k); true });
        if let Some((k, why)) = keys.iter().find_map(|k| Some((k, k.problem()?))) {
            return Err(format!("{}: {why}", k.label()));
        }
        let others: Vec<Command> = keys.iter().filter_map(|k| self.owner(*k)).filter(|c| *c != command).collect();
        if let Some(other) = others.first().filter(|_| !replace) {
            let key = keys.iter().find(|k| self.owner(**k) == Some(*other)).map(|k| k.label()).unwrap_or_default();
            return Err(format!("{key} is used by \"{}\". Choose another key, or replace it", other.title()));
        }
        let mut given: Vec<Keys> = Vec::new();
        for other in others {
            let mut instead = self.instead(command, &keys, other);
            instead.retain(|k| !given.contains(k));
            given.extend(&instead);
            self.0.insert(other, instead);
        }
        self.0.insert(command, keys);
        self.0.retain(|command, keys| *keys != command.entry().keys);
        Ok(())
    }

    /// Back to what it came with, or all of them.
    pub fn reset(&mut self, command: Option<Command>) -> Result<(), String> {
        match command {
            Some(command) => self.set(command, command.entry().keys.clone(), true),
            None => {
                self.0.clear();
                Ok(())
            }
        }
    }

    /// Every command with its keys.
    pub fn list(&self) -> BTreeMap<Command, Vec<Keys>> {
        all().iter().map(|e| (e.command, self.keys(e.command))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;

    fn k(text: &str) -> Keys {
        text.parse().unwrap()
    }

    #[test]
    fn keys_are_written_and_read() {
        for text in ["D", "Space", "Shift+Left", "Cmd+Shift+Z", "Cmd+Alt+F5", "Plus", "Comma"] {
            let keys = k(text);
            assert_eq!(keys.to_string().parse(), Ok(keys), "{text}");
        }
        assert_eq!((k("cmd+z"), k("Cmd++").key, k("d")), (k("Command+Z"), Key::Plus, k("D")));
        assert!("Cmd".parse::<Keys>().is_err() && "Hyper+K".parse::<Keys>().is_err() && "".parse::<Keys>().is_err());
        if MAC {
            assert_eq!((k("Cmd+Shift+Z").label(), k("Backspace").label(), k("Ctrl+Alt+Left").label()), ("⇧⌘Z".into(), "⌫".into(), "⌃⌥←".into()));
        }
    }

    #[test]
    fn no_key_does_two_things() {
        let mut seen = Vec::new();
        for (i, entry) in all().iter().enumerate() {
            assert_eq!(entry.command as usize, i);
            let twice = if MAC { 0 } else { ALL[i].3.iter().filter(|k| k.starts_with("Ctrl+")).count() };
            assert_eq!(entry.keys.len(), ALL[i].3.len() - twice, "{:?}", entry.command);
            for keys in &entry.keys {
                assert!(keys.problem().is_none() && !seen.contains(keys), "{keys}");
                seen.push(*keys);
            }
        }
        assert_eq!((Angle1.angle(), Angle9.angle(), Undo.angle(), Fit.angle()), (Some(0), Some(8), None, None));
    }

    #[test]
    fn a_key_is_given_to_something_else() {
        let mut s = Shortcuts::default();
        assert!(s.set(Grid, vec![k("K")], false).unwrap_err().contains("Keyboard shortcuts"));
        // It was the only one of the other, which gets the free one instead.
        s.set(Grid, vec![k("K")], true).unwrap();
        assert_eq!((s.keys(Grid), s.keys(ShowShortcuts), s.owner(k("D"))), (vec![k("K")], vec![k("D")], Some(ShowShortcuts)));
        // One that has others just loses it.
        s.set(Onion, vec![k("S"), k("U")], true).unwrap();
        assert_eq!((s.keys(Undo)[0], s.keys(Undo).contains(&k("U")), s.keys(Onion)), (k("Cmd+Z"), false, vec![k("S"), k("U")]));
        // With several keys, and with none.
        s.set(Capture, vec![], false).unwrap();
        assert_eq!((s.keys(Capture).len(), s.label(Capture), s.hint("Capture", Capture)), (0, String::new(), "Capture".into()));
        // One back, which takes its key back, then all.
        s.reset(Some(Grid)).unwrap();
        assert_eq!((s.keys(Grid), s.keys(ShowShortcuts), s.is_changed(Grid)), (vec![k("D")], vec![k("K")], false));
        s.reset(None).unwrap();
        assert!(s == Default::default() && !s.any_changed());
        for bad in ["Escape", "Tab", "Cmd+C"] {
            assert!(s.set(Grid, vec![k(bad)], true).is_err(), "{bad}");
        }
        assert!(s.set(Grid, vec![k("Cmd+Shift+C")], false).is_ok());
    }

    #[test]
    fn held_keys_matter_only_where_they_mean_something() {
        let s = Shortcuts::default();
        assert_eq!(s.command(Key::ArrowLeft, Modifiers::SHIFT), Some(JumpBack));
        assert_eq!(s.command(Key::S, Modifiers::SHIFT), Some(Onion));
        assert_eq!(s.command(Key::Plus, Modifiers::SHIFT), Some(HoldLonger));
        assert_eq!(s.command(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT), Some(Redo));
        assert_eq!(s.command(Key::S, Modifiers::COMMAND), None);
    }

    #[test]
    fn what_was_saved_by_others_is_read_as_far_as_it_goes() {
        let s: Shortcuts = serde_json::from_str(r#"{"grid":["G","Nope","Escape"],"fly":["F"],"undo":3}"#).unwrap();
        assert_eq!((s.keys(Grid), s.keys(Undo).len(), serde_json::to_string(&s).unwrap()), (vec![k("G")], Undo.entry().keys.len(), r#"{"grid":["G"]}"#.into()));
        // A key that the user chose is not lost to something new that comes with it.
        let s: Shortcuts = serde_json::from_str(r#"{"grid":["K"]}"#).unwrap();
        assert_eq!((s.command(Key::K, Modifiers::NONE), s.keys(ShowShortcuts).len()), (Some(Grid), 0));
    }
}
