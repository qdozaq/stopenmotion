//! The dialog that explains how to connect each kind of camera.

use super::dialogs::done;
use super::theme::{ACCENT, LIVE, WEAK};
use super::{Actions, camera_line};
use crate::action::Action;
use crate::engine::Engine;
use eframe::egui::{self, Button, Color32, Key, Rect, RichText, Sense, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use qrcode::{EcLevel, QrCode};
use stopenmotion_camera::{CameraInfo, Invitation, Kind, dslr_missing, network_camera};

/// The same for every page, so that the dialog does not jump.
const HEIGHT: f32 = 272.0;
const QR: f32 = 190.0;

const UNBLOCK: &str = if cfg!(target_os = "macos") {
    "In System Settings › Network › Firewall › Options, set stopenmotion to “Allow incoming connections”, or add it \
     with +. If a company manages this Mac, it may have to do that.\n\n\
     An iPhone with the same Apple Account as this Mac needs none of this: lock it and keep it nearby, and it is in \
     the camera menu by itself (Continuity Camera)."
} else {
    "Allow incoming connections for stopenmotion in the settings of the firewall."
};

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Phone,
    Dslr,
    Network,
    Other,
}

#[derive(Default)]
pub struct Connect {
    page: Page,
    address: String,
    /// Why the address was not taken.
    problem: Option<String>,
    qr: Option<(String, QrCode)>,
}

impl Connect {
    /// Returns true to close.
    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) -> bool {
        ui.heading("Connect a camera");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (page, name) in
                [(Page::Phone, "Phone"), (Page::Dslr, "DSLR"), (Page::Network, "Network"), (Page::Other, "USB and HDMI")]
            {
                if ui.add(Button::selectable(self.page == page, name).min_size(vec2(84.0, 28.0))).clicked() {
                    self.page = page;
                }
            }
        });
        ui.add_space(6.0);
        let size = vec2(ui.available_width(), HEIGHT);
        ui.allocate_ui(size, |ui| {
            ui.set_min_size(size);
            match self.page {
                Page::Phone => self.phone(ui, engine, out),
                Page::Dslr => dslr(ui, engine, out),
                Page::Network => self.network(ui, engine, out),
                Page::Other => other(ui, engine, out),
            }
        });
        done(ui)
    }

    fn phone(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let Some(invitation) = engine.invitation() else {
            ui.label("Use any iPhone or Android phone as the camera. There is no app to install: the phone opens a page.");
            ui.weak(
                "The phone must be on the same Wi-Fi as this computer. Pictures go straight from the phone to \
                 this computer.",
            );
            ui.add_space(8.0);
            let button = Button::new(format!("{}  Show the code to scan", icon::QR_CODE)).min_size(vec2(0.0, 30.0));
            if ui.add(button).accessible_name("Show the code to scan").clicked() {
                out.push(Action::InvitePhones { on: true });
            }
            ui.add_space(12.0);
            ui.strong("iPhone with the same Apple Account as this Mac?");
            ui.weak(
                "It is in the camera menu by itself while it is nearby and locked, or plugged in. That is \
                 Apple's Continuity Camera, and there is nothing to set up.",
            );
            return;
        };
        match invitation {
            Invitation::Starting => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Getting an address for the phone…");
                });
            }
            Invitation::Failed(why) => {
                ui.colored_label(LIVE, why);
                if ui.button("Try again").clicked() {
                    out.extend([Action::InvitePhones { on: false }, Action::InvitePhones { on: true }]);
                }
            }
            Invitation::Ready { url, warns, note, blocked } => {
                let connected: Vec<_> = engine.cameras.iter().filter(|c| c.kind == Kind::Phone).collect();
                ui.horizontal_top(|ui| {
                    self.paint_qr(ui, &url);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        if blocked {
                            // The steps lead nowhere.
                            ui.colored_label(LIVE, format!("{}  Phones cannot load the page: the firewall of this computer, or another security program, cuts them off.", icon::WARNING));
                            ui.label(UNBLOCK);
                            return;
                        }
                        ui.label("1.  Scan this with the phone's camera app, and open the link.");
                        if warns {
                            ui.label("2.  The phone warns about the page, because it comes from this computer and not from the internet. Go on:");
                            ui.weak("iPhone: Show Details, visit this website. Android: Advanced, Proceed.");
                            ui.label("3.  Tap Start and allow the camera.");
                        } else {
                            ui.label("2.  Tap Start and allow the camera.");
                        }
                        ui.weak("Keep the phone on the same Wi-Fi, with the page open. Orientation follows the phone. If this computer asks whether stopenmotion may accept connections or use the local network, allow it.");
                        for phone in &connected {
                            ui.colored_label(ACCENT, format!("{}  {}", icon::CHECK_CIRCLE, phone.name));
                        }
                    });
                });
                if blocked {
                    ui.weak("This message goes away once phones can connect.");
                } else if let Some(note) = note {
                    ui.weak(note);
                } else if warns {
                    ui.weak("The warning is expected, and only about this page.")
                        .on_hover_text("With the free program cloudflared on this computer there is none. In Terminal: brew install cloudflared");
                }
                if ui.button("Stop waiting for phones").on_hover_text("Also disconnects the ones there are").clicked() {
                    out.push(Action::InvitePhones { on: false });
                }
            }
        }
    }

    fn paint_qr(&mut self, ui: &mut Ui, url: &str) {
        if self.qr.as_ref().is_none_or(|(of, _)| of != url) {
            self.qr = QrCode::with_error_correction_level(url, EcLevel::M).ok().map(|qr| (url.to_owned(), qr));
        }
        let (response, painter) = ui.allocate_painter(vec2(QR, QR), Sense::hover());
        let area = response.rect;
        response.accessible_name("Code to scan");
        let Some((_, qr)) = &self.qr else { return };
        painter.rect_filled(area, 6.0, Color32::WHITE);
        // Four modules of white around it, as scanners expect.
        let n = qr.width();
        let module = QR / (n + 8) as f32;
        let corner = |i: usize| (i as f32 + 4.0) * module;
        for (i, _) in qr.to_colors().iter().enumerate().filter(|(_, c)| **c == qrcode::Color::Dark) {
            let (x, y) = (i % n, i / n);
            let from = area.min + vec2(corner(x), corner(y));
            // Slightly over the edge, or fine white lines show between them.
            let to = pos2(from.x + module + 0.3, from.y + module + 0.3);
            painter.rect_filled(Rect::from_min_max(from, to), 0.0, Color32::BLACK);
        }
    }

    fn network(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        ui.label("Cameras and apps that send video over the network: IP cameras, GoPros, OBS, or an app such as IP Webcam.");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.address)
                .hint_text("rtsp://192.168.1.50/stream")
                .desired_width(ui.available_width() - 74.0);
            let field = ui.add(field).accessible_name("Address");
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let go = ui.add_enabled(!self.address.trim().is_empty(), Button::new("Add").min_size(vec2(60.0, 24.0)));
            if field.changed() {
                self.problem = None;
            }
            if go.clicked() || (entered && !self.address.trim().is_empty()) {
                match network_camera(&self.address) {
                    Ok(_) => out.push(Action::AddNetworkCamera { address: std::mem::take(&mut self.address) }),
                    Err(why) => self.problem = Some(why),
                }
            }
        });
        match &self.problem {
            Some(problem) => ui.colored_label(LIVE, problem),
            None => ui.weak("Starts with rtsp, http, rtmp, srt or udp. The camera's app or manual says what it is."),
        };
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(130.0).auto_shrink([false, true]).show(ui, |ui| {
            for camera in engine.cameras.iter().filter(|c| c.kind == Kind::Network) {
                ui.horizontal(|ui| {
                    let bin = Button::new(icon::TRASH).frame(false);
                    if ui.add(bin).accessible_name(format!("Forget {}", camera.name)).clicked() {
                        out.push(Action::RemoveNetworkCamera { address: camera.id.clone() });
                    }
                    choose(ui, engine, camera, out);
                });
            }
        });
    }
}

fn dslr(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    ui.label("Live view and full-resolution capture over USB.");
    if dslr_missing().is_some() {
        ui.add_space(6.0);
        ui.label("It needs the free program libgphoto2, once. Open the program Terminal, paste this line and press Return:");
        let command = "brew install libgphoto2";
        ui.horizontal(|ui| {
            ui.label(RichText::new(command).monospace().size(14.0));
            if ui.button(format!("{}  Copy", icon::COPY)).accessible_name("Copy the command").clicked() {
                ui.ctx().copy_text(command.to_owned());
            }
        });
        ui.weak("If Terminal does not know brew, install Homebrew from brew.sh first. Then come back here; what to do with the camera is shown next.");
        return;
    }
    ui.add_space(4.0);
    for step in [
        "1.  Connect it with a USB cable that carries data, and turn it on.",
        "2.  Set the dial to M and the lens to manual focus, for consistent exposure and focus.",
        "3.  Set the picture quality to JPEG, or RAW and JPEG.",
        "4.  Sony: set USB connection to PC Remote. Canon: turn Wi-Fi off. All: turn automatic power-off off.",
    ] {
        ui.label(step);
    }
    ui.weak(
        "Take the pictures here, not with the camera's own button: those are not kept. While it is connected \
         here, other programs such as Photos cannot use it.",
    );
    ui.add_space(4.0);
    found(ui, engine, &[Kind::Dslr], "Looking for cameras…", out);
}

fn other(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    ui.label("These appear in the camera menu by themselves, a few seconds after you connect them:");
    for (what, how) in [
        ("Webcams", "any that work with a Mac."),
        ("HDMI capture boxes", "for any camera with an HDMI output, also ones that are not in the DSLR list."),
        ("Android phones, by cable", "Android 14 or newer: plug it in, tap the USB notification, choose Webcam."),
        ("Virtual cameras", "OBS, or a camera maker's webcam program."),
    ] {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.strong(format!("{what}:"));
            ui.label(RichText::new(how).color(WEAK));
        });
    }
    ui.add_space(4.0);
    found(ui, engine, &[Kind::Webcam, Kind::Continuity], "None found yet", out);
}

fn found(ui: &mut Ui, engine: &Engine, kinds: &[Kind], none: &str, out: &mut Actions) {
    let mut cameras = engine.cameras.iter().filter(|c| kinds.contains(&c.kind)).peekable();
    if cameras.peek().is_none() {
        ui.weak(none);
    }
    egui::ScrollArea::vertical().max_height(90.0).auto_shrink([false, true]).show(ui, |ui| {
        for camera in cameras {
            choose(ui, engine, camera, out);
        }
    });
}

fn choose(ui: &mut Ui, engine: &Engine, camera: &CameraInfo, out: &mut Actions) {
    let chosen = engine.camera() == Some(&camera.id);
    let (text, free) = camera_line(engine, camera);
    if ui.add_enabled(free, Button::selectable(chosen, text).truncate()).accessible_name(&camera.name).clicked() && !chosen {
        out.push(Action::SelectCamera { id: Some(camera.id.clone()) });
    }
}
