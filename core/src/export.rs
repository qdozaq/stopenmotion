//! Export: image sequences and video files via bundled/system ffmpeg.

use crate::project::{filename_slug, Project};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Jpeg,
    Png,
    Tiff,
    Mp4,
    Mov,
}

impl ExportFormat {
    /// File extension (no dot).
    pub fn ext(&self) -> &'static str {
        match self {
            ExportFormat::Jpeg => "jpg",
            ExportFormat::Png => "png",
            ExportFormat::Tiff => "tiff",
            ExportFormat::Mp4 => "mp4",
            ExportFormat::Mov => "mov",
        }
    }

    pub fn is_video(&self) -> bool {
        matches!(self, ExportFormat::Mp4 | ExportFormat::Mov)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportOptions {
    pub format: ExportFormat,
    /// Inclusive frame range `(start, end)`; `None` = all frames.
    pub range: Option<(usize, usize)>,
    /// Playback fps for video exports (defaults to project fps if 0).
    pub fps: u32,
    /// Override ffmpeg binary location (for tests / unusual installs).
    pub ffmpeg: Option<PathBuf>,
    /// Output directory; defaults to `<project_dir>/exports/`.
    pub out_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportReport {
    /// Output file (video) or directory (image sequence).
    pub output: PathBuf,
    pub frames_written: usize,
}

/// Export the project's frames.
///
/// - Image sequence: copy/rename frames into `out_dir` as `frame_%05d.<ext>`
///   (transcode via ffmpeg when the source format differs).
/// - Mp4/Mov: run ffmpeg over the (sub)sequence with the project/export fps,
///   H.264 codec, yuv420p for compatibility.
pub fn export(project: &Project, opts: &ExportOptions) -> crate::Result<ExportReport> {
    let indices = frame_indices(project, opts.range)?;
    if opts.format.is_video() {
        export_video(project, opts, &indices)
    } else {
        export_image_sequence(project, opts, &indices)
    }
}

/// Resolve the inclusive frame index list, validating the requested range.
fn frame_indices(project: &Project, range: Option<(usize, usize)>) -> crate::Result<Vec<usize>> {
    let count = project.frame_count();
    match range {
        None => Ok((0..count).collect()),
        Some((start, end)) => {
            if start > end {
                return Err(crate::Error::Export(format!(
                    "invalid frame range: start {start} is after end {end}"
                )));
            }
            if start >= count || end >= count {
                return Err(crate::Error::IndexOutOfRange {
                    index: start.max(end),
                });
            }
            Ok((start..=end).collect())
        }
    }
}

/// Output directory for an export: `opts.out_dir` or `<project_dir>/exports/`,
/// created if missing.
fn output_dir(project: &Project, opts: &ExportOptions) -> crate::Result<PathBuf> {
    let dir = opts
        .out_dir
        .clone()
        .unwrap_or_else(|| project.project_dir.join("exports"));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Run ffmpeg, mapping failures (including a missing binary) to
/// [`crate::Error::Export`] with ffmpeg's stderr in the message.
fn run_ffmpeg(ffmpeg: &Path, args: &[OsString]) -> crate::Result<()> {
    let output = Command::new(ffmpeg).args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            crate::Error::Export(format!(
                "ffmpeg not found at {:?}; install ffmpeg or set ExportOptions::ffmpeg",
                ffmpeg
            ))
        } else {
            crate::Error::Export(format!("failed to run ffmpeg: {e}"))
        }
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(crate::Error::Export(format!(
            "ffmpeg {} failed: {}",
            ffmpeg.display(),
            stderr.trim()
        )));
    }
    Ok(())
}

/// Copy/rename the in-range frames into `out_dir` as `frame_%05d.<ext>`,
/// transcoding via ffmpeg when the source format differs from the target.
/// Frame numbers are preserved from the source so exported frames still map
/// 1:1 to project frames.
fn export_image_sequence(
    project: &Project,
    opts: &ExportOptions,
    indices: &[usize],
) -> crate::Result<ExportReport> {
    let out_dir = output_dir(project, opts)?;
    let target_ext = opts.format.ext();
    let mut frames_written = 0;
    for &i in indices {
        let src = &project.frames[i];
        let dest = out_dir.join(format!("frame_{i:05}.{target_ext}"));
        let src_ext = src
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if src_ext == target_ext {
            // Same-volume fast path: a hard link avoids copying the bytes.
            if std::fs::hard_link(src, &dest).is_err() {
                std::fs::copy(src, &dest)?;
            }
        } else {
            let ffmpeg = opts
                .ffmpeg
                .clone()
                .unwrap_or_else(|| PathBuf::from("ffmpeg"));
            run_ffmpeg(
                &ffmpeg,
                &[
                    OsString::from("-y"),
                    OsString::from("-i"),
                    src.as_os_str().to_os_string(),
                    dest.as_os_str().to_os_string(),
                ],
            )?;
        }
        frames_written += 1;
    }
    Ok(ExportReport {
        output: out_dir,
        frames_written,
    })
}

/// Encode the in-range frames to an H.264 video with ffmpeg. Frames are
/// staged into a temporary directory with contiguous `frame_%05d` names so
/// partial ranges form a valid image2 sequence for ffmpeg.
fn export_video(
    project: &Project,
    opts: &ExportOptions,
    indices: &[usize],
) -> crate::Result<ExportReport> {
    if indices.is_empty() {
        return Err(crate::Error::Export(
            "no frames in range; nothing to export".to_string(),
        ));
    }
    let out_dir = output_dir(project, opts)?;
    let fps = if opts.fps > 0 { opts.fps } else { project.fps };
    // Re-sanitize the project name at the join site: a loaded project.json
    // can carry a hostile name that would escape out_dir.
    let out_path = out_dir.join(format!("{}.{}", filename_slug(&project.name), opts.format.ext()));
    let ffmpeg = opts
        .ffmpeg
        .clone()
        .unwrap_or_else(|| PathBuf::from("ffmpeg"));

    let exts: Vec<String> = indices
        .iter()
        .map(|&i| {
            project.frames[i]
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("jpg")
                .to_lowercase()
        })
        .collect();
    let uniform_ext = exts[0].clone();
    // Mixed frame formats cannot share one image2 pattern; transcode every
    // staged frame to .jpg instead of assuming the first frame's extension.
    let mixed = exts.iter().any(|e| *e != uniform_ext);
    // Unpredictable, OS-managed staging directory (auto-removed on drop).
    let staging = tempfile::Builder::new()
        .prefix("stopenmotion-export-")
        .tempdir()?;
    let tmp_dir = staging.path();
    let stage_ext;
    if mixed {
        for (n, &i) in indices.iter().enumerate() {
            let dest = tmp_dir.join(format!("frame_{n:05}.jpg"));
            run_ffmpeg(
                &ffmpeg,
                &[
                    OsString::from("-y"),
                    OsString::from("-i"),
                    project.frames[i].as_os_str().to_os_string(),
                    dest.as_os_str().to_os_string(),
                ],
            )?;
        }
        stage_ext = "jpg".to_string();
    } else {
        for (n, &i) in indices.iter().enumerate() {
            std::fs::copy(
                &project.frames[i],
                tmp_dir.join(format!("frame_{n:05}.{uniform_ext}")),
            )?;
        }
        stage_ext = uniform_ext;
    }

    let pattern = tmp_dir.join(format!("frame_%05d.{stage_ext}"));
    let args: Vec<OsString> = [
        OsString::from("-y"),
        OsString::from("-framerate"),
        OsString::from(fps.to_string()),
        OsString::from("-i"),
        pattern.as_os_str().to_os_string(),
        OsString::from("-c:v"),
        OsString::from("libx264"),
        OsString::from("-pix_fmt"),
        OsString::from("yuv420p"),
        OsString::from("-crf"),
        OsString::from("18"),
        out_path.as_os_str().to_os_string(),
    ]
    .to_vec();
    let result = run_ffmpeg(&ffmpeg, &args);
    // `staging` (a tempfile::TempDir) is removed here on drop.
    drop(staging);
    result?;

    Ok(ExportReport {
        output: out_path,
        frames_written: indices.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// True when an `ffmpeg` binary can be located and executed.
    fn ffmpeg_available() -> bool {
        Command::new("ffmpeg")
            .arg("-version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    /// Build a project with `count` frames of the given format. With ffmpeg
    /// present the frames are tiny valid images; without it, placeholder
    /// bytes suffice for the copy/range tests (copying never decodes).
    fn build_project(ext: &str, count: usize) -> (tempfile::TempDir, Project) {
        let tmp = tempfile::tempdir().unwrap();
        let proj_dir = tmp.path().join("proj");
        let mut project = Project::new("test", &proj_dir, 12).unwrap();
        if ffmpeg_available() {
            for i in 0..count {
                let src = tmp.path().join(format!("src_{i:05}.{ext}"));
                let ok = Command::new("ffmpeg")
                    .args([
                        "-y",
                        "-f",
                        "lavfi",
                        "-i",
                        "color=c=red:s=64x64:d=0.1",
                        "-frames:v",
                        "1",
                        src.to_str().unwrap(),
                    ])
                    .status()
                    .unwrap()
                    .success();
                assert!(ok, "ffmpeg failed generating a test frame");
                project.import_frame(&src).unwrap();
            }
        } else {
            for i in 0..count {
                let path = project.frames_dir().join(format!("{i:05}.{ext}"));
                std::fs::write(&path, b"fake-bytes").unwrap();
                project.frames.push(path);
            }
        }
        (tmp, project)
    }

    #[test]
    fn image_sequence_copy_renames_all_frames() {
        let (tmp, project) = build_project("jpg", 3);
        let opts = ExportOptions {
            format: ExportFormat::Jpeg,
            range: None,
            fps: 0,
            ffmpeg: None,
            out_dir: None,
        };
        let report = export(&project, &opts).unwrap();
        let out_dir = tmp.path().join("proj").join("exports");
        assert_eq!(report.output, out_dir);
        assert_eq!(report.frames_written, 3);
        for (i, src) in project.frames.iter().enumerate() {
            let dest = out_dir.join(format!("frame_{i:05}.jpg"));
            assert!(dest.is_file(), "missing {}", dest.display());
            assert_eq!(std::fs::read(&dest).unwrap(), std::fs::read(src).unwrap());
        }
    }

    #[test]
    fn image_sequence_range_selects_subsequence() {
        let (_tmp, project) = build_project("jpg", 4);
        let out_dir = _tmp.path().join("custom-out");
        let opts = ExportOptions {
            format: ExportFormat::Jpeg,
            range: Some((1, 2)),
            fps: 0,
            ffmpeg: None,
            out_dir: Some(out_dir.clone()),
        };
        let report = export(&project, &opts).unwrap();
        assert_eq!(report.frames_written, 2);
        let mut names: Vec<String> = std::fs::read_dir(&out_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, vec!["frame_00001.jpg", "frame_00002.jpg"]);
        assert_eq!(
            std::fs::read(out_dir.join("frame_00001.jpg")).unwrap(),
            std::fs::read(&project.frames[1]).unwrap()
        );
    }

    #[test]
    fn image_sequence_transcodes_png_to_jpeg() {
        if !ffmpeg_available() {
            eprintln!("skipping transcode test: ffmpeg not on PATH");
            return;
        }
        let (_tmp, project) = build_project("png", 2);
        let out_dir = _tmp.path().join("jpg-out");
        let opts = ExportOptions {
            format: ExportFormat::Jpeg,
            range: None,
            fps: 0,
            ffmpeg: None,
            out_dir: Some(out_dir.clone()),
        };
        let report = export(&project, &opts).unwrap();
        assert_eq!(report.frames_written, 2);
        for i in 0..2 {
            let dest = out_dir.join(format!("frame_{i:05}.jpg"));
            let bytes = std::fs::read(&dest).unwrap();
            assert!(!bytes.is_empty());
            // JPEG magic: SOI marker.
            assert_eq!(&bytes[..2], &[0xff, 0xd8]);
        }
    }

    #[test]
    fn video_export_produces_nonempty_file() {
        if !ffmpeg_available() {
            eprintln!("skipping video export test: ffmpeg not on PATH");
            return;
        }
        let (_tmp, project) = build_project("jpg", 3);
        let out_dir = _tmp.path().join("vid-out");
        let opts = ExportOptions {
            format: ExportFormat::Mp4,
            range: None,
            fps: 0,
            ffmpeg: None,
            out_dir: Some(out_dir.clone()),
        };
        let report = export(&project, &opts).unwrap();
        assert_eq!(report.frames_written, 3);
        assert_eq!(report.output, out_dir.join("test.mp4"));
        let bytes = std::fs::read(&report.output).unwrap();
        assert!(!bytes.is_empty());
        // MP4/ISO-BMFF files start with an 'ftyp' box.
        assert_eq!(&bytes[4..8], b"ftyp");
    }

    #[test]
    fn video_export_partial_range_uses_contiguous_inputs() {
        if !ffmpeg_available() {
            eprintln!("skipping video partial-range test: ffmpeg not on PATH");
            return;
        }
        let (_tmp, project) = build_project("jpg", 4);
        let out_dir = _tmp.path().join("vid-partial");
        let opts = ExportOptions {
            format: ExportFormat::Mov,
            range: Some((2, 3)),
            fps: 5,
            ffmpeg: None,
            out_dir: Some(out_dir.clone()),
        };
        let report = export(&project, &opts).unwrap();
        assert_eq!(report.frames_written, 2);
        assert_eq!(report.output, out_dir.join("test.mov"));
        assert!(std::fs::metadata(&report.output).unwrap().len() > 0);
    }

    #[test]
    fn range_validation_errors() {
        let (_tmp, project) = build_project("jpg", 2);
        let base = ExportOptions {
            format: ExportFormat::Jpeg,
            range: None,
            fps: 0,
            ffmpeg: None,
            out_dir: None,
        };
        let mut opts = base.clone();
        opts.range = Some((1, 0));
        match export(&project, &opts) {
            Err(crate::Error::Export(_)) => {}
            other => panic!("expected Export error, got {other:?}"),
        }
        let mut opts = base;
        opts.range = Some((0, 5));
        match export(&project, &opts) {
            Err(crate::Error::IndexOutOfRange { index }) => assert_eq!(index, 5),
            other => panic!("expected IndexOutOfRange, got {other:?}"),
        }
    }
}