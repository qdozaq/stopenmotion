//! Runs the real interface without a window, drawing only when a screenshot is asked for.

use crate::ui::App;
use eframe::egui::{self, Context, Rect, ViewportCommand, ViewportId, vec2};
use egui_kittest::{LazyRenderer, TestRenderer};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub struct Config {
    /// In points.
    pub size: [f32; 2],
    /// Pixels per point.
    pub scale: f32,
}

/// Runs until the app asks to close.
pub fn run(config: Config, ctx: Context, mut app: App) {
    // When the next frame is due.
    let due = Arc::new((Mutex::new(Some(Instant::now())), Condvar::new()));
    let signal = due.clone();
    ctx.set_request_repaint_callback(move |info| {
        let at = Instant::now().checked_add(info.delay);
        let mut due = signal.0.lock().unwrap();
        *due = match (*due, at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        signal.1.notify_all();
    });

    let mut renderer = LazyRenderer::default();
    let began = Instant::now();
    loop {
        {
            let mut next = due.0.lock().unwrap();
            loop {
                // Look in now and then anyway: autosave and notices go by the clock.
                let wait = next.map_or(Duration::from_millis(250), |at| at.saturating_duration_since(Instant::now()));
                if wait.is_zero() {
                    break;
                }
                let (guard, timeout) = due.1.wait_timeout(next, wait.min(Duration::from_millis(250))).unwrap();
                next = guard;
                if timeout.timed_out() {
                    break;
                }
            }
            *next = None;
        }
        // Like a 120 Hz screen; without this a busy app would spin.
        std::thread::sleep(Duration::from_millis(8));

        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Default::default(), egui::Vec2::from(config.size) / ctx.zoom_factor())),
            max_texture_side: Some(8192),
            time: Some(began.elapsed().as_secs_f64()),
            ..Default::default()
        };
        if let Some(viewport) = input.viewports.get_mut(&ViewportId::ROOT) {
            viewport.native_pixels_per_point = Some(config.scale);
            viewport.inner_rect = input.screen_rect;
        }
        app.feed(&mut input);
        app.logic(&ctx);
        let mut output = ctx.run_ui(input, |ui| app.show(ui));
        app.see(&output);
        renderer.handle_delta(&mut output.textures_delta);

        let commands: Vec<ViewportCommand> =
            output.viewport_output.values().flat_map(|v| v.commands.iter().cloned()).collect();
        for command in commands {
            match command {
                ViewportCommand::Close => return,
                ViewportCommand::Screenshot(callback) => match renderer.render(&ctx, &output) {
                    Ok(image) => {
                        let size = [image.width() as usize, image.height() as usize];
                        callback.complete(Arc::new(egui::ColorImage::from_rgba_premultiplied(size, &image)));
                    }
                    Err(e) => eprintln!("screenshot failed: {e}"),
                },
                _ => {}
            }
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let size = vec2(1440.0, 900.0);
        Config { size: size.into(), scale: 1.0 }
    }
}
