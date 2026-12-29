//! The sound of a recording or video, as plain samples.

use std::fs;
use std::path::Path;
use std::process::Command;

use crate::files::{failed, ffmpeg_url, scratch_dir};
use crate::process::run;
use crate::tools::require_tool;
use crate::{Error, Progress, Result, Trim};

pub fn extract_sound(source: &Path, out: &Path, rate: u32, trim: Trim, progress: &Progress) -> Result<()> {
    let ffmpeg = require_tool("ffmpeg")?;
    let meta = source.metadata().map_err(|error| failed("open", source, error))?;
    if !meta.is_file() {
        return Err(failed("open", source, "it is not a file"));
    }
    let folder = out.parent().ok_or_else(|| failed("write", out, "it is not a file name"))?;
    fs::create_dir_all(folder).map_err(|error| failed("create", folder, error))?;
    let scratch = scratch_dir(folder)?;
    let file = scratch.path().join("sound.wav");

    let mut length = trim.duration;
    let mut command = Command::new(ffmpeg);
    command.args(["-v", "error", "-nostats", "-nostdin", "-progress", "pipe:1"]);
    command.args(["-ss", &format!("{:.6}", trim.start.max(0.0)), "-i"]).arg(ffmpeg_url(source)?);
    if let Some(duration) = trim.duration {
        command.args(["-t", &format!("{duration:.6}")]);
    } else {
        length = duration(source, progress)?.map(|all| all - trim.start);
    }
    command.args(["-map", "0:a:0", "-ac", "1", "-ar", &rate.to_string(), "-c:a", "pcm_s16le"]);
    command.args(["-fflags", "+bitexact", "-flags:a", "+bitexact", "-map_metadata", "-1", "-f", "wav"]);
    command.arg(ffmpeg_url(&file)?);
    let result = run("ffmpeg", &mut command, progress, |line| {
        let time = line.strip_prefix("out_time_us=").and_then(|time| time.parse::<f64>().ok());
        if let (Some(time), Some(length)) = (time, length.filter(|l| *l > 0.0)) {
            progress.set((time / 1e6 / length).min(0.99) as f32);
        }
    });
    match result {
        Err(Error::Failed(reason)) if reason.contains("matches no streams") => {
            return Err(failed("read", source, "there is no sound in it"));
        }
        other => other?,
    }
    // Only a header: it began after the end.
    if fs::metadata(&file)?.len() <= 100 {
        return Err(failed("read", source, format!("there is no sound after {:.2} s", trim.start)));
    }
    fs::rename(&file, out).map_err(|error| failed("write", out, error))?;
    progress.set(1.0);
    Ok(())
}

/// In seconds, if the file says.
fn duration(source: &Path, progress: &Progress) -> Result<Option<f64>> {
    let mut command = Command::new(require_tool("ffprobe")?);
    command.args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", "-i"]);
    command.arg(ffmpeg_url(source)?);
    let mut found = None;
    run("ffprobe", &mut command, progress, |line| found = line.trim().parse().ok())?;
    Ok(found)
}
