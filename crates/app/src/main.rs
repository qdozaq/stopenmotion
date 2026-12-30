// Windows would open a console window with it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui;
use std::path::PathBuf;
use std::process::ExitCode;
use stopenmotion::control::{self, Control};
use stopenmotion::engine::{Options, updating};
use stopenmotion::headless;
use stopenmotion::settings::{Places, Settings};
use stopenmotion::ui::App;

const HELP: &str = "\
stopenmotion - stop motion animation

Usage: stopenmotion [OPTIONS] [PROJECT FOLDER]
       stopenmotion COMMAND ...    controls the app that runs; see stopenmotion help

  --camera ID        use this camera; \"sim\" = simulated, \"none\" = off
  --data-dir DIR     keep settings, logs and new projects in DIR instead of the usual places
  --control PORT     let scripts drive the app at http://127.0.0.1:PORT (0 = any free port)
  --headless         run without a window; uses the simulated camera and a temporary data
                     folder unless told otherwise
  --size WxH         window size in points (default 1440x900)
  --at X,Y           where on the screen the window goes, in points
  --background       do not come to the front (macOS)
  --scale N          pixels per point in --headless (default 1)
  -h, --help
  -V, --version
";

#[derive(Default)]
struct Args {
    project: Option<PathBuf>,
    camera: Option<String>,
    data_dir: Option<PathBuf>,
    control: Option<u16>,
    headless: bool,
    at: Option<[f32; 2]>,
    background: bool,
    config: headless::Config,
}

fn parse(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Args, String> {
    let mut out = Args::default();
    let mut args = args;
    while let Some(arg) = args.next() {
        let name = arg.to_string_lossy().into_owned();
        let mut value = || args.next().ok_or(format!("{name} needs a value"));
        let mut text = || value().map(|v| v.to_string_lossy().into_owned());
        match name.as_str() {
            "--camera" => out.camera = Some(text()?),
            "--data-dir" => out.data_dir = Some(std::path::absolute(value()?).map_err(|e| e.to_string())?),
            "--control" => out.control = Some(text()?.parse().map_err(|_| "--control needs a port number")?),
            "--headless" => out.headless = true,
            "--size" => {
                let text = text()?;
                let (w, h) = text.split_once('x').ok_or("--size looks like 1440x900")?;
                let side = |s: &str| s.parse::<f32>().ok().filter(|v| (200.0..=8000.0).contains(v));
                out.config.size = side(w).zip(side(h)).map(<[f32; 2]>::from).ok_or("--size looks like 1440x900")?;
            }
            "--at" => {
                let text = text()?;
                let side = |s: &str| s.trim().parse::<f32>().ok().filter(|v| v.abs() < 100_000.0);
                let at = text.split_once(',').and_then(|(x, y)| Some([side(x)?, side(y)?]));
                out.at = Some(at.ok_or("--at looks like 100,60")?);
            }
            "--background" => out.background = true,
            "--scale" => {
                let scale = text()?.parse().ok().filter(|v| (0.5..=4.0).contains(v));
                out.config.scale = scale.ok_or("--scale needs a number from 0.5 to 4")?;
            }
            _ if name.starts_with('-') => return Err(format!("Unknown option {name}. See --help.")),
            _ => out.project = Some(std::path::absolute(&arg).map_err(|e| e.to_string())?),
        }
    }
    Ok(out)
}

/// Lets a program without a console window write to the console it was started from.
#[cfg(windows)]
fn speak() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // Fails if there is none, and then nobody reads it.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn main() -> ExitCode {
    #[cfg(windows)]
    speak();
    if let Some(code) = stopenmotion::agent::cli::run(std::env::args_os().skip(1)) {
        return code;
    }
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("-h" | "--help") => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("stopenmotion {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
    }
    let ended = parse(std::env::args_os().skip(1)).and_then(|args| {
        let (project, headless) = (args.project.clone(), args.headless);
        run(args)?;
        // With the options it had. The project may be another one by now.
        let options = std::env::args_os().skip(1).filter(|a| project.is_none() || std::path::absolute(a).ok() != project);
        updating::start_again(options.collect(), headless)
    });
    match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    let temporary = (args.headless && args.data_dir.is_none())
        .then(|| std::env::temp_dir().join(format!("stopenmotion-{}", std::process::id())));
    let places = args.data_dir.as_ref().or(temporary.as_ref()).map_or_else(Places::standard, |d| Places::inside(d));
    let camera = args.camera.or(args.headless.then(|| "sim".into()));
    // One in a temporary folder is found with the others.
    let folder = control::socket_dir(&if args.data_dir.is_some() { places.data.clone() } else { Places::standard().data });
    let agents = Settings::load(&places.data).agents;
    let options = Options { places, camera, open: args.project, silent: args.headless };
    let (port, headless) = (args.control, args.headless);
    let start = move |ctx: &egui::Context| -> Result<App, String> {
        let (control, address) = Control::start(port, Some(&folder), agents, ctx)?;
        if let Some(address) = address {
            println!("control API at http://{address}");
        }
        Ok(App::new(ctx, options, Some(control), headless))
    };

    if headless {
        let ctx = egui::Context::default();
        let app = start(&ctx)?;
        headless::run(args.config, ctx, app);
        if let Some(dir) = temporary {
            let _ = std::fs::remove_dir_all(dir);
        }
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(args.config.size)
        .with_min_inner_size([900.0, 560.0])
        .with_title("stopenmotion")
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).map_err(|e| e.to_string())?)
        .with_drag_and_drop(true);
    if let Some(at) = args.at {
        viewport = viewport.with_position(at);
    }
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    if args.background {
        options.viewport = options.viewport.with_active(false);
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            options.event_loop_builder = Some(Box::new(|builder| {
                builder.with_activate_ignoring_other_apps(false);
            }));
        }
    }
    eframe::run_native("stopenmotion", options, Box::new(|cc| Ok(Box::new(start(&cc.egui_ctx)?))))
        .map_err(|e| e.to_string())
}
