//! The graphical console of the desktop UI: the panels of the organ
//! definition, drawn with the sample set's own images and operated with the
//! mouse.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc;

use eframe::egui;
use rust_i18n::t;

use crate::console_graphics::{
    ConsoleGraphics, ImageRef, Panel, PanelButton, PanelElement, PanelRect, PanelState,
    PanelTarget, PanelText, load_rgba,
};
use crate::console_state::ConsoleAction;
use crate::gui_console::learn_toggle_item;
use crate::gui_theme::{Tone, pill};
use crate::midi_control::ConsoleTargetKind;
use crate::organ::ConsoleElement;

/// What the user did on the panels during one frame.
#[derive(Default)]
pub struct GraphicResponse {
    pub actions: Vec<ConsoleAction>,
    /// Keys pressed or released with the mouse: (manual, note, down).
    pub keys: Vec<(usize, u8, bool)>,
}

enum Slot {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

/// A texture is kept once per way of sampling it: repeated images need a
/// wrapping texture, which would bleed at the edges of all others.
type TextureKey = (ImageRef, bool);

type Decoded = (TextureKey, Option<egui::ColorImage>);

/// What the pointer is over.
#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Button(usize),
    Enclosure(usize),
    Key { manual: usize, note: u8 },
}

/// State of the graphical console between frames. One instance serves both
/// the main window and the separate console window.
pub struct GraphicalConsole {
    textures: HashMap<TextureKey, Slot>,
    decoded_tx: mpsc::Sender<Decoded>,
    decoded_rx: mpsc::Receiver<Decoded>,
    /// Panels whose images have all been requested.
    preloaded: HashSet<usize>,
    /// Panel shown; `None` until the first frame picks the default.
    panel: Option<usize>,
    /// Key held down with the mouse.
    held_key: Option<(usize, u8)>,
    /// Button held down with the mouse (shown engaged while held).
    pressed_button: Option<usize>,
    /// Enclosure being dragged.
    dragged_enclosure: Option<usize>,
    /// Button the context menu was opened on.
    menu_button: Option<usize>,
}

impl Default for GraphicalConsole {
    fn default() -> Self {
        let (decoded_tx, decoded_rx) = mpsc::channel();
        Self {
            textures: HashMap::new(),
            decoded_tx,
            decoded_rx,
            preloaded: HashSet::new(),
            panel: None,
            held_key: None,
            pressed_button: None,
            dragged_enclosure: None,
            menu_button: None,
        }
    }
}

impl GraphicalConsole {
    /// Starts decoding an image in the background unless it is known already.
    fn request(&mut self, ctx: &egui::Context, key: &TextureKey) {
        if self.textures.contains_key(key) {
            return;
        }
        self.textures.insert(key.clone(), Slot::Loading);
        let tx = self.decoded_tx.clone();
        let ctx = ctx.clone();
        let key = key.clone();
        let max_side = ctx.input(|i| i.max_texture_side) as u32;
        rayon::spawn(move || {
            let image = match load_rgba(&key.0, max_side) {
                Ok(rgba) => Some(egui::ColorImage::from_rgba_unmultiplied(
                    [rgba.width() as usize, rgba.height() as usize],
                    rgba.as_raw(),
                )),
                Err(e) => {
                    log::warn!("Could not load console image {:?}: {}", key.0.path, e);
                    None
                }
            };
            if tx.send((key, image)).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    /// Turns the images decoded since the last frame into textures.
    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok((key, image)) = self.decoded_rx.try_recv() {
            let slot = match image {
                Some(image) => {
                    let options = egui::TextureOptions {
                        magnification: egui::TextureFilter::Linear,
                        minification: egui::TextureFilter::Linear,
                        wrap_mode: if key.1 {
                            egui::TextureWrapMode::Repeat
                        } else {
                            egui::TextureWrapMode::ClampToEdge
                        },
                        mipmap_mode: Some(egui::TextureFilter::Linear),
                    };
                    let name = key.0.path.to_string_lossy().to_string();
                    Slot::Ready(ctx.load_texture(name, image, options))
                }
                None => Slot::Failed,
            };
            self.textures.insert(key, slot);
        }
    }

    fn texture(&mut self, ctx: &egui::Context, image: &ImageRef, tiled: bool) -> Option<&egui::TextureHandle> {
        let key = (image.clone(), tiled);
        self.request(ctx, &key);
        match self.textures.get(&key) {
            Some(Slot::Ready(texture)) => Some(texture),
            _ => None,
        }
    }

    fn is_loading(&self) -> bool {
        self.textures.values().any(|s| matches!(s, Slot::Loading))
    }

    /// Draws the panel tabs and the current panel into the available space.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        graphics: &ConsoleGraphics,
        state: &PanelState,
    ) -> GraphicResponse {
        let mut response = GraphicResponse::default();
        let ctx = ui.ctx().clone();
        self.receive(&ctx);

        let mut current = self
            .panel
            .unwrap_or(graphics.default_panel)
            .min(graphics.panels.len().saturating_sub(1));
        if graphics.panels.len() > 1 {
            egui::ScrollArea::horizontal()
                .id_salt("console_panel_tabs")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (index, panel) in graphics.panels.iter().enumerate() {
                            if pill(ui, &panel.name, index == current, Tone::Sounding).clicked() {
                                current = index;
                            }
                        }
                        if self.is_loading() {
                            ui.spinner();
                        }
                    });
                });
            ui.add_space(4.0);
        }
        if self.panel != Some(current) {
            // Nothing stays held on a panel that is no longer shown.
            self.release_pointer(&mut response);
            self.panel = Some(current);
        }
        if let Some(learning) = &state.learning {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new(learning.instruction())
                        .color(crate::gui_theme::current(ui).danger)
                        .strong(),
                );
                if ui.button(t!("console.learn_cancel")).clicked() {
                    response.actions.push(ConsoleAction::CancelLearn);
                }
            });
        }
        let Some(panel) = graphics.panels.get(current) else {
            return response;
        };
        if self.preloaded.insert(current) {
            // Both states of every control, so that the first click on one
            // does not have to wait for its image.
            for image in panel.images() {
                self.request(&ctx, &(image.clone(), false));
            }
        }
        self.show_panel(ui, panel, state, &mut response);
        response
    }

    fn release_pointer(&mut self, response: &mut GraphicResponse) {
        if let Some((manual, note)) = self.held_key.take() {
            response.keys.push((manual, note, false));
        }
        self.pressed_button = None;
        self.dragged_enclosure = None;
    }

    fn show_panel(
        &mut self,
        ui: &mut egui::Ui,
        panel: &Panel,
        state: &PanelState,
        out: &mut GraphicResponse,
    ) {
        let available = ui.available_size();
        let (area, response) = ui.allocate_exact_size(available, egui::Sense::click_and_drag());
        if panel.width <= 0 || panel.height <= 0 || area.width() < 1.0 || area.height() < 1.0 {
            return;
        }
        let scale = (area.width() / panel.width as f32).min(area.height() / panel.height as f32);
        let size = egui::vec2(panel.width as f32, panel.height as f32) * scale;
        let origin = area.center() - size / 2.0;
        let pixels_per_point = ui.ctx().pixels_per_point();
        // Edges are put on whole pixels so that neighbouring images join
        // without a seam.
        let snap = |v: f32| (v * pixels_per_point).round() / pixels_per_point;
        let to_screen = |r: PanelRect| {
            egui::Rect::from_min_max(
                egui::pos2(
                    snap(origin.x + r.x as f32 * scale),
                    snap(origin.y + r.y as f32 * scale),
                ),
                egui::pos2(
                    snap(origin.x + (r.x + r.w) as f32 * scale),
                    snap(origin.y + (r.y + r.h) as f32 * scale),
                ),
            )
        };
        let painter = ui.painter_at(egui::Rect::from_min_size(origin, size).intersect(area));
        let ctx = ui.ctx().clone();
        let full_uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));

        // --- Pointer ---
        let pointer = response
            .hover_pos()
            .or_else(|| response.interact_pointer_pos())
            .map(|pos| (pos - origin) / scale);
        let hit = pointer.and_then(|p| hit_test(panel, p.x, p.y));
        let (pressed, down, scroll) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.smooth_scroll_delta.y,
            )
        });
        if pressed && response.contains_pointer() {
            match hit {
                Some(Hit::Button(index)) => {
                    if let PanelElement::Button(button) = &panel.elements[index] {
                        push_button_actions(button, state, &mut out.actions);
                    }
                    self.pressed_button = Some(index);
                }
                Some(Hit::Enclosure(index)) => self.dragged_enclosure = Some(index),
                Some(Hit::Key { manual, note }) => {
                    self.held_key = Some((manual, note));
                    out.keys.push((manual, note, true));
                }
                None => {}
            }
        } else if !down {
            self.release_pointer(out);
        } else if let Some(held) = self.held_key {
            // Sliding over the keys plays them one after the other.
            let over = match hit {
                Some(Hit::Key { manual, note }) => Some((manual, note)),
                _ => None,
            };
            if let Some(next) = over.filter(|next| *next != held) {
                out.keys.push((held.0, held.1, false));
                out.keys.push((next.0, next.1, true));
                self.held_key = Some(next);
            }
        }
        if let (Some(index), Some(p)) = (self.dragged_enclosure, pointer) {
            if let Some(PanelElement::Enclosure(e)) = panel.elements.get(index) {
                if let Some(enclosure) = e.enclosure {
                    // A pedal opens upwards, a slider that is wider than high
                    // goes from left to right
                    let position = if e.hit.w > 2 * e.hit.h {
                        (p.x - e.hit.x as f32) / e.hit.w.max(1) as f32
                    } else {
                        1.0 - (p.y - e.hit.y as f32) / e.hit.h.max(1) as f32
                    };
                    let position = position.clamp(0.0, 1.0);
                    let current = state.enclosures.get(enclosure).copied().unwrap_or(-1.0);
                    if (position - current).abs() > 0.004 {
                        out.actions.push(ConsoleAction::SetEnclosure {
                            index: enclosure,
                            position,
                        });
                    }
                }
            }
        }
        if let (Some(Hit::Enclosure(index)), true) = (hit, scroll != 0.0) {
            if let Some(PanelElement::Enclosure(e)) = panel.elements.get(index) {
                if let Some(enclosure) = e.enclosure {
                    let position = state.enclosures.get(enclosure).copied().unwrap_or(1.0);
                    out.actions.push(ConsoleAction::SetEnclosure {
                        index: enclosure,
                        position: (position + scroll.signum() * 0.05).clamp(0.0, 1.0),
                    });
                }
            }
        }
        if response.secondary_clicked() {
            self.menu_button = match hit {
                Some(Hit::Button(index)) => Some(index),
                _ => None,
            };
        }
        let menu_button = self.menu_button.and_then(|index| match panel.elements.get(index) {
            Some(PanelElement::Button(button)) => Some(button),
            _ => None,
        });
        if let Some(button) = menu_button.filter(|b| learn_target(b).is_some()) {
            response.context_menu(|ui| learn_menu(ui, button, &mut out.actions));
        }
        let response = match hit {
            Some(Hit::Button(index)) => {
                let name = match &panel.elements[index] {
                    PanelElement::Button(button) => button.name.clone(),
                    _ => String::new(),
                };
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if name.is_empty() {
                    response
                } else {
                    response.on_hover_text_at_pointer(name)
                }
            }
            Some(_) => response.on_hover_cursor(egui::CursorIcon::PointingHand),
            None => response,
        };
        let _ = response;

        // --- Drawing ---
        painter.rect_filled(
            egui::Rect::from_min_size(origin, size),
            0.0,
            egui::Color32::from_rgb(24, 20, 18),
        );
        for (index, element) in panel.elements.iter().enumerate() {
            match element {
                PanelElement::Fill(fill) => {
                    let [r, g, b] = fill.color;
                    painter.rect_filled(to_screen(fill.rect), 0.0, egui::Color32::from_rgb(r, g, b));
                }
                PanelElement::Image(image) => {
                    let rect = to_screen(image.rect);
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    // Repeated only if the area is larger than the picture.
                    let probe = self.texture(&ctx, &image.image, false).map(|t| t.resolution());
                    let Some([w, h]) = probe else {
                        continue;
                    };
                    let tiled = image.rect.w > w as i32
                        || image.rect.h > h as i32
                        || image.tile_offset != (0, 0);
                    if let Some(texture) = self.texture(&ctx, &image.image, tiled) {
                        let (w, h) = (w as f32, h as f32);
                        let uv = if tiled {
                            let (ox, oy) = (image.tile_offset.0 as f32, image.tile_offset.1 as f32);
                            egui::Rect::from_min_max(
                                egui::pos2(ox / w, oy / h),
                                egui::pos2(
                                    (ox + image.rect.w as f32) / w,
                                    (oy + image.rect.h as f32) / h,
                                ),
                            )
                        } else {
                            full_uv
                        };
                        painter.image(texture.id(), rect, uv, egui::Color32::WHITE);
                    }
                }
                PanelElement::Button(button) => {
                    let rect = to_screen(button.rect);
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let on = state.button_on(&button.target) || self.pressed_button == Some(index);
                    let image = if on {
                        button.image_on.as_ref().or(button.image_off.as_ref())
                    } else {
                        button.image_off.as_ref().or(button.image_on.as_ref())
                    };
                    match image {
                        Some(image) => {
                            if let Some(texture) = self.texture(&ctx, image, false) {
                                painter.image(texture.id(), rect, full_uv, egui::Color32::WHITE);
                            }
                        }
                        None => draw_generic_button(&painter, rect, button.piston, on),
                    }
                    if let Some(text) = &button.text {
                        draw_text(&painter, text, to_screen(text.rect), scale);
                    }
                }
                PanelElement::Enclosure(enclosure) => {
                    let rect = to_screen(enclosure.rect);
                    let position = enclosure
                        .enclosure
                        .and_then(|i| state.enclosures.get(i).copied())
                        .unwrap_or(0.0)
                        .clamp(0.0, 1.0);
                    if enclosure.frames.is_empty() {
                        draw_generic_enclosure(&painter, rect, position);
                    } else {
                        let last = enclosure.frames.len() - 1;
                        let frame = (position * last as f32).round() as usize;
                        if let Some(texture) = self.texture(&ctx, &enclosure.frames[frame.min(last)], false)
                        {
                            painter.image(texture.id(), rect, full_uv, egui::Color32::WHITE);
                        }
                    }
                    if let Some(text) = &enclosure.text {
                        draw_text(&painter, text, to_screen(text.rect), scale);
                    }
                }
                PanelElement::Keyboard(keyboard) => {
                    let held = state.held.get(keyboard.manual);
                    let is_down = |note: u8| held.is_some_and(|h| h.contains(&note));
                    // Keys with images are shaped to fit each other and are
                    // drawn in their order; plain ones need the sharps on top.
                    let generic = keyboard.keys.iter().all(|k| k.image_off.is_none());
                    let passes: &[Option<bool>] = if generic {
                        &[Some(false), Some(true)]
                    } else {
                        &[None]
                    };
                    for pass in passes {
                        for key in &keyboard.keys {
                            if pass.is_some_and(|sharp| sharp != key.sharp) {
                                continue;
                            }
                            let rect = to_screen(key.rect);
                            let down = is_down(key.note);
                            let image = if down {
                                key.image_on.as_ref().or(key.image_off.as_ref())
                            } else {
                                key.image_off.as_ref().or(key.image_on.as_ref())
                            };
                            match image {
                                Some(image) => {
                                    if let Some(texture) = self.texture(&ctx, image, false) {
                                        painter.image(texture.id(), rect, full_uv, egui::Color32::WHITE);
                                    }
                                }
                                None => draw_generic_key(&painter, rect, key.sharp, down),
                            }
                        }
                    }
                }
                PanelElement::Label(label) => {
                    let rect = to_screen(label.rect);
                    if let Some(image) = &label.image {
                        if let Some(texture) = self.texture(&ctx, image, false) {
                            painter.image(texture.id(), rect, full_uv, egui::Color32::WHITE);
                        }
                    } else if label.plate {
                        painter.rect(
                            rect,
                            2.0,
                            egui::Color32::from_rgb(232, 222, 196),
                            egui::Stroke::new(1.0, egui::Color32::from_rgb(90, 70, 40)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if let Some(text) = &label.text {
                        draw_text(&painter, text, to_screen(text.rect), scale);
                    }
                }
            }
        }
    }
}

/// The topmost thing at a point of the panel that reacts to the mouse.
fn hit_test(panel: &Panel, x: f32, y: f32) -> Option<Hit> {
    for (index, element) in panel.elements.iter().enumerate().rev() {
        match element {
            PanelElement::Button(button) => {
                if matches!(button.target, PanelTarget::Fixed(_)) || !button.hit.contains(x, y) {
                    continue;
                }
                if button.hit_radius > 0 {
                    let r = button.hit_radius as f32;
                    let (dx, dy) = (button.hit.x as f32 + r - x, button.hit.y as f32 + r - y);
                    if dx * dx + dy * dy > r * r {
                        continue;
                    }
                }
                return Some(Hit::Button(index));
            }
            PanelElement::Enclosure(enclosure) => {
                if enclosure.enclosure.is_some() && enclosure.hit.contains(x, y) {
                    return Some(Hit::Enclosure(index));
                }
            }
            PanelElement::Keyboard(keyboard) => {
                // Sharps lie on top of the naturals. The sensitive areas of
                // some sets leave gaps between the keys, so a point that
                // misses them all still counts for the key drawn there.
                for exact in [true, false] {
                    for sharp in [true, false] {
                        let key = keyboard.keys.iter().find(|k| {
                            k.sharp == sharp
                                && if exact {
                                    k.hit.contains(x, y)
                                } else {
                                    k.rect.contains(x, y)
                                }
                        });
                        if let Some(key) = key {
                            return Some(Hit::Key {
                                manual: keyboard.manual,
                                note: key.note,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// The actions a click on a button stands for.
fn push_button_actions(button: &PanelButton, state: &PanelState, actions: &mut Vec<ConsoleAction>) {
    match &button.target {
        PanelTarget::Elements(elements) => {
            let on = !state.button_on(&button.target);
            for element in elements {
                match element {
                    ConsoleElement::Stop(index) => {
                        actions.push(ConsoleAction::SetStop { index: *index, on })
                    }
                    ConsoleElement::Coupler(index) => {
                        actions.push(ConsoleAction::SetCoupler { index: *index, on })
                    }
                    ConsoleElement::Tremulant(id) => {
                        if state.tremulants.contains(id) != on {
                            actions.push(ConsoleAction::ToggleTremulant { id: id.clone() });
                        }
                    }
                    ConsoleElement::Switch(index) => {
                        actions.push(ConsoleAction::SetSwitch { index: *index, on })
                    }
                }
            }
        }
        PanelTarget::Combination(index) => actions.push(ConsoleAction::Combination { index: *index }),
        PanelTarget::Set => actions.push(ConsoleAction::SetCapture {
            on: !state.capture_armed,
        }),
        PanelTarget::Cancel => actions.push(ConsoleAction::Cancel),
        PanelTarget::Fixed(_) => {}
    }
}

/// What a MIDI event can be bound to through this button.
fn learn_target(button: &PanelButton) -> Option<(ConsoleTargetKind, usize)> {
    match &button.target {
        PanelTarget::Elements(elements) => match elements.as_slice() {
            [ConsoleElement::Stop(index)] => Some((ConsoleTargetKind::Stop, *index)),
            [ConsoleElement::Coupler(index)] => Some((ConsoleTargetKind::Coupler, *index)),
            [ConsoleElement::Switch(index)] => Some((ConsoleTargetKind::Switch, *index)),
            _ => None,
        },
        PanelTarget::Combination(index) => Some((ConsoleTargetKind::Combination, *index)),
        _ => None,
    }
}

fn learn_menu(ui: &mut egui::Ui, button: &PanelButton, actions: &mut Vec<ConsoleAction>) {
    let Some((kind, index)) = learn_target(button) else {
        return;
    };
    if !button.name.is_empty() {
        ui.label(egui::RichText::new(&button.name).strong());
        ui.separator();
    }
    learn_toggle_item(ui, &kind, index, actions);
    let mut learn = |ui: &mut egui::Ui, label: String, enable: bool| {
        if ui.button(label).clicked() {
            actions.push(ConsoleAction::Learn {
                target: kind.clone(),
                index,
                enable,
            });
            ui.close();
        }
    };
    if kind != ConsoleTargetKind::Combination {
        learn(ui, t!("console.learn_on").to_string(), true);
        learn(ui, t!("console.learn_off").to_string(), false);
    }
    if ui.button(t!("console.learn_clear")).clicked() {
        actions.push(ConsoleAction::ClearBinding {
            target: kind.clone(),
            index,
        });
        ui.close();
    }
}

fn draw_text(painter: &egui::Painter, text: &PanelText, rect: egui::Rect, scale: f32) {
    let size = text.size * scale;
    if size < 4.0 {
        return; // too small to read, and costly to lay out
    }
    let [r, g, b] = text.color;
    let mut job = egui::text::LayoutJob::simple(
        text.text.clone(),
        egui::FontId::proportional(size),
        egui::Color32::from_rgb(r, g, b),
        (text.wrap as f32 * scale).max(size),
    );
    job.halign = egui::Align::Center;
    let galley = painter.layout_job(job);
    let top = rect.center().y - galley.size().y / 2.0;
    painter.galley(egui::pos2(rect.center().x, top), galley, egui::Color32::WHITE);
}

/// A drawstop knob or a piston for definitions that rely on built-in artwork.
fn draw_generic_button(painter: &egui::Painter, rect: egui::Rect, piston: bool, on: bool) {
    let radius = rect.width().min(rect.height()) / 2.0;
    let center = rect.center();
    let rim = egui::Color32::from_rgb(60, 40, 24);
    let face = match (piston, on) {
        (_, true) => egui::Color32::from_rgb(255, 236, 170),
        (true, false) => egui::Color32::from_rgb(214, 208, 196),
        (false, false) => egui::Color32::from_rgb(238, 232, 214),
    };
    painter.circle_filled(center + egui::vec2(0.0, radius * 0.06), radius, egui::Color32::from_black_alpha(90));
    painter.circle_filled(center, radius * 0.96, rim);
    painter.circle_filled(center, radius * 0.84, face);
    if on {
        painter.circle_stroke(
            center,
            radius * 0.9,
            egui::Stroke::new((radius * 0.1).max(1.0), egui::Color32::from_rgb(230, 150, 40)),
        );
    }
}

fn draw_generic_key(painter: &egui::Painter, rect: egui::Rect, sharp: bool, down: bool) {
    let color = match (sharp, down) {
        (_, true) => egui::Color32::from_rgb(230, 150, 40),
        (true, false) => egui::Color32::from_rgb(28, 24, 22),
        (false, false) => egui::Color32::from_rgb(240, 236, 224),
    };
    painter.rect(
        rect,
        1.0,
        color,
        egui::Stroke::new(1.0, egui::Color32::from_rgb(50, 40, 34)),
        egui::StrokeKind::Inside,
    );
}

fn draw_generic_enclosure(painter: &egui::Painter, rect: egui::Rect, position: f32) {
    painter.rect(
        rect,
        3.0,
        egui::Color32::from_rgb(40, 36, 34),
        egui::Stroke::new(1.0, egui::Color32::from_rgb(120, 110, 100)),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(rect.width() * 0.18);
    let level = egui::Rect::from_min_max(
        egui::pos2(inner.min.x, inner.max.y - inner.height() * position),
        inner.max,
    );
    painter.rect_filled(level, 2.0, egui::Color32::from_rgb(200, 150, 70));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console_graphics::{PanelEnclosure, PanelKey, PanelKeyboard};

    fn button(x: i32, target: PanelTarget) -> PanelElement {
        let rect = PanelRect::new(x, 0, 20, 20);
        PanelElement::Button(PanelButton {
            name: "b".to_string(),
            rect,
            image_on: None,
            image_off: None,
            piston: false,
            hit: rect,
            hit_radius: 0,
            target,
            text: None,
        })
    }

    fn key(note: u8, rect: PanelRect) -> PanelKey {
        PanelKey {
            note,
            rect,
            hit: rect,
            sharp: matches!(note % 12, 1 | 3 | 6 | 8 | 10),
            image_on: None,
            image_off: None,
        }
    }

    fn panel() -> Panel {
        let pedal = PanelRect::new(0, 100, 20, 40);
        Panel {
            name: "p".to_string(),
            width: 200,
            height: 200,
            elements: vec![
                button(0, PanelTarget::Elements(vec![ConsoleElement::Stop(3)])),
                button(10, PanelTarget::Fixed(true)),
                button(100, PanelTarget::Combination(1)),
                PanelElement::Enclosure(PanelEnclosure {
                    name: "e".to_string(),
                    rect: pedal,
                    frames: Vec::new(),
                    hit: pedal,
                    enclosure: Some(0),
                    text: None,
                }),
                PanelElement::Keyboard(PanelKeyboard {
                    manual: 1,
                    keys: vec![
                        key(60, PanelRect::new(50, 150, 10, 30)),
                        key(61, PanelRect::new(56, 150, 8, 18)),
                        key(62, PanelRect::new(60, 150, 10, 30)),
                    ],
                }),
            ],
        }
    }

    #[test]
    fn the_topmost_operable_element_is_hit() {
        let panel = panel();
        // The fixed button on top does not take the click from the stop.
        assert!(matches!(hit_test(&panel, 15.0, 5.0), Some(Hit::Button(0))));
        assert!(matches!(hit_test(&panel, 105.0, 5.0), Some(Hit::Button(2))));
        assert!(matches!(hit_test(&panel, 5.0, 120.0), Some(Hit::Enclosure(3))));
        assert!(hit_test(&panel, 190.0, 190.0).is_none());
        // A sharp wins over the naturals it overlaps.
        assert!(matches!(hit_test(&panel, 58.0, 155.0), Some(Hit::Key { manual: 1, note: 61 })));
        assert!(matches!(hit_test(&panel, 58.0, 175.0), Some(Hit::Key { manual: 1, note: 60 })));
        assert!(matches!(hit_test(&panel, 66.0, 155.0), Some(Hit::Key { manual: 1, note: 62 })));
    }

    #[test]
    fn gaps_between_sensitive_areas_belong_to_the_key_drawn_there() {
        let mut panel = panel();
        if let PanelElement::Keyboard(keyboard) = &mut panel.elements[4] {
            for key in &mut keyboard.keys {
                key.hit.w -= 2;
            }
        }
        // x = 69 is on the D key but right of its sensitive area.
        assert!(matches!(hit_test(&panel, 69.0, 175.0), Some(Hit::Key { manual: 1, note: 62 })));
        // Where the sharp's sensitive area ends, the natural's still counts.
        assert!(matches!(hit_test(&panel, 59.0, 175.0), Some(Hit::Key { manual: 1, note: 60 })));
    }

    #[test]
    fn a_round_hit_area_leaves_out_the_corners() {
        let mut panel = panel();
        if let PanelElement::Button(b) = &mut panel.elements[2] {
            b.hit_radius = 10;
        }
        assert!(hit_test(&panel, 101.0, 1.0).is_none());
        assert!(matches!(hit_test(&panel, 110.0, 10.0), Some(Hit::Button(2))));
    }

    #[test]
    fn clicks_become_console_actions() {
        let panel = panel();
        let mut state = PanelState::default();
        let PanelElement::Button(stop) = &panel.elements[0] else {
            unreachable!()
        };
        let mut actions = Vec::new();
        push_button_actions(stop, &state, &mut actions);
        assert_eq!(actions, vec![ConsoleAction::SetStop { index: 3, on: true }]);
        state.stops.insert(3);
        assert!(state.button_on(&stop.target));
        actions.clear();
        push_button_actions(stop, &state, &mut actions);
        assert_eq!(actions, vec![ConsoleAction::SetStop { index: 3, on: false }]);

        // Several elements behind one switch move together.
        let group = PanelTarget::Elements(vec![
            ConsoleElement::Stop(3),
            ConsoleElement::Tremulant("1".to_string()),
        ]);
        assert!(!state.button_on(&group));
        let PanelElement::Button(both) = button(0, group) else {
            unreachable!()
        };
        actions.clear();
        push_button_actions(&both, &state, &mut actions);
        assert_eq!(
            actions,
            vec![
                ConsoleAction::SetStop { index: 3, on: true },
                ConsoleAction::ToggleTremulant { id: "1".to_string() },
            ]
        );
        assert_eq!(learn_target(&both), None);
        assert_eq!(learn_target(stop), Some((ConsoleTargetKind::Stop, 3)));
    }
}
