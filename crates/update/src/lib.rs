//! Finds out whether there is a newer version of the app, and puts it in the place of this one. No UI.
//!
//! A release has a small file, [`FEED`], that names the newest version and a file for each system. Those are
//! signed with a key that only the release process has, so that neither a break-in at the server nor anyone on the
//! way can hand out something else. The signature also covers the version and the system.

mod place;

pub use place::{Place, relaunch};
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig};

/// Always that of the newest release.
pub const FEED: &str = "https://github.com/qdozaq/stopenmotion/releases/latest/download/latest.json";
/// Which file of a release is for this computer. That for Macs runs on both kinds.
pub const SYSTEM: &str = if cfg!(target_os = "macos") {
    "macos"
} else if cfg!(all(windows, target_arch = "x86_64")) {
    "windows-x86_64"
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    "linux-x86_64"
} else {
    "none"
};
const KEY: &str = include_str!("../update.pub");
/// Nothing the app consists of is anywhere near as large.
const MOST: u64 = 1 << 30;
const PATIENCE: Duration = Duration::from_secs(20);

/// Where new versions come from.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub feed: String,
    /// The public key, as minisign writes it.
    pub key: String,
}

impl Default for Source {
    fn default() -> Self {
        Source { feed: FEED.into(), key: KEY.into() }
    }
}

/// What [`FEED`] says.
#[derive(Debug, Serialize, Deserialize)]
struct Feed {
    version: String,
    /// What is new, for people.
    page: String,
    files: BTreeMap<String, Asset>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Asset {
    url: String,
    bytes: u64,
    signature: String,
}

/// A version newer than this one.
#[derive(Debug, Clone, PartialEq)]
pub struct Newer {
    pub version: String,
    pub page: String,
    pub bytes: u64,
    file: Asset,
}

/// Told how far along it is, from 0 to 1. Returns false to stop.
pub type Step<'a> = &'a mut dyn FnMut(f32) -> bool;

/// Whether there is a version newer than `current`.
pub fn check(source: &Source, current: &str) -> Result<Option<Newer>, String> {
    let mut text = String::new();
    open(source, &source.feed)?.take(1 << 20).read_to_string(&mut text).map_err(offline)?;
    let feed: Feed = serde_json::from_str(&text).map_err(|_| "The list of versions cannot be read. Try again later.".to_owned())?;
    let version = |text: &str| semver::Version::parse(text).map_err(|e| format!("{text} is not a version: {e}"));
    if version(&feed.version)? <= version(current)? {
        return Ok(None);
    }
    // One without a file for this system is none for it.
    let Some(file) = feed.files.get(SYSTEM).cloned() else { return Ok(None) };
    // It is opened in the browser.
    let page = if feed.page.starts_with("https://") { feed.page } else { String::new() };
    Ok(Some(Newer { version: feed.version, page, bytes: file.bytes, file }))
}

/// Downloads a newer version, makes sure of it, and puts it where this one is. This one goes on running; the new one
/// is there from the next start on. If anything goes wrong, everything is as before.
pub fn install(source: &Source, newer: &Newer, place: &Place, step: Step) -> Result<(), String> {
    // Before the download: it would be in vain.
    place.is_writable()?;
    let file = fetch(source, newer, step)?;
    let key = PublicKey::decode(source.key.trim()).map_err(|e| format!("The key for updates is broken: {e}"))?;
    let forged = |_| "The update is not a genuine one, so it was not installed.".to_owned();
    let signature = Signature::decode(&newer.file.signature).map_err(forged)?;
    key.verify(&file, &signature, false).map_err(forged)?;
    // A genuine file could still be that of an older version, or for another system.
    if signature.trusted_comment() != signed_for(&newer.version, SYSTEM) {
        return Err("The update is not the version it claims to be, so it was not installed.".into());
    }
    place.put(&file, &newer.version)
}

/// What has to be written into a signature.
pub fn signed_for(version: &str, system: &str) -> String {
    format!("stopenmotion {version} {system}")
}

fn fetch(source: &Source, newer: &Newer, step: Step) -> Result<Vec<u8>, String> {
    let size = newer.file.bytes;
    if size > MOST {
        return Err("The update is too large to be one.".into());
    }
    let mut body = open(source, &newer.file.url)?.take(size + 1);
    let mut file = Vec::with_capacity(size as usize);
    let mut part = vec![0; 1 << 17];
    loop {
        if !step(file.len() as f32 / size.max(1) as f32) {
            return Err("cancelled".into());
        }
        match body.read(&mut part) {
            Ok(0) => break,
            Ok(n) => file.extend_from_slice(&part[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(offline(e)),
        }
    }
    if file.len() as u64 != size {
        return Err("The update did not arrive as a whole. Try again.".into());
    }
    Ok(file)
}

fn open(source: &Source, url: &str) -> Result<impl Read + use<>, String> {
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder()
        .https_only(source.feed.starts_with("https:"))
        .tls_config(tls)
        .user_agent("stopenmotion")
        .timeout_resolve(Some(PATIENCE))
        .timeout_connect(Some(PATIENCE))
        .timeout_recv_response(Some(PATIENCE))
        .timeout_per_read(Some(PATIENCE))
        .build();
    match ureq::Agent::new_with_config(config).get(url).call() {
        Ok(answer) => Ok(answer.into_body().into_reader()),
        Err(ureq::Error::StatusCode(404)) => Err("There is no release to update to yet.".into()),
        Err(ureq::Error::StatusCode(code)) => Err(format!("github.com cannot answer just now (error {code}). Try again later.")),
        Err(e) => Err(offline(e)),
    }
}

fn offline(e: impl std::fmt::Display) -> String {
    format!("Could not reach github.com. Check the internet connection. ({e})")
}
