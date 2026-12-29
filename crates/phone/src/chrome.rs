//! Drives a real browser for the tests, over a pipe, so that nothing listens on a port.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

pub const CAMERA: &str = "--use-fake-device-for-media-stream=device-count=2,fps=30";

/// Where these tests leave pictures to look at.
pub fn scratch() -> PathBuf {
    let folder = std::env::temp_dir().join("stopenmotion-phone-tests");
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// Has cameras that are not real, a profile of its own, and goes away when dropped.
pub struct Chrome {
    child: Child,
    input: Arc<Mutex<ChildStdin>>,
    waiting: Arc<Mutex<HashMap<u64, Sender<Value>>>>,
    number: Mutex<u64>,
    profile: PathBuf,
}

pub struct Tab<'a> {
    chrome: &'a Chrome,
    session: String,
    target: String,
}

impl Chrome {
    pub fn start(name: &str, more: &[&str]) -> Chrome {
        let profile = scratch().join(format!("chrome-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(&profile).unwrap();
        // Chrome wants its pipe as files 3 and 4.
        let mut child = Command::new("/bin/sh")
            .args(["-c", "exec \"$@\" 3<&0 4>&1 </dev/null >/dev/null 2>/dev/null", "sh", CHROME])
            .args(["--headless=new", "--remote-debugging-pipe", "--no-first-run"])
            .args(["--use-fake-ui-for-media-stream", "--ignore-certificate-errors"])
            .args(["--disable-background-networking", "--disable-component-update"])
            .args(["--no-default-browser-check", "--mute-audio", "--disable-sync"])
            .args(["--use-mock-keychain", "--password-store=basic"])
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(more)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = Arc::new(Mutex::new(child.stdin.take().unwrap()));
        let waiting: Arc<Mutex<HashMap<u64, Sender<Value>>>> = Arc::default();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let its = waiting.clone();
        std::thread::spawn(move || {
            let mut message = Vec::new();
            while output.read_until(0, &mut message).is_ok_and(|n| n > 0) {
                message.pop();
                let value: Value = serde_json::from_slice(&message).unwrap_or_default();
                message.clear();
                if let Some(id) = value["id"].as_u64()
                    && let Some(answer) = its.lock().unwrap().remove(&id)
                {
                    let _ = answer.send(value);
                } else if value["method"] == "Runtime.exceptionThrown" {
                    eprintln!("page: {}", value["params"]["exceptionDetails"]);
                }
            }
        });
        Chrome {
            child,
            input,
            waiting,
            number: Mutex::new(0),
            profile,
        }
    }

    /// The fake camera of Chrome in full resolution.
    pub fn with_camera(name: &str) -> Chrome {
        Chrome::start(name, &[CAMERA, "--allow-loopback-in-peer-connection"])
    }

    fn send(&self, session: Option<&str>, method: &str, parameters: Value) -> Receiver<Value> {
        let id = {
            let mut number = self.number.lock().unwrap();
            *number += 1;
            *number
        };
        let mut message = json!({ "id": id, "method": method, "params": parameters });
        if let Some(session) = session {
            message["sessionId"] = session.into();
        }
        let (send, answer) = channel();
        self.waiting.lock().unwrap().insert(id, send);
        let mut input = self.input.lock().unwrap();
        input.write_all(format!("{message}\0").as_bytes()).unwrap();
        answer
    }

    #[track_caller]
    fn ask(&self, session: Option<&str>, method: &str, parameters: Value) -> Value {
        let answer = self.send(session, method, parameters);
        let answer = answer.recv_timeout(Duration::from_secs(30)).expect(method);
        assert!(answer["error"].is_null(), "{method}: {}", answer["error"]);
        answer["result"].clone()
    }

    /// Opens a page as a phone of this size would. `before` runs before the scripts of the page.
    #[track_caller]
    pub fn open(&self, url: &str, size: (u32, u32), before: &str) -> Tab<'_> {
        let target = self.ask(None, "Target.createTarget", json!({ "url": "about:blank" }));
        let parameters = json!({ "targetId": target["targetId"], "flatten": true });
        let session = self.ask(None, "Target.attachToTarget", parameters)["sessionId"].clone();
        let tab = Tab {
            chrome: self,
            session: session.as_str().unwrap().into(),
            target: target["targetId"].as_str().unwrap().into(),
        };
        tab.ask("Runtime.enable", json!({}));
        tab.ask("Page.enable", json!({}));
        tab.resize(size);
        tab.ask("Page.addScriptToEvaluateOnNewDocument", json!({ "source": before }));
        tab.ask("Page.navigate", json!({ "url": url }));
        tab.until("document.readyState === 'complete' && !!document.getElementById('go')", 15);
        tab
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Tab<'_> {
    #[track_caller]
    pub fn ask(&self, method: &str, parameters: Value) -> Value {
        self.chrome.ask(Some(&self.session), method, parameters)
    }

    /// Without waiting for an answer, which a page that stands still does not give.
    pub fn tell(&self, method: &str, parameters: Value) {
        drop(self.chrome.send(Some(&self.session), method, parameters));
    }

    pub fn resize(&self, (width, height): (u32, u32)) {
        let (kind, angle) = if width > height { ("landscapePrimary", 90) } else { ("portraitPrimary", 0) };
        self.ask(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": width, "height": height, "deviceScaleFactor": 2, "mobile": true,
                "screenOrientation": { "type": kind, "angle": angle } }),
        );
    }

    #[track_caller]
    pub fn run(&self, script: &str) -> Value {
        let parameters = json!({ "expression": script, "awaitPromise": true,
            "returnByValue": true, "userGesture": true, "replMode": false });
        let result = self.ask("Runtime.evaluate", parameters);
        assert!(result["exceptionDetails"].is_null(), "{script}: {}", result["exceptionDetails"]);
        result["result"]["value"].clone()
    }

    #[track_caller]
    pub fn until(&self, condition: &str, seconds: u64) {
        crate::testing::until(condition, seconds, || {
            let answer = self.chrome.send(
                Some(&self.session),
                "Runtime.evaluate",
                json!({ "expression": condition, "returnByValue": true }),
            );
            let answer = answer.recv_timeout(Duration::from_secs(5)).ok()?;
            (answer["result"]["result"]["value"] == true).then_some(())
        });
    }

    pub fn text(&self, id: &str) -> String {
        let text = self.run(&format!("document.getElementById('{id}').innerText"));
        text.as_str().unwrap_or_default().to_owned()
    }

    pub fn tap(&self, id: &str) {
        self.run(&format!("document.getElementById('{id}').click()"));
    }

    pub fn screenshot(&self, name: &str) {
        let shot = self.ask("Page.captureScreenshot", json!({ "format": "png" }));
        let folder = scratch().join("screens");
        std::fs::create_dir_all(&folder).unwrap();
        let data = shot["data"].as_str().unwrap();
        // The test needs no decoder for this; `base64` is part of the system.
        let mut decode = Command::new("base64")
            .arg("-d")
            .stdin(Stdio::piped())
            .stdout(std::fs::File::create(folder.join(format!("{name}.png"))).unwrap())
            .spawn()
            .unwrap();
        decode.stdin.take().unwrap().write_all(data.as_bytes()).unwrap();
        decode.wait().unwrap();
    }

    pub fn show(&self) {
        self.ask("Page.bringToFront", json!({}));
    }

    pub fn close(self) {
        self.chrome.ask(None, "Target.closeTarget", json!({ "targetId": self.target }));
    }

    /// Stands still as on a phone that is locked, or goes on.
    pub fn freeze(&self, frozen: bool) {
        let state = if frozen { "frozen" } else { "active" };
        self.tell("Page.setWebLifecycleState", json!({ "state": state }));
    }
}

impl Drop for Chrome {
    fn drop(&mut self) {
        drop(self.send(None, "Browser.close", json!({})));
        for _ in 0..50 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}
