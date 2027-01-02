//! All actions with their descriptions and JSON schemas, made from the types the app itself uses. It can be
//! searched, so that nobody has to read all of it, and says which fields an action does not know.

use crate::action::{Action, EXAMPLES};
use serde_json::{Map, Value, json};
use std::sync::OnceLock;

pub struct Entry {
    pub name: String,
    pub group: &'static str,
    pub description: String,
    /// JSON Schema of the whole action, with everything it refers to.
    pub schema: Value,
    pub examples: Vec<Value>,
}

const GROUPS: [(&str, &str); 9] = [
    ("Camera and capture", "capture select_camera refresh_cameras invite_phones add_network_camera remove_network_camera add_angle show_angle rename_angle remove_angle set_timer set_voice_trigger set_click set_watch"),
    ("Playhead and playback", "goto goto_frame goto_live step play stop toggle_play play_end watch flip set_fps set_loop set_play_all set_range"),
    ("Frames", "select_frames delete_frames duplicate_frames hold hold_all set_per_picture move_frames retake_frame keep_old list_taken_out put_back pin next_pin set_live_position import_frames"),
    ("Look of the film", "set_shape move_shape set_part set_even_brightness set_onion show_grid set_grid"),
    ("Layers", "import_overlay put_overlay set_keyframe put_keyframes select_keyframes move_keyframes interpolate_keyframes ease_keyframes delete_keyframes clear_keyframes step_keyframe set_parent set_anchor_point draw erase move_sketch hold_sketch delete_sketch expose_sketches set_brush expand_layer move_layer set_layer move_overlay trim_overlay cut_overlay duplicate_overlay delete_overlay show_overlays select set_tool start_recording stop_recording find_words set_speech_model"),
    ("Projects", "new_project open_project save_as rename trash_film list_films set_start undo redo"),
    ("Export", "export set_encoding cancel_job"),
    ("Window and settings", "ui move_panel show_panel collapse_panels stack_panels size_panels place_window close_window save_layout use_layout delete_layout collapse_section set_shortcut reset_shortcuts set_scale allow_agents check_for_updates set_update_checks install_update restart dismiss"),
    ("Testing the app itself", "simulate simulate_trouble simulate_speech simulate_camera_error"),
];

/// Other words for them, for the search.
const ALSO: [(&str, &str); 24] = [
    ("check_for_updates", "version upgrade release"),
    ("install_update", "version upgrade release"),
    ("capture", "take a picture photo snapshot shoot shot image"),
    ("put_overlay", "transform resize move rotate transparency faster slower animate curve"),
    ("set_keyframe", "animate tween motion"),
    ("put_keyframes", "animate tween motion"),
    ("set_parent", "attach follow link rig pin child"),
    ("set_anchor_point", "pivot origin center joint"),
    ("set_encoding", "quality size prores h264 h265 hevc av1 bitrate crf codec"),
    ("export", "render save video movie file quicktime"),
    ("import_overlay", "music song voice sound reference rotoscope"),
    ("set_per_picture", "ones twos exposure"),
    ("set_shape", "vertical square widescreen format"),
    ("set_onion", "ghost opacity tint"),
    ("set_voice_trigger", "speech speak listen microphone hands free command wake word"),
    ("set_timer", "timelapse interval automatic"),
    ("move_panel", "undock dock float arrange"),
    ("set_layer", "eye"),
    ("set_shortcut", "hotkey keybinding key keyboard remap rebind"),
    ("collapse_panels", "minimize fold hide room space"),
    ("move_frames", "reorder"),
    ("draw", "sketch drawing annotate annotation comment note markup pencil arrow hand-drawn storyboard animatic"),
    ("expose_sketches", "timing retime twos"),
    ("set_brush", "pencil pen size color"),
];

pub fn all() -> &'static [Entry] {
    static ALL: OnceLock<Vec<Entry>> = OnceLock::new();
    ALL.get_or_init(|| {
        let root = schemars::schema_for!(Action).to_value();
        let examples: Vec<Value> = serde_json::from_str(EXAMPLES).unwrap_or_default();
        let kinds = root["oneOf"].as_array().cloned().unwrap_or_default();
        let entry = |name: &str, group| {
            let mut schema = kinds.iter().find(|k| k["properties"]["type"]["const"] == name)?.clone();
            let description = schema.as_object_mut()?.remove("description").and_then(|d| Some(tidy(d.as_str()?))).unwrap_or_default();
            let mut defs = Map::new();
            collect(&schema, &root["$defs"], &mut defs);
            if !defs.is_empty() {
                schema["$defs"] = defs.into();
            }
            tidy_all(&mut schema);
            let examples = examples.iter().filter(|e| e["type"] == name).cloned().collect();
            Some(Entry { name: name.to_owned(), group, description, schema, examples })
        };
        GROUPS.iter().flat_map(|(group, names)| names.split(' ').filter_map(|name| entry(name, *group)).collect::<Vec<_>>()).collect()
    })
}

pub fn find(name: &str) -> Option<&'static Entry> {
    all().iter().find(|e| e.name == name)
}

/// Comments are wrapped for the source, not for who reads them here.
fn tidy(text: &str) -> String {
    text.split("\n\n").map(|p| p.replace('\n', " ")).collect::<Vec<_>>().join("\n")
}

fn tidy_all(schema: &mut Value) {
    match schema {
        Value::Object(fields) => {
            if let Some(Value::String(text)) = fields.get_mut("description") {
                *text = tidy(text);
            }
            fields.values_mut().for_each(tidy_all);
        }
        Value::Array(items) => items.iter_mut().for_each(tidy_all),
        _ => {}
    }
}

/// The definitions that a schema refers to, and those that they refer to.
fn collect(schema: &Value, from: &Value, into: &mut Map<String, Value>) {
    match schema {
        Value::Object(fields) => {
            if let Some(name) = fields.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/"))
                && !into.contains_key(name)
            {
                into.insert(name.to_owned(), from[name].clone());
                collect(&from[name], from, into);
            }
            fields.values().for_each(|v| collect(v, from, into));
        }
        Value::Array(items) => items.iter().for_each(|v| collect(v, from, into)),
        _ => {}
    }
}

impl Entry {
    fn fields(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.schema["properties"].as_object().into_iter().flatten().filter(|(name, _)| *name != "type")
    }

    /// Such as `goto_frame(frame)` or `hold(frames, frame?)`: what may be left out comes last.
    pub fn signature(&self) -> String {
        let needed = |name: &str| self.schema["required"].as_array().is_some_and(|r| r.iter().any(|n| n == name));
        let (must, may): (Vec<_>, Vec<_>) = self.fields().map(|(name, _)| name).partition(|name| needed(name));
        let fields: Vec<_> = must.into_iter().cloned().chain(may.into_iter().map(|name| format!("{name}?"))).collect();
        format!("{}({})", self.name, fields.join(", "))
    }

    /// The first sentence.
    pub fn brief(&self) -> &str {
        let end = self.description.find(". ").map_or(self.description.len(), |i| i + 1);
        &self.description[..end]
    }

    pub fn full(&self) -> Value {
        json!({ "name": self.name, "description": self.description, "schema": self.schema, "examples": self.examples })
    }

    /// Whether a field holds text, so that `name=2001` on the command line is not taken for a number.
    pub fn is_text(&self, field: &str) -> bool {
        let kind = &self.schema["properties"][field]["type"];
        kind == "string" || kind.as_array().is_some_and(|k| k.iter().any(|k| k == "string"))
    }

    fn score(&self, words: &[String]) -> usize {
        let name: Vec<&str> = self.name.split('_').collect();
        let text = self.description.to_lowercase();
        let fields = self.schema["properties"].to_string().to_lowercase();
        let also = ALSO.iter().find(|(name, _)| *name == self.name).map_or("", |(_, words)| words);
        words
            .iter()
            .map(|word| {
                let begins = |text: &str| text.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(word.as_str()) || word.len() > 4 && w.contains(word.as_str()));
                match () {
                    _ if self.name == *word => 20,
                    _ if name.iter().any(|n| stem(n) == *word) => 8,
                    _ if begins(also) => 5,
                    _ if begins(&text) => 4,
                    _ if begins(self.group.to_lowercase().as_str()) => 2,
                    _ if begins(&fields) => 1,
                    _ => 0,
                }
            })
            .sum()
    }
}

fn stem(word: &str) -> &str {
    let word = word.strip_suffix("ing").filter(|w| w.len() > 3).unwrap_or(word);
    word.strip_suffix('s').filter(|w| w.len() > 2).unwrap_or(word)
}

/// The actions that a few words are about, the best first.
pub fn search(query: &str) -> Vec<&'static Entry> {
    const EMPTY: [&str; 18] = ["the", "a", "an", "to", "of", "in", "on", "and", "or", "for", "how", "do", "i", "with", "it", "my", "is", "set"];
    let query = query.to_lowercase();
    let words: Vec<String> = query.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty() && !EMPTY.contains(w)).map(|w| stem(w).to_owned()).collect();
    let mut found: Vec<_> = all().iter().map(|e| (e.score(&words), e)).filter(|(score, _)| *score > 0).collect();
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let best = found.first().map_or(0, |f| f.0);
    found.into_iter().filter(|(score, _)| score * 3 >= best).map(|(_, e)| e).take(12).collect()
}

/// Every action in a line, by group.
pub fn overview() -> String {
    let mut text = String::new();
    for (group, _) in GROUPS {
        text += &format!("{group}: ");
        text += &all().iter().filter(|e| e.group == group).map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
        text += "\n";
    }
    text
}

/// Reads one action, and says what is wrong with it: also a field that it does not have, which would else be
/// ignored without a word.
pub fn read(value: &Value) -> Result<Action, String> {
    let name = value["type"].as_str().ok_or("An action needs a \"type\", such as {\"type\":\"capture\"}")?;
    let Some(entry) = find(name) else {
        let near: Vec<_> = search(&name.replace('_', " ")).iter().take(5).map(|e| e.name.as_str()).collect();
        let near = if near.is_empty() { String::new() } else { format!(". Similar: {}", near.join(", ")) };
        return Err(format!("There is no action {name}{near}"));
    };
    if let Some(problem) = unknown(&entry.schema, &entry.schema["$defs"], value, "") {
        return Err(format!("{name}: {problem}"));
    }
    serde_json::from_value(value.clone()).map_err(|e| format!("{name}: {e}. It is used as {}", entry.signature()))
}

fn unknown(schema: &Value, defs: &Value, value: &Value, at: &str) -> Option<String> {
    if let Some(name) = schema["$ref"].as_str().and_then(|r| r.strip_prefix("#/$defs/")) {
        return unknown(&defs[name], defs, value, at);
    }
    if let Some(options) = schema["anyOf"].as_array().or(schema["oneOf"].as_array()) {
        // "Or null" is no excuse for something that is not.
        let problems: Vec<_> = options.iter().filter(|o| o["type"] != "null" || value.is_null()).map(|o| unknown(o, defs, value, at)).collect();
        return if problems.iter().any(Option::is_none) { None } else { problems.into_iter().flatten().next() };
    }
    match (value, schema["properties"].as_object()) {
        (Value::Object(given), Some(known)) => given.iter().find_map(|(name, value)| match known.get(name) {
            Some(schema) => unknown(schema, defs, value, &format!("{at}{name}.")),
            None => {
                let names: Vec<_> = known.keys().map(String::as_str).filter(|n| *n != "type").collect();
                Some(format!("there is no field {at}{name}. There are: {}", names.join(", ")))
            }
        }),
        (Value::Array(items), _) => items.iter().find_map(|item| unknown(&schema["items"], defs, item, at)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_in_it_and_described() {
        let examples: Vec<Value> = serde_json::from_str(EXAMPLES).unwrap();
        for example in &examples {
            let name = example["type"].as_str().unwrap();
            assert!(find(name).is_some(), "{name} is in no group");
            read(example).unwrap();
        }
        for entry in all() {
            assert!(!entry.examples.is_empty(), "{}", entry.name);
            let clear = entry.description.len() > 20 || ["toggle_play", "rename_angle"].contains(&entry.name.as_str());
            assert!(clear, "{} has no description", entry.name);
        }
    }

    #[test]
    fn people_and_agents_find_what_they_mean() {
        for (query, wanted) in [
            ("aspect ratio", "set_shape"), ("frame rate", "set_fps"), ("youtube video reference", "import_overlay"), ("take a picture", "capture"),
            ("export prores", "set_encoding"), ("export the film as mp4", "export"), ("undo", "undo"), ("onion skin", "set_onion"), ("opacity of a layer", "put_overlay"),
            ("motion path easing", "put_overlay"), ("delete frames", "delete_frames"), ("shoot on twos", "set_per_picture"), ("flicker", "set_even_brightness"),
            ("record voice", "start_recording"), ("lip sync words", "find_words"), ("time lapse", "set_timer"), ("save workspace", "save_layout"), ("pop out panel window", "move_panel"),
            ("restore deleted frame", "put_back"), ("change keyboard shortcut", "set_shortcut"), ("marker note", "pin"), ("in and out points", "set_range"), ("mute audio layer", "set_layer"), ("open project", "open_project"), ("annotate a frame", "draw"), ("sketch a pose", "draw"), ("bring layer to front", "move_layer"),
        ] {
            let found: Vec<_> = search(query).iter().map(|e| e.name.as_str()).take(4).collect();
            assert!(found.contains(&wanted), "{query}: {found:?}");
        }
        assert!(search("xyzzy").is_empty());
    }

    #[test]
    fn what_is_wrong_is_said() {
        let problem = |v: Value| read(&v).unwrap_err();
        assert!(problem(json!({ "type": "set_fps", "speed": 3 })).contains("no field speed. There are: fps"));
        assert!(problem(json!({ "type": "put_overlay", "overlay": { "id": 1, "alpha": 1 } })).contains("no field overlay.alpha"));
        assert!(problem(json!({ "type": "put_overlay", "overlay": { "path": { "anchors": [{ "point": [0, 0] }] } } })).contains("overlay.path.anchors.point"));
        assert!(problem(json!({ "type": "set_frame_rate", "fps": 3 })).contains("set_fps"));
        assert!(problem(json!({ "type": "goto_frame" })).contains("goto_frame(frame)"));
        assert!(problem(json!({ "fps": 3 })).contains("needs a \"type\""));
        assert_eq!(find("hold").unwrap().signature(), "hold(frames, frame?)");
    }
}
