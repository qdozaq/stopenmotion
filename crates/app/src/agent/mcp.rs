//! The MCP server: a few tools through which an agent finds and does whatever the app can do. There are some
//! ninety actions; they are found with a search instead of filling the agent's context from the start. Nothing
//! is kept between calls, as MCP has it since 2026-07-28; the SDK also speaks with older clients.

use super::catalog;
use super::remote::{self, App, Start, Trouble, Which};
use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, JsonObject, ListToolsResult, PaginatedRequestParams,
    ProgressNotificationParam, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServiceExt};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const INSTRUCTIONS: &str = "\
Controls stopenmotion, the stop motion animation app on this computer: capture, timeline, frames, layers, motion \
paths, audio, export, projects, panels and settings. Everything its window can do is an action.
Look up actions with find_actions, then run one or a whole list with do_actions. get_state tells what there is, look \
shows pictures. Mouse and keys (send_input) are only for what no action does.
Frames, layers and slots count from 0 here; the window shows the user frames from 1, so say \"frame 13\" for 12.
The user's project saves itself, and undo takes back each change. Exports never replace a file.
To repeat something as a script, the same works in a shell: `stopenmotion help`.";

/// The most text a tool answers with, in characters.
const LONGEST: usize = 40_000;

struct Server {
    which: Which,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    #[serde(default)]
    query: String,
    #[serde(default)]
    names: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Do {
    actions: Vec<Value>,
    timeout_seconds: Option<f64>,
    app: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    path: Option<String>,
    app: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Look {
    at: Value,
    size: Option<u32>,
    angle: Option<u64>,
    app: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Screen {
    #[serde(default)]
    contains: String,
    app: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    input: Vec<Value>,
    app: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Events {
    #[serde(default)]
    since: u64,
    app: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Apps {
    #[serde(rename = "do")]
    what: String,
    project: Option<PathBuf>,
    #[serde(default)]
    headless: bool,
    app: Option<u32>,
}

/// Fields of a tool as a JSON schema. All of them take `app`, except those that need none.
fn schema(fields: Value, required: &[&str], app: bool) -> Arc<JsonObject> {
    let mut fields = fields;
    if app {
        fields["app"] = json!({ "type": "integer", "description": "Which app, by its pid. Only needed if several run" });
    }
    let schema = json!({ "type": "object", "properties": fields, "required": required, "additionalProperties": false });
    Arc::new(schema.as_object().cloned().unwrap_or_default())
}

fn tools() -> Vec<Tool> {
    let reads = || ToolAnnotations::new().read_only(true).idempotent(true).open_world(false);
    let writes = || ToolAnnotations::new().read_only(false).destructive(true).idempotent(false);
    vec![
        Tool::new(
            "find_actions",
            "Search the actions of the stop motion app stopenmotion, such as capture, export, set_fps, import_overlay, put_overlay, \
             delete_frames. Describe what you want to do; you get the fitting actions with their fields. Without a query you get the names of all.",
            schema(
                json!({
                    "query": { "type": "string", "description": "A few words, such as \"aspect ratio\" or \"onion skin opacity\"" },
                    "names": { "type": "array", "items": { "type": "string" }, "description": "Names of actions to get in full, with JSON schema and examples" },
                }),
                &[],
                false,
            ),
        )
        .with_title("Find actions")
        .with_annotations(reads()),
        Tool::new(
            "do_actions",
            "Run actions in stopenmotion, in order, and wait until they are done. They stop at the first that fails; those before it stay done. \
             Answers with what went wrong, if anything, and a summary of the project afterwards. An empty list only waits, such as for an export.",
            schema(
                json!({
                    "actions": {
                        "type": "array",
                        "items": { "type": "object", "properties": { "type": { "type": "string", "description": "Name of the action" } }, "required": ["type"] },
                        "description": "Such as [{\"type\":\"goto_live\"},{\"type\":\"capture\"}]. See find_actions for names and fields",
                    },
                    "timeout_seconds": { "type": "number", "description": "How long to wait at most, 50 unless given. The work goes on after that. 0 = do not wait" },
                }),
                &["actions"],
                true,
            ),
        )
        .with_title("Do actions")
        .with_annotations(writes().open_world(true)),
        Tool::new(
            "get_state",
            "Read the state of stopenmotion. Without a path: a summary of project, playhead, camera, layers, jobs and notices. With a path: \
             all details of that part, such as project.overlays, project.frames.0-9, camera.available, settings, films, speech_models.",
            schema(json!({ "path": { "type": "string", "description": "Names and numbers with dots. \"\" lists what there is" } }), &[], true),
        )
        .with_title("Get state")
        .with_annotations(reads()),
        Tool::new(
            "look",
            "See a picture from stopenmotion: what the camera sees, a frame of the film, or a contact sheet of many frames with their numbers.",
            schema(
                json!({
                    "at": {
                        "type": ["string", "integer"],
                        "description": "\"live\"; a frame, such as 12; \"0-23\" or \"all\" for a contact sheet; \"viewer\" (with layers and onion skins) or \"window\" as on screen",
                    },
                    "size": { "type": "integer", "description": "Longest side in pixels, 1024 unless given" },
                    "angle": { "type": "integer", "description": "Camera angle; the one that is shown unless given" },
                }),
                &["at"],
                true,
            ),
        )
        .with_title("Look")
        .with_annotations(reads()),
        Tool::new(
            "read_screen",
            "List the buttons, fields and texts in the window of stopenmotion with their labels, values and positions, for send_input.",
            schema(json!({ "contains": { "type": "string", "description": "Only those whose label or value has this in it" } }), &[], true),
        )
        .with_title("Read screen")
        .with_annotations(reads()),
        Tool::new(
            "send_input",
            "Use mouse and keyboard in the window of stopenmotion. Only for what no action does; actions are safer and work while the window is covered.",
            schema(
                json!({
                    "input": {
                        "type": "array",
                        "items": { "type": "object" },
                        "description": "In order: {\"click\":\"Label\"} or {\"click\":[x,y]}, also double_click and right_click; {\"key\":\"Space\",\"modifiers\":[\"shift\"]}; \
                                        {\"text\":\"abc\"}; {\"move\":[x,y]}; {\"drag\":{\"from\":[x,y],\"to\":[x,y]}}; {\"scroll\":{\"at\":[x,y],\"by\":[0,-50]}}; {\"drop\":[\"/path/of/file\"]}",
                    },
                }),
                &["input"],
                true,
            ),
        )
        .with_title("Send input")
        .with_annotations(writes()),
        Tool::new(
            "get_events",
            "Read the log of stopenmotion: every action, by the user or an agent, and every problem, each with its number.",
            schema(json!({ "since": { "type": "integer", "description": "Only events after this number" } }), &[], true),
        )
        .with_title("Get events")
        .with_annotations(reads()),
        Tool::new(
            "apps",
            "List the stopenmotion apps that run, start one, or quit one (it saves first).",
            schema(
                json!({
                    "do": { "type": "string", "enum": ["list", "start", "quit"] },
                    "project": { "type": "string", "description": "start: folder of the project to open" },
                    "headless": { "type": "boolean", "description": "start: without a window and with a simulated camera, for work in the background" },
                }),
                &["do"],
                true,
            ),
        )
        .with_title("List, start or quit")
        .with_annotations(writes().destructive(false).open_world(false)),
    ]
}

fn read<T: DeserializeOwned>(arguments: Option<JsonObject>) -> Result<T, Trouble> {
    serde_json::from_value(arguments.unwrap_or_default().into()).map_err(|e| Trouble::Failed(e.to_string()))
}

/// Text that is not too long, or a hint how to get a part of it.
fn fits(value: Value) -> Result<CallToolResult, Trouble> {
    let long = value.to_string().len();
    if long <= LONGEST {
        return Ok(CallToolResult::structured(value));
    }
    let parts: Vec<String> = match &value {
        Value::Object(fields) => fields.iter().map(|(name, v)| format!("{name} ({} characters)", v.to_string().len())).collect(),
        Value::Array(items) => vec![format!("{} items; ask for some of them, such as 0-9", items.len())],
        _ => Vec::new(),
    };
    Err(Trouble::Failed(format!("That is too long ({long} characters). Ask for a part of it: {}", parts.join(", "))))
}

impl Server {
    /// In a thread, as talking to the app blocks.
    async fn with_app<T: Send + 'static>(
        &self, pid: Option<u32>, run: impl FnOnce(App) -> Result<T, Trouble> + Send + 'static,
    ) -> Result<T, Trouble> {
        let which = Which { pid: pid.or(self.which.pid), ..self.which.clone() };
        let run = move || match which.app() {
            Ok(app) => run(app),
            Err(Trouble::NoApp(text)) => Err(Trouble::NoApp(format!("{text} (tool: apps)"))),
            Err(e) => Err(e),
        };
        tokio::task::spawn_blocking(run).await.unwrap_or_else(|e| Err(Trouble::Failed(e.to_string())))
    }

    async fn call(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResult, Trouble> {
        let arguments = request.arguments;
        match request.name.as_ref() {
            "find_actions" => {
                let Find { query, names } = read(arguments)?;
                Ok(CallToolResult::success(vec![ContentBlock::text(find(&query, &names))]))
            }
            "do_actions" => {
                let Do { mut actions, timeout_seconds, app } = read(arguments)?;
                let folder = std::env::current_dir().unwrap_or_default();
                actions.iter_mut().for_each(|a| remote::absolute(a, &folder));
                let wait = Duration::from_secs_f64(timeout_seconds.unwrap_or(50.0).clamp(0.0, 86_400.0));
                let work = self.with_app(app, move |app| app.act(&actions.into(), wait));
                let answer = self.with_progress(app, &context, work).await?;
                if answer["ok"] != true {
                    let done = answer["done"].as_u64().unwrap_or(0);
                    return Err(Trouble::Failed(format!("{}. Actions done before that: {done}", remote::errors(&answer))));
                }
                let mut told = json!({ "done": answer["done"], "summary": answer["summary"] });
                if answer["settled"] == false && !wait.is_zero() {
                    told["still_working"] = "It goes on in the app. Call do_actions with an empty list to wait for it".into();
                }
                fits(told)
            }
            "get_state" => {
                let State { path, app } = read(arguments)?;
                let answer = self.with_app(app, move |app| match path {
                    None => app.get("/summary"),
                    Some(path) => app.get(&format!("/state?path={}", remote::encoded(&path))),
                });
                fits(answer.await?)
            }
            "look" => {
                let Look { at, size, angle, app } = read(arguments)?;
                let at = at.as_str().map_or_else(|| at.to_string(), str::to_owned);
                let many = at == "all" || at.contains('-');
                let picture = self.with_app(app, move |app| app.picture(&at, size.unwrap_or(1024), angle)).await?;
                let mut content = vec![ContentBlock::image(base64(&picture.data), picture.kind)];
                if many {
                    content.push(ContentBlock::text("Left to right, top to bottom. Each has its frame number in the corner, counted from 0."));
                }
                Ok(CallToolResult::success(content))
            }
            "read_screen" => {
                let Screen { contains, app } = read(arguments)?;
                let mut all = self.with_app(app, |app| app.get("/ui")).await?;
                let wanted = contains.to_lowercase();
                let has = |e: &Value| ["label", "value"].iter().any(|k| e[k].as_str().is_some_and(|t| t.to_lowercase().contains(&wanted)));
                if let Some(items) = all.as_array_mut().filter(|_| !wanted.is_empty()) {
                    items.retain(has);
                }
                fits(json!({ "elements": all }))
            }
            "send_input" => {
                let Input { input, app } = read(arguments)?;
                let wait = Duration::from_secs(50);
                let answer = self.with_app(app, move |app| app.json("/input?brief=1&wait=50", Some(&input.into()), wait)).await?;
                if answer["ok"] != true {
                    return Err(Trouble::Failed(remote::errors(&answer)));
                }
                fits(json!({ "summary": answer["summary"] }))
            }
            "get_events" => {
                let Events { since, app } = read(arguments)?;
                fits(json!({ "events": self.with_app(app, move |app| app.get(&format!("/events?since={since}"))).await? }))
            }
            "apps" => {
                let Apps { what, project, headless, app } = read(arguments)?;
                let which = Which { pid: None, ..self.which.clone() };
                match what.as_str() {
                    "quit" => {
                        self.with_app(app, |app| app.json("/quit", Some(&json!({})), Duration::from_secs(10))).await?;
                        Ok(CallToolResult::success(vec![ContentBlock::text("It is saving and closes.")]))
                    }
                    "list" => {
                        let list = move || json!({ "apps": which.running().iter().map(App::info).collect::<Vec<_>>() });
                        fits(tokio::task::spawn_blocking(list).await.unwrap_or_default())
                    }
                    "start" => {
                        let start = move || remote::start(&which, &Start { project, headless }).map(|app| app.info());
                        fits(tokio::task::spawn_blocking(start).await.unwrap_or_else(|e| Err(Trouble::Failed(e.to_string())))?)
                    }
                    _ => Err(Trouble::Failed("do is list, start or quit".into())),
                }
            }
            name => Err(Trouble::Failed(format!("There is no tool {name}"))),
        }
    }

    /// Tells the client how far the app's jobs are, if it wants to know, while something is waited for.
    async fn with_progress<T>(&self, pid: Option<u32>, context: &RequestContext<RoleServer>, work: impl Future<Output = T>) -> T {
        let Some(token) = context.meta.get_progress_token() else { return work.await };
        tokio::pin!(work);
        let mut last = 0.0;
        loop {
            tokio::select! {
                done = &mut work => return done,
                () = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
            let Ok(jobs) = self.with_app(pid, |app| app.get("/state?path=jobs")).await else { continue };
            let Some(job) = jobs.get(0) else { continue };
            let progress = job["progress"].as_f64().unwrap_or(0.0);
            // It may only grow, also when one job follows another.
            if progress > last {
                last = progress;
                let label = job["label"].as_str().unwrap_or_default().to_owned();
                let note = ProgressNotificationParam::new(token.clone(), progress).with_total(1.0).with_message(label);
                let _ = context.peer.notify_progress(note).await;
            }
        }
    }
}

/// What fits a query: in full where there are few, or else in a line or two each.
fn find(query: &str, names: &[String]) -> String {
    if !names.is_empty() {
        let full = |name: &String| match catalog::find(name) {
            Some(entry) => entry.full().to_string(),
            None => format!("There is no action {name}"),
        };
        return names.iter().map(full).collect::<Vec<_>>().join("\n\n");
    }
    if query.trim().is_empty() {
        return format!("{}\nDescribe what you want to do in `query`, or give `names`, to get their fields.", catalog::overview());
    }
    let found = catalog::search(query);
    let mut text = String::new();
    for (i, entry) in found.iter().enumerate() {
        text += &format!("{}\n  {}\n", entry.signature(), entry.description.replace('\n', "\n  "));
        // The likeliest with all that is needed to use it at once.
        if i < 2 {
            text += &format!("  Fields: {}\n", entry.schema["properties"]);
            if let Some(definitions) = entry.schema.get("$defs") {
                text += &format!("  $defs: {definitions}\n");
            }
        }
        for example in entry.examples.iter().take(2) {
            text += &format!("  Example: {example}\n");
        }
    }
    if found.is_empty() {
        return format!("Nothing fits {query:?}. All actions:\n{}", catalog::overview());
    }
    text + "\n? = may be left out. For the fields of others, give their `names`."
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let me = Implementation::new("stopenmotion", env!("CARGO_PKG_VERSION")).with_title("stopenmotion");
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(me).with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tools().into_iter().find(|t| t.name == name)
    }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        // What went wrong is for the agent, which can do something about it.
        let result = self.call(request, context).await.unwrap_or_else(|e| CallToolResult::error(vec![ContentBlock::text(e.to_string())]));
        Ok(result.into())
    }
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for three in data.chunks(3) {
        let bits = three.iter().fold(0u32, |all, b| all << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for i in 0..4 {
            out.push(if i <= three.len() { LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Serves on standard input and output until the client goes.
pub fn serve(which: Which) -> Result<(), Box<dyn std::error::Error>> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async {
        Server { which }.serve(rmcp::transport::stdio()).await?.waiting().await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_become_text() {
        assert_eq!(["", "f", "fo", "foo", "foob"].map(|t| base64(t.as_bytes())), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }

    #[test]
    fn little_is_in_the_context_from_the_start() {
        // About four characters a token.
        let all = serde_json::to_string(&tools()).unwrap().len() + INSTRUCTIONS.len();
        assert!(all < 9_000, "{all}");
        assert!(catalog::all().iter().map(|e| e.full().to_string().len()).sum::<usize>() > 6 * all, "or it would not be worth it");
    }

    #[test]
    fn a_search_says_all_that_is_needed() {
        let text = find("export prores", &[]);
        assert!(text.contains("prores_hq") && text.contains("export(format, out, angle?"), "{text}");
        assert!(find("", &[]).contains("Layers: import_overlay, put_overlay"));
        assert!(find("", &["set_fps".into(), "nope".into()]).contains("There is no action nope"));
    }
}
