//! Video to JPEG frames.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::files::{failed, ffmpeg_url, move_into, scratch_dir};
use crate::pictures::fit;
use crate::probe::inspect;
use crate::process::run;
use crate::tools::require_tool;
use crate::{Error, Progress, Result, Trim};

pub fn extract_frames(
    video: &Path, out_dir: &Path, trim: Trim, max_side: u32, progress: &Progress,
) -> Result<Vec<PathBuf>> {
    let ffmpeg = require_tool("ffmpeg")?;
    let source = inspect(video, progress)?;
    let info = &source.info;
    let start = trim.start;
    if !start.is_finite()
        || start < 0.0
        || trim.duration.is_some_and(|d| !d.is_finite() || d <= 0.0)
    {
        return Err(Error::Failed("The trim must start at 0 or later and be longer than 0".into()));
    }
    if start >= info.duration {
        return Err(Error::Failed(format!(
            "The trim starts at {start:.2} s, but the video is only {:.2} s long",
            info.duration
        )));
    }
    if max_side == 0 {
        return Err(Error::Failed("The largest side of the frames must be at least 1".into()));
    }

    // Begin with the frame on screen at `start`. Seeking a quarter frame early keeps rounded
    // timestamps from dropping it, and the fps filter's rounding takes the quarter out again.
    let first = (start * info.fps + 1e-3).floor();
    let seek = ((first - 0.25) / info.fps).max(0.0);
    let available = info.duration - start;
    let length = trim.duration.map_or(available, |duration| duration.min(available));

    let (width, height) = if info.width.max(info.height) > max_side {
        fit((info.width, info.height), (max_side, max_side))
    } else {
        (info.width, info.height)
    };
    // JPEG is bt601 at full range, whatever the video is.
    let matrix = if source.assume_bt709 { ":in_color_matrix=bt709" } else { "" };
    let filter = format!(
        "fps=fps={}:start_time=0,scale={width}:{height}\
         :flags=lanczos+accurate_rnd+full_chroma_int{matrix}\
         :out_color_matrix=bt601:out_range=pc,format=yuv420p,setsar=1",
        info.fps
    );

    let created = !out_dir.exists();
    fs::create_dir_all(out_dir).map_err(|error| failed("create", out_dir, error))?;
    let extract = || {
        let scratch = scratch_dir(out_dir)?;
        let mut command = Command::new(&ffmpeg);
        // The output pattern is relative to the working directory: a % in a folder name would
        // be taken for part of the pattern.
        command.current_dir(scratch.path());
        command.args(["-v", "error", "-nostats", "-nostdin", "-progress", "pipe:1"]);
        command.args(["-ss", &format!("{seek:.6}"), "-i"]).arg(ffmpeg_url(video)?);
        command.args(["-map", "0:V:0", "-vf", &filter]);
        if let Some(duration) = trim.duration {
            let frames = (duration * info.fps).round().max(1.0);
            command.args(["-frames:v", &frames.to_string()]);
        }
        command.args(["-c:v", "mjpeg", "-q:v", "2", "-color_range", "pc"]);
        command.args(["-f", "image2", "-start_number", "1", "%06d.jpg"]);
        run("ffmpeg", &mut command, progress, |line| {
            let time = line.strip_prefix("out_time_us=").and_then(|time| time.parse::<f64>().ok());
            if let Some(time) = time {
                progress.set((time / 1e6 / length).min(0.99) as f32);
            }
        })?;

        let names: Vec<String> = (1..)
            .map(|number| format!("{number:06}.jpg"))
            .take_while(|name| scratch.path().join(name).exists())
            .collect();
        if names.is_empty() {
            return Err(failed("read", video, format!("there are no frames after {start:.2} s")));
        }
        move_into(scratch.path(), out_dir, &names)
    };
    let result = extract();
    match result {
        Ok(_) => progress.set(1.0),
        Err(_) if created => {
            // Only succeeds if it is empty.
            let _ = fs::remove_dir(out_dir);
        }
        Err(_) => {}
    }
    result
}
