//! Fetching a reference video with yt-dlp.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::files::{failed, scratch_dir};
use crate::process::run;
use crate::tools::{find_tool, require_tool};
use crate::{Error, Progress, Result};

const PROGRESS_PREFIX: &str = "progress ";
const FILE_PREFIX: &str = "file ";

/// The programs a download uses.
struct Tools {
    yt_dlp: PathBuf,
    ffmpeg: Option<PathBuf>,
    /// yt-dlp needs one of these for YouTube, and only looks for deno by itself.
    js_runtimes: Vec<(&'static str, PathBuf)>,
    /// Only the sound is wanted.
    sound: bool,
}

pub fn download(url: &str, out_dir: &Path, sound: bool, progress: &Progress) -> Result<PathBuf> {
    let url = check_url(url)?;
    let tools = Tools {
        yt_dlp: require_tool("yt-dlp")?,
        ffmpeg: find_tool("ffmpeg"),
        js_runtimes: ["deno", "node"]
            .into_iter()
            .filter_map(|name| Some((name, find_tool(name)?)))
            .collect(),
        sound,
    };
    download_with(&tools, url, out_dir, progress)
}

fn check_url(url: &str) -> Result<&str> {
    let url = url.trim();
    let rest = url.split_once("://").and_then(|(scheme, rest)| {
        ["http", "https"].iter().any(|web| scheme.eq_ignore_ascii_case(web)).then_some(rest)
    });
    match rest {
        Some(rest)
            if rest.starts_with(|first: char| first.is_alphanumeric() || first == '[')
                && !url.contains(|c: char| c.is_whitespace() || c.is_control()) =>
        {
            Ok(url)
        }
        _ => Err(Error::Failed(
            "That is not a web address. It must start with http:// or https://".into(),
        )),
    }
}

fn download_with(tools: &Tools, url: &str, out_dir: &Path, progress: &Progress) -> Result<PathBuf> {
    fs::create_dir_all(out_dir).map_err(|error| failed("create", out_dir, error))?;
    // Working inside a scratch folder keeps partial files out of sight, and the folder's name
    // out of yt-dlp's output template, where % and $ have a meaning.
    let scratch = scratch_dir(out_dir)?;
    progress.set(0.0);
    let mut file = None;
    let mut attempt = |js_runtimes: bool| {
        let mut command = Command::new(&tools.yt_dlp);
        command.current_dir(scratch.path()).args(arguments(tools, js_runtimes, url));
        run("yt-dlp", &mut command, progress, |line| {
            if let Some(fraction) = parse_progress(line) {
                // The estimated size of a stream in pieces varies; do not run backwards.
                progress.set(fraction.min(0.99).max(progress.get()));
            } else if let Some(path) = line.strip_prefix(FILE_PREFIX) {
                file = Some(scratch.path().join(path));
            }
        })
    };
    match attempt(true) {
        // Versions before November 2025 do not have the option, and do not need it.
        Err(Error::Failed(log)) if log.contains("no such option: --js-runtimes") => attempt(false)?,
        result => result?,
    }

    let file = file.filter(|file| file.is_file()).ok_or_else(|| {
        Error::Failed("yt-dlp found nothing to download there (live streams do not work)".into())
    })?;
    let target = unused_path(out_dir, &file);
    fs::rename(&file, &target).map_err(|error| failed("write", &target, error))?;
    progress.set(1.0);
    Ok(target)
}

fn arguments(tools: &Tools, js_runtimes: bool, url: &str) -> Vec<OsString> {
    let progress_template = format!(
        "download:{PROGRESS_PREFIX}%(progress.downloaded_bytes)s %(progress.total_bytes)s \
         %(progress.total_bytes_estimate)s"
    );
    let print_file = format!("after_move:{FILE_PREFIX}%(filepath)s");
    let mut args: Vec<OsString> = [
        "--ignore-config",
        "--no-playlist",
        "--no-cookies",
        "--no-cookies-from-browser",
        // A live stream would never end.
        "--match-filters",
        "!is_live",
        // Sites that do not tell the height are given the benefit of the doubt.
        "--format",
        if tools.sound { "ba/b" } else { "bv[height<=?720]/b[height<=?720]/bv*[height<=?720]" },
        // Of the largest ones, H.264 is the quickest to decode.
        "--format-sort",
        if tools.sound { "quality" } else { "res,vcodec:h264" },
        "--output",
        "%(title).80B [%(id).40B].%(ext)s",
        "--newline",
        // --print silences the progress unless asked for.
        "--progress",
        "--progress-template",
        &progress_template,
        "--print",
        &print_file,
    ]
    .map(OsString::from)
    .into();
    if let Some(ffmpeg) = &tools.ffmpeg {
        args.extend(["--ffmpeg-location".into(), ffmpeg.into()]);
    }
    if js_runtimes {
        for (name, path) in &tools.js_runtimes {
            let mut runtime = OsString::from(format!("{name}:"));
            runtime.push(path);
            args.extend(["--js-runtimes".into(), runtime]);
        }
    }
    args.extend(["--".into(), url.into()]);
    args
}

/// `progress <downloaded> <total> <estimated total>`, each of which may be `NA`.
fn parse_progress(line: &str) -> Option<f32> {
    let mut numbers = line
        .strip_prefix(PROGRESS_PREFIX)?
        .split_whitespace()
        .map(|number| number.parse::<f64>().ok().filter(|number| *number > 0.0));
    let done = numbers.next()??;
    let total = numbers.flatten().next()?;
    Some((done / total) as f32)
}

/// `out_dir/<name of file>`, or with a number if that exists: it may well be another video.
fn unused_path(out_dir: &Path, file: &Path) -> PathBuf {
    let plain = out_dir.join(file.file_name().unwrap_or_default());
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let extension = file.extension().unwrap_or_default().to_string_lossy();
    std::iter::once(plain)
        .chain((2..).map(|number| out_dir.join(format!("{stem} {number}.{extension}"))))
        .find(|path| path.symlink_metadata().is_err())
        .expect("endless")
}

// With scripts in place of yt-dlp.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::thread;
    use std::time::{Duration, Instant};

    const URL: &str = "https://example.com/watch?v=-x&list=1";

    fn fake(dir: &Path, script: &str) -> Tools {
        let yt_dlp = dir.join("fake yt-dlp");
        fs::write(&yt_dlp, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&yt_dlp, fs::Permissions::from_mode(0o755)).unwrap();
        Tools {
            yt_dlp,
            ffmpeg: Some("/opt/ff mpeg".into()),
            js_runtimes: vec![("node", "/opt/node".into())],
            sound: false,
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn only_web_addresses() {
        for url in ["http://a.b/c", " HTTPS://youtu.be/x?t=1 \n", "https://[::1]/x"] {
            assert_eq!(check_url(url).unwrap(), url.trim());
        }
        for url in [
            "",
            "x",
            "file:///etc/passwd",
            "ftp://a.b",
            "--exec=x",
            "https://",
            "http://a b",
            "ytsearch:x",
        ] {
            assert!(check_url(url).is_err(), "{url}");
        }
    }

    #[test]
    fn progress_lines() {
        assert_eq!(parse_progress("progress 50 200 NA"), Some(0.25));
        assert_eq!(parse_progress("progress 50 NA 100.0"), Some(0.5));
        assert_eq!(parse_progress("progress 50 NA NA"), None);
        assert_eq!(parse_progress("progress NA NA NA"), None);
        assert_eq!(parse_progress("[download] 50%"), None);
    }

    #[test]
    fn runs_yt_dlp_safely_and_returns_its_file() {
        let root = tempfile::tempdir().unwrap();
        let tools = fake(
            root.path(),
            r#"printf '%s\n' "$@" > ../args
            echo "progress 10 100 NA"; echo "progress 100 100 NA"
            echo video > "-ü 100%.mp4"; echo "file -ü 100%.mp4""#,
        );
        let out = root.path().join("50% $HOME");
        let progress = Progress::default();
        let first = download_with(&tools, URL, &out, &progress).unwrap();
        assert_eq!(first, out.join("-ü 100%.mp4"));
        assert_eq!(progress.get(), 1.0);

        let args = fs::read_to_string(out.join("args")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(args[args.len() - 2..], ["--", URL]);
        for expected in [
            ["--ffmpeg-location", "/opt/ff mpeg"],
            ["--js-runtimes", "node:/opt/node"],
            ["--ignore-config", "--no-playlist"],
        ] {
            assert!(args.windows(2).any(|pair| pair == expected), "{expected:?} in {args:?}");
        }

        let second = download_with(&tools, URL, &out, &progress).unwrap();
        assert_eq!(second, out.join("-ü 100% 2.mp4"));
        assert_eq!(names(&out), ["-ü 100% 2.mp4", "-ü 100%.mp4", "args"]);
    }

    #[test]
    fn old_versions_run_without_js_runtimes() {
        let root = tempfile::tempdir().unwrap();
        let tools = fake(
            root.path(),
            r#"case "$*" in *--js-runtimes*) echo "yt-dlp: error: no such option: --js-runtimes" >&2; exit 2;; esac
            echo x > a.mp4; echo "file a.mp4""#,
        );
        let out = root.path().join("out");
        assert_eq!(
            download_with(&tools, URL, &out, &Progress::default()).unwrap(),
            out.join("a.mp4")
        );
    }

    #[test]
    fn failure_and_cancel_leave_nothing() {
        let root = tempfile::tempdir().unwrap();
        let out = root.path().join("out");
        let tools =
            fake(root.path(), "echo x > a.part; echo 'ERROR: Video unavailable' >&2; exit 1");
        let error = download_with(&tools, URL, &out, &Progress::default()).unwrap_err();
        assert_eq!(error.to_string(), "yt-dlp failed: ERROR: Video unavailable");
        assert!(names(&out).is_empty());

        let tools = fake(root.path(), "exit 0");
        assert!(download_with(&tools, URL, &out, &Progress::default()).is_err());

        let tools = fake(root.path(), "echo x > a.part; sleep 30");
        let progress = Progress::default();
        let cancel = progress.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            cancel.cancel();
        });
        let started = Instant::now();
        let result = download_with(&tools, URL, &out, &progress);
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(names(&out).is_empty());
    }

    /// STOPENMOTION_YT_DLP=/path/to/yt-dlp cargo test -- --ignored --nocapture real_download
    #[test]
    #[ignore = "needs yt-dlp and the internet"]
    fn real_download() {
        let root = tempfile::tempdir().unwrap();
        let out = root.path().join("50% $HOME ü");
        let progress = Progress::default();
        let seen = progress.clone();
        let watcher = thread::spawn(move || {
            let mut values = vec![0.0];
            while *values.last().unwrap() < 1.0 && !seen.is_cancelled() {
                if seen.get() != *values.last().unwrap() {
                    values.push(seen.get());
                }
                thread::sleep(Duration::from_millis(1));
            }
            values
        });
        let result = download("https://www.youtube.com/watch?v=jNQXAC9IVRw", &out, false, &progress);
        if result.is_err() {
            progress.cancel();
        }
        let progress_values = watcher.join().unwrap();
        let file = result.unwrap();
        let info = crate::probe(&file).unwrap();
        println!("{}\n{info:?}\nprogress {progress_values:?}", file.display());
        assert_eq!(names(&out).len(), 1);
        assert!(info.height <= 720 && (18.0..20.0).contains(&info.duration));
        assert!(progress_values.len() > 2, "no progress was seen");

        let frames_dir = root.path().join("frames");
        let trim = crate::Trim { start: 2.0, duration: Some(1.0) };
        let frames =
            crate::extract_frames(&file, &frames_dir, trim, 200, &Progress::default()).unwrap();
        assert_eq!(frames.len(), info.fps.round() as usize);
    }
}
