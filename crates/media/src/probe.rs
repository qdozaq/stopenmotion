//! Reading a video's size, frame rate and length with ffprobe.

use std::ops::RangeInclusive;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

use crate::files::{failed, ffmpeg_url};
use crate::process::run;
use crate::tools::require_tool;
use crate::{Error, Progress, Result, VideoInfo};

const VALID_RATES: RangeInclusive<f64> = 0.01..=1000.0;

/// What extraction needs to know beyond the public info.
#[derive(Debug)]
pub struct Source {
    pub info: VideoInfo,
    /// HD video that does not say how its colours are encoded. Players take it for bt709,
    /// ffmpeg for bt601.
    pub assume_bt709: bool,
}

/// Only `progress`'s cancellation is used: long files without a stated length take a while.
pub fn inspect(video: &Path, progress: &Progress) -> Result<Source> {
    let meta = video.metadata().map_err(|error| failed("open", video, error))?;
    if !meta.is_file() {
        return Err(failed("open", video, "it is not a file"));
    }
    let mut json = String::new();
    let args = ["-show_streams", "-show_format", "-of", "json"];
    ffprobe(video, &args, progress, |line| json.push_str(line)).map_err(|error| match error {
        Error::Failed(reason) => failed("read", video, format!("it is not a video. {reason}")),
        other => other,
    })?;
    let report: Value = serde_json::from_str(&json)
        .map_err(|error| failed("read", video, format!("unexpected ffprobe output: {error}")))?;
    let mut source = interpret(&report).map_err(|reason| failed("read", video, reason))?;
    let info = &mut source.info;
    if info.fps <= 0.0 || info.duration <= 0.0 {
        let packets = read_packets(video, progress)?;
        if packets.count == 0 {
            return Err(failed("read", video, "it has no frames"));
        }
        if info.fps <= 0.0 {
            // Without usable times the nominal rate is all there is.
            info.fps = packets
                .rate()
                .or_else(|| valid_rate(&report["streams"][0]["r_frame_rate"]))
                .ok_or_else(|| failed("read", video, "its frame rate is unknown"))?;
        }
        if info.duration <= 0.0 {
            info.duration = packets.duration(info.fps);
        }
    }
    Ok(source)
}

fn ffprobe(
    video: &Path, args: &[&str], progress: &Progress, on_line: impl FnMut(&str),
) -> Result<()> {
    let mut command = Command::new(require_tool("ffprobe")?);
    // V: a video stream that is not cover art.
    command.args(["-v", "error", "-select_streams", "V:0"]).args(args);
    command.arg("-i").arg(ffmpeg_url(video)?);
    run("ffprobe", &mut command, progress, on_line)
}

/// A frame rate or duration of 0 means that the file does not say.
fn interpret(report: &Value) -> std::result::Result<Source, String> {
    let container = report["format"]["format_name"].as_str().unwrap_or_default();
    if container == "image2" || container.ends_with("_pipe") {
        return Err("it is a still image, not a video".into());
    }
    let stream = &report["streams"][0];
    let side = |key: &str| stream[key].as_u64().and_then(|side| u32::try_from(side).ok());
    let (Some(width @ 1..), Some(height @ 1..)) = (side("width"), side("height")) else {
        return Err("it has no video in it".into());
    };
    // ffprobe "reads" text files as terminal art.
    if container == "tty" {
        return Err("it is not a video".into());
    }

    let fps = frame_rate(&stream["avg_frame_rate"], &stream["r_frame_rate"]).unwrap_or(0.0);
    let duration = [&stream["duration"], &report["format"]["duration"]]
        .into_iter()
        .filter_map(number)
        .find(|&duration| duration > 0.0)
        .unwrap_or(0.0);

    // Anamorphic video has pixels that are not square.
    let shape = ratio(&stream["sample_aspect_ratio"], ':')
        .filter(|shape| (0.1..10.0).contains(shape) && (shape - 1.0).abs() > 0.01)
        .unwrap_or(1.0);
    let displayed = ((f64::from(width) * shape).round() as u32, height);
    let (width, height) =
        if rotation(stream).rem_euclid(180) == 90 { (displayed.1, displayed.0) } else { displayed };

    let unlabelled = matches!(stream["color_space"].as_str(), None | Some("unknown"));
    let is_yuv = stream["pix_fmt"].as_str().is_some_and(|format| format.starts_with("yuv"));
    let is_hd = width.max(height) >= 1280 || width.min(height) >= 720;
    Ok(Source {
        info: VideoInfo { width, height, fps, duration },
        assume_bt709: unlabelled && is_yuv && is_hd,
    })
}

/// In degrees; from the display matrix, or the tag that older files have instead.
fn rotation(stream: &Value) -> i64 {
    let matrix = stream["side_data_list"].as_array().into_iter().flatten();
    matrix
        .filter_map(|data| number(&data["rotation"]))
        .chain(number(&stream["tags"]["rotate"]))
        .next()
        .map_or(0, |degrees| (degrees / 90.0).round() as i64 * 90)
}

/// The real rate is the nominal one for constant-rate video, but for variable-rate clips it is
/// often a meaningless common multiple such as 600; then the average is right. Without an average,
/// as in what browsers record, a high rate is more likely the timestamp unit (1000) than true.
fn frame_rate(average: &Value, real: &Value) -> Option<f64> {
    match (valid_rate(average), valid_rate(real)) {
        (Some(average), Some(real)) if (real / average - 1.0).abs() < 0.1 => Some(real),
        (Some(average), _) => Some(average),
        (None, real) => real.filter(|&fps| fps <= 120.0),
    }
}

fn valid_rate(rate: &Value) -> Option<f64> {
    ratio(rate, '/').filter(|fps| VALID_RATES.contains(fps))
}

fn ratio(value: &Value, separator: char) -> Option<f64> {
    let (above, below) = value.as_str()?.split_once(separator)?;
    let ratio = above.parse::<f64>().ok()? / below.parse::<f64>().ok()?;
    ratio.is_finite().then_some(ratio)
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

/// The packets of a video, one per frame.
struct Packets {
    count: u32,
    /// How many of them have a time.
    timed: u32,
    first: f64,
    last: f64,
}

impl Packets {
    fn rate(&self) -> Option<f64> {
        let rate = f64::from(self.timed.saturating_sub(1)) / (self.last - self.first);
        Some(rate).filter(|rate| VALID_RATES.contains(rate))
    }

    fn duration(&self, fps: f64) -> f64 {
        let frame = 1.0 / fps;
        if self.last > self.first {
            self.last - self.first + frame
        } else {
            f64::from(self.count) * frame
        }
    }
}

/// Reads the whole file. For what its header does not say, such as in what browsers record.
fn read_packets(video: &Path, progress: &Progress) -> Result<Packets> {
    let mut packets = Packets { count: 0, timed: 0, first: f64::MAX, last: f64::MIN };
    let args = ["-show_entries", "packet=pts_time", "-of", "csv=p=0"];
    ffprobe(video, &args, progress, |line| {
        packets.count += u32::from(!line.is_empty());
        if let Ok(time) = line.trim_end_matches(',').parse::<f64>() {
            packets.timed += 1;
            packets.first = packets.first.min(time);
            packets.last = packets.last.max(time);
        }
    })?;
    Ok(packets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(stream: Value) -> Value {
        let mut whole = json!({
            "width": 1920, "height": 1080, "avg_frame_rate": "30/1", "r_frame_rate": "30/1",
            "duration": "2.0", "pix_fmt": "yuv420p",
        });
        whole.as_object_mut().unwrap().extend(stream.as_object().unwrap().clone());
        json!({ "streams": [whole], "format": { "format_name": "mov,mp4", "duration": "3.0" } })
    }

    #[test]
    fn rotation_comes_from_side_data_or_tag() {
        for (stream, size) in [
            (json!({}), (1920, 1080)),
            (json!({"side_data_list": [{"x": 1}, {"rotation": -90}]}), (1080, 1920)),
            (json!({"side_data_list": [{"rotation": 180}]}), (1920, 1080)),
            (json!({"tags": {"rotate": "270"}}), (1080, 1920)),
        ] {
            let info = interpret(&report(stream)).unwrap().info;
            assert_eq!((info.width, info.height), size);
        }
    }

    #[test]
    fn anamorphic_video_is_as_wide_as_displayed() {
        let stream = json!({"width": 1440, "sample_aspect_ratio": "4:3"});
        assert_eq!(interpret(&report(stream)).unwrap().info.width, 1920);
        let stream = json!({"sample_aspect_ratio": "0:1"});
        assert_eq!(interpret(&report(stream)).unwrap().info.width, 1920);
    }

    #[test]
    fn frame_rate_ignores_meaningless_real_rates() {
        let rate = |average: &str, real: &str| frame_rate(&json!(average), &json!(real));
        assert_eq!(rate("30000/1001", "30000/1001"), Some(30000.0 / 1001.0));
        assert_eq!(rate("2990/100", "30/1"), Some(30.0));
        assert_eq!(rate("2990/100", "600/1"), Some(29.9));
        assert_eq!(rate("0/0", "25/1"), Some(25.0));
        assert_eq!(rate("24/1", "90000/1"), Some(24.0));
        assert_eq!(rate("0/0", "120/1"), Some(120.0));
        assert_eq!(rate("0/0", "1000/1"), None);
        assert_eq!(rate("0/0", "0/0"), None);
    }

    #[test]
    fn packets_give_the_rate_if_they_have_times() {
        let packets = Packets { count: 121, timed: 121, first: 1.0, last: 5.0 };
        assert_eq!(packets.rate(), Some(30.0));
        assert_eq!(packets.duration(30.0), 4.0 + 1.0 / 30.0);
        // One frame; no times at all; every frame at the same time.
        for (timed, first, last) in [(1, 2.0, 2.0), (0, f64::MAX, f64::MIN), (9, 2.0, 2.0)] {
            let packets = Packets { count: 10, timed, first, last };
            assert_eq!(packets.rate(), None);
            assert_eq!(packets.duration(10.0), 1.0);
        }
    }

    #[test]
    fn duration_falls_back_to_the_container() {
        assert_eq!(interpret(&report(json!({}))).unwrap().info.duration, 2.0);
        assert_eq!(interpret(&report(json!({"duration": null}))).unwrap().info.duration, 3.0);
    }
}
