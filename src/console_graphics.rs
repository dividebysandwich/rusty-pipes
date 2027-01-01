//! The graphical console of an organ: the panels of its definition, with
//! every element already placed in panel pixels.
//!
//! The GrandOrgue and Hauptwerk loaders fill this model; the desktop UI only
//! has to draw it and to turn clicks into console actions. Nothing here
//! depends on the UI toolkit.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::console_state::LearnView;
use crate::organ::ConsoleElement;

/// A rectangle in panel pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PanelRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl PanelRect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x as f32
            && y >= self.y as f32
            && x < (self.x + self.w) as f32
            && y < (self.y + self.h) as f32
    }

    pub fn moved(&self, dx: i32, dy: i32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w, self.h)
    }
}

/// An image file of the sample set, with an optional mask whose white
/// pixels are transparent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImageRef {
    pub path: PathBuf,
    pub mask: Option<PathBuf>,
}

/// Text drawn on an element.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelText {
    pub text: String,
    pub rect: PanelRect,
    pub color: [u8; 3],
    /// Font height in panel pixels.
    pub size: f32,
    /// Width at which the text is wrapped.
    pub wrap: i32,
}

/// What a button of a panel operates.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelTarget {
    /// Stops, couplers and tremulants switched together.
    Elements(Vec<ConsoleElement>),
    /// Index into `Organ::combinations`.
    Combination(usize),
    /// Arms capture ("Set").
    Set,
    /// General cancel.
    Cancel,
    /// Shown in a fixed state; cannot be operated.
    Fixed(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelButton {
    pub name: String,
    pub rect: PanelRect,
    /// Without images a generic drawstop or piston is drawn.
    pub image_on: Option<ImageRef>,
    pub image_off: Option<ImageRef>,
    pub piston: bool,
    /// Area that reacts to the mouse.
    pub hit: PanelRect,
    /// When not zero, only the circle of this radius at the top left of
    /// `hit` reacts.
    pub hit_radius: i32,
    pub target: PanelTarget,
    pub text: Option<PanelText>,
}

/// A picture, repeated to fill `rect` when that is larger than the image.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelImage {
    pub rect: PanelRect,
    pub image: ImageRef,
    /// Pixel of the image shown at the top left of `rect`.
    pub tile_offset: (i32, i32),
}

/// An area in a plain colour, used where the definition asks for one of
/// the textures built into the original software.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelFill {
    pub rect: PanelRect,
    pub color: [u8; 3],
}

/// A swell pedal (or another continuous control).
#[derive(Debug, Clone, PartialEq)]
pub struct PanelEnclosure {
    pub name: String,
    pub rect: PanelRect,
    /// Images from closed to open; a generic pedal is drawn when empty.
    pub frames: Vec<ImageRef>,
    pub hit: PanelRect,
    /// Index into `Organ::enclosures`; `None` for controls that are shown only.
    pub enclosure: Option<usize>,
    pub text: Option<PanelText>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelKey {
    pub note: u8,
    pub rect: PanelRect,
    pub hit: PanelRect,
    pub sharp: bool,
    pub image_on: Option<ImageRef>,
    pub image_off: Option<ImageRef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelKeyboard {
    /// Index into `Organ::manuals`.
    pub manual: usize,
    /// Keys in drawing order; sharps follow the natural they overlap.
    pub keys: Vec<PanelKey>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelLabel {
    pub rect: PanelRect,
    pub image: Option<ImageRef>,
    /// Draw a generic plate behind the text when there is no image.
    pub plate: bool,
    pub text: Option<PanelText>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PanelElement {
    Fill(PanelFill),
    Image(PanelImage),
    Button(PanelButton),
    Enclosure(PanelEnclosure),
    Keyboard(PanelKeyboard),
    Label(PanelLabel),
}

/// One page of the console.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Panel {
    pub name: String,
    pub width: i32,
    pub height: i32,
    /// In drawing order: later elements cover earlier ones.
    pub elements: Vec<PanelElement>,
}

impl Panel {
    /// Every image the panel can show.
    pub fn images(&self) -> Vec<&ImageRef> {
        let mut out: Vec<&ImageRef> = Vec::new();
        for element in &self.elements {
            match element {
                PanelElement::Fill(_) => {}
                PanelElement::Image(i) => out.push(&i.image),
                PanelElement::Button(b) => {
                    out.extend(b.image_on.iter());
                    out.extend(b.image_off.iter());
                }
                PanelElement::Enclosure(e) => out.extend(e.frames.iter()),
                PanelElement::Keyboard(k) => {
                    for key in &k.keys {
                        out.extend(key.image_on.iter());
                        out.extend(key.image_off.iter());
                    }
                }
                PanelElement::Label(l) => out.extend(l.image.iter()),
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ConsoleGraphics {
    pub panels: Vec<Panel>,
    /// The panel shown first.
    pub default_panel: usize,
}

impl ConsoleGraphics {
    /// Every image of all panels, once each. Positions in this list are the
    /// image numbers of [`ConsoleGraphics::to_json`].
    pub fn image_table(&self) -> Vec<&ImageRef> {
        let mut seen: HashMap<&ImageRef, ()> = HashMap::new();
        let mut table = Vec::new();
        for image in self.panels.iter().flat_map(|p| p.images()) {
            if seen.insert(image, ()).is_none() {
                table.push(image);
            }
        }
        table
    }

    /// The panels for clients that draw them elsewhere (the web UI). Images
    /// are given as numbers into [`ConsoleGraphics::image_table`], so that no
    /// file path leaves the machine.
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::{Value, json};
        let numbers: HashMap<&ImageRef, usize> = self
            .image_table()
            .into_iter()
            .enumerate()
            .map(|(number, image)| (image, number))
            .collect();
        let rect = |r: &PanelRect| json!([r.x, r.y, r.w, r.h]);
        let image = |i: &ImageRef| json!(numbers[i]);
        let optional = |i: &Option<ImageRef>| i.as_ref().map(&image).unwrap_or(Value::Null);
        let text = |t: &Option<PanelText>| match t {
            Some(t) => json!({
                "text": t.text,
                "rect": rect(&t.rect),
                "color": t.color,
                "size": t.size,
                "wrap": t.wrap,
            }),
            None => Value::Null,
        };
        let target = |t: &PanelTarget| match t {
            PanelTarget::Elements(elements) => json!({
                "kind": "elements",
                "elements": elements
                    .iter()
                    .map(|e| match e {
                        ConsoleElement::Stop(i) => json!({"stop": i}),
                        ConsoleElement::Coupler(i) => json!({"coupler": i}),
                        ConsoleElement::Tremulant(id) => json!({"tremulant": id}),
                        ConsoleElement::Switch(i) => json!({"switch": i}),
                    })
                    .collect::<Vec<_>>(),
            }),
            PanelTarget::Combination(index) => json!({"kind": "combination", "index": index}),
            PanelTarget::Set => json!({"kind": "set"}),
            PanelTarget::Cancel => json!({"kind": "cancel"}),
            PanelTarget::Fixed(on) => json!({"kind": "fixed", "on": on}),
        };
        let element = |e: &PanelElement| match e {
            PanelElement::Fill(f) => json!({"type": "fill", "rect": rect(&f.rect), "color": f.color}),
            PanelElement::Image(i) => json!({
                "type": "image",
                "rect": rect(&i.rect),
                "image": image(&i.image),
                "offset": [i.tile_offset.0, i.tile_offset.1],
            }),
            PanelElement::Button(b) => json!({
                "type": "button",
                "name": b.name,
                "rect": rect(&b.rect),
                "on": optional(&b.image_on),
                "off": optional(&b.image_off),
                "piston": b.piston,
                "hit": rect(&b.hit),
                "radius": b.hit_radius,
                "target": target(&b.target),
                "text": text(&b.text),
            }),
            PanelElement::Enclosure(e) => json!({
                "type": "enclosure",
                "name": e.name,
                "rect": rect(&e.rect),
                "frames": e.frames.iter().map(&image).collect::<Vec<_>>(),
                "hit": rect(&e.hit),
                "enclosure": e.enclosure,
                "text": text(&e.text),
            }),
            PanelElement::Keyboard(k) => json!({
                "type": "keyboard",
                "manual": k.manual,
                "keys": k.keys.iter().map(|key| json!({
                    "note": key.note,
                    "rect": rect(&key.rect),
                    "hit": rect(&key.hit),
                    "sharp": key.sharp,
                    "on": optional(&key.image_on),
                    "off": optional(&key.image_off),
                })).collect::<Vec<_>>(),
            }),
            PanelElement::Label(l) => json!({
                "type": "label",
                "rect": rect(&l.rect),
                "image": optional(&l.image),
                "plate": l.plate,
                "text": text(&l.text),
            }),
        };
        json!({
            "default_panel": self.default_panel,
            "panels": self.panels.iter().map(|p| json!({
                "name": p.name,
                "width": p.width,
                "height": p.height,
                "elements": p.elements.iter().map(&element).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

/// What the panels need to know about the console to draw themselves.
#[derive(Debug, Clone, Default)]
pub struct PanelState {
    pub stops: BTreeSet<usize>,
    pub couplers: BTreeSet<usize>,
    pub tremulants: BTreeSet<String>,
    pub switches: BTreeSet<usize>,
    pub capture_armed: bool,
    /// Keys held per manual.
    pub held: Vec<Vec<u8>>,
    /// 0 = closed, 1 = open, per enclosure.
    pub enclosures: Vec<f32>,
    /// The MIDI-learn request that waits for its event.
    pub learning: Option<LearnView>,
}

impl PanelState {
    pub fn engaged(&self, element: &ConsoleElement) -> bool {
        match element {
            ConsoleElement::Stop(i) => self.stops.contains(i),
            ConsoleElement::Coupler(i) => self.couplers.contains(i),
            ConsoleElement::Tremulant(id) => self.tremulants.contains(id),
            ConsoleElement::Switch(i) => self.switches.contains(i),
        }
    }

    /// Whether a button with this target is shown engaged.
    pub fn button_on(&self, target: &PanelTarget) -> bool {
        match target {
            PanelTarget::Elements(elements) => {
                !elements.is_empty() && elements.iter().all(|e| self.engaged(e))
            }
            PanelTarget::Set => self.capture_armed,
            PanelTarget::Fixed(on) => *on,
            PanelTarget::Combination(_) | PanelTarget::Cancel => false,
        }
    }
}

/// Finds the files of a sample set. Definitions are written on Windows, so
/// their paths use backslashes and often differ in case from the files.
pub struct ImageLocator {
    base: PathBuf,
    /// Directory -> (lower-cased entry name -> real name).
    listings: HashMap<PathBuf, HashMap<String, String>>,
    sizes: HashMap<PathBuf, Option<(i32, i32)>>,
}

impl ImageLocator {
    pub fn new(base: &Path) -> Self {
        Self {
            base: base.to_path_buf(),
            listings: HashMap::new(),
            sizes: HashMap::new(),
        }
    }

    /// Resolves a path of the definition to an existing file inside the
    /// sample set.
    pub fn find(&mut self, relative: &str) -> Option<PathBuf> {
        let mut path = self.base.clone();
        for part in relative.split(['\\', '/']) {
            match part {
                "" | "." => continue,
                ".." => return None, // never leave the sample set
                _ => {}
            }
            let listing = self.listings.entry(path.clone()).or_insert_with(|| {
                std::fs::read_dir(&path)
                    .map(|entries| {
                        entries
                            .flatten()
                            .map(|e| e.file_name().to_string_lossy().to_string())
                            .map(|name| (name.to_lowercase(), name))
                            .collect()
                    })
                    .unwrap_or_default()
            });
            let real = listing.get(&part.to_lowercase())?.clone();
            path.push(real);
        }
        path.is_file().then_some(path)
    }

    /// Width and height of an image file, read from its header.
    pub fn size(&mut self, path: &Path) -> Option<(i32, i32)> {
        *self.sizes.entry(path.to_path_buf()).or_insert_with(|| {
            image::image_dimensions(path)
                .ok()
                .map(|(w, h)| (w as i32, h as i32))
        })
    }

    /// An image of the definition with its size, if the file can be read.
    pub fn image(&mut self, relative: &str, mask: Option<&str>) -> Option<(ImageRef, (i32, i32))> {
        let path = self.find(relative)?;
        let size = self.size(&path)?;
        let mask = mask.and_then(|m| self.find(m));
        Some((ImageRef { path, mask }, size))
    }
}

/// Decodes an image to RGBA, applying its mask. Images wider or higher than
/// `max_side` are scaled down.
pub fn load_rgba(image: &ImageRef, max_side: u32) -> Result<image::RgbaImage, image::ImageError> {
    let mut rgba = image::open(&image.path)?.to_rgba8();
    if let Some(mask_path) = &image.mask {
        if let Ok(mask) = image::open(mask_path) {
            let mask = mask.to_rgb8();
            if mask.dimensions() == rgba.dimensions() {
                for (pixel, m) in rgba.pixels_mut().zip(mask.pixels()) {
                    if m.0 == [255, 255, 255] {
                        pixel.0[3] = 0;
                    }
                }
            }
        }
    }
    let (w, h) = rgba.dimensions();
    if w > max_side || h > max_side {
        let scale = max_side as f32 / w.max(h) as f32;
        rgba = image::imageops::resize(
            &rgba,
            ((w as f32 * scale) as u32).max(1),
            ((h as f32 * scale) as u32).max(1),
            image::imageops::FilterType::Triangle,
        );
    }
    Ok(rgba)
}

/// Parses a colour as organ definitions write it: a name or `#RRGGBB`.
pub fn parse_color(value: &str) -> Option<[u8; 3]> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        if hex.len() == 6 {
            let n = u32::from_str_radix(hex, 16).ok()?;
            return Some([(n >> 16) as u8, (n >> 8) as u8, n as u8]);
        }
        return None;
    }
    Some(match value.to_uppercase().as_str() {
        "BLACK" => [0, 0, 0],
        "BLUE" => [0, 0, 255],
        "DARK BLUE" => [0, 0, 128],
        "GREEN" => [0, 255, 0],
        "DARK GREEN" => [0, 128, 0],
        "CYAN" => [0, 255, 255],
        "DARK CYAN" => [0, 128, 128],
        "RED" => [255, 0, 0],
        "DARK RED" => [128, 0, 0],
        "MAGENTA" => [255, 0, 255],
        "DARK MAGENTA" => [128, 0, 128],
        "YELLOW" => [255, 255, 0],
        "DARK YELLOW" => [128, 128, 0],
        "LIGHT GREY" => [192, 192, 192],
        "DARK GREY" => [128, 128, 128],
        "WHITE" => [255, 255, 255],
        "BROWN" => [165, 42, 42],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn finds_files_regardless_of_case_and_separator() {
        let dir = TempDir::new("graphics");
        let dir = dir.path();
        std::fs::create_dir_all(dir.join("Images/On")).unwrap();
        std::fs::write(dir.join("Images/On/Stop1.PNG"), b"x").unwrap();
        let mut locator = ImageLocator::new(dir);
        let file = Some(dir.join("Images/On/Stop1.PNG"));
        assert_eq!(locator.find("images\\on\\stop1.png"), file);
        assert_eq!(locator.find("./Images/On/Stop1.PNG"), file);
        assert_eq!(locator.find("Images/On/Missing.png"), None);
        assert_eq!(locator.find("..\\outside.png"), None);
    }

    #[test]
    fn mask_makes_white_pixels_transparent() {
        let dir = TempDir::new("graphics");
        let dir = dir.path();
        let mut picture = image::RgbaImage::new(2, 1);
        picture.put_pixel(0, 0, image::Rgba([10, 20, 30, 255]));
        picture.put_pixel(1, 0, image::Rgba([40, 50, 60, 255]));
        picture.save(dir.join("p.png")).unwrap();
        let mut mask = image::RgbaImage::new(2, 1);
        mask.put_pixel(0, 0, image::Rgba([255, 255, 255, 255]));
        mask.put_pixel(1, 0, image::Rgba([0, 0, 0, 255]));
        mask.save(dir.join("m.png")).unwrap();

        let mut locator = ImageLocator::new(dir);
        let (image, size) = locator.image("P.png", Some("M.png")).unwrap();
        assert_eq!(size, (2, 1));
        let rgba = load_rgba(&image, 4096).unwrap();
        assert_eq!(rgba.get_pixel(0, 0).0[3], 0);
        assert_eq!(rgba.get_pixel(1, 0).0, [40, 50, 60, 255]);
        assert_eq!(load_rgba(&image, 1).unwrap().dimensions(), (1, 1));
    }

    #[test]
    fn panels_as_json_number_their_images() {
        let image = |name: &str| ImageRef {
            path: PathBuf::from(name),
            mask: None,
        };
        let rect = PanelRect::new(1, 2, 3, 4);
        let graphics = ConsoleGraphics {
            default_panel: 0,
            panels: vec![Panel {
                name: "Main".to_string(),
                width: 100,
                height: 50,
                elements: vec![
                    PanelElement::Image(PanelImage {
                        rect,
                        image: image("back.png"),
                        tile_offset: (5, 6),
                    }),
                    PanelElement::Button(PanelButton {
                        name: "Flute".to_string(),
                        rect,
                        image_on: Some(image("on.png")),
                        image_off: Some(image("back.png")),
                        piston: false,
                        hit: rect,
                        hit_radius: 7,
                        target: PanelTarget::Elements(vec![
                            ConsoleElement::Stop(3),
                            ConsoleElement::Tremulant("001".to_string()),
                        ]),
                        text: None,
                    }),
                ],
            }],
        };
        let table = graphics.image_table();
        assert_eq!(table, [&image("back.png"), &image("on.png")]);
        let json = graphics.to_json();
        let elements = &json["panels"][0]["elements"];
        assert_eq!(elements[0]["image"], 0);
        assert_eq!(elements[0]["rect"], serde_json::json!([1, 2, 3, 4]));
        assert_eq!(elements[0]["offset"], serde_json::json!([5, 6]));
        assert_eq!(elements[1]["on"], 1);
        assert_eq!(elements[1]["off"], 0);
        assert_eq!(
            elements[1]["target"],
            serde_json::json!({"kind": "elements", "elements": [{"stop": 3}, {"tremulant": "001"}]})
        );
        // No file path is given away.
        assert!(!json.to_string().contains("png"));
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("Dark Red"), Some([128, 0, 0]));
        assert_eq!(parse_color("#10ff08"), Some([16, 255, 8]));
        assert_eq!(parse_color("mauve"), None);
    }
}

/// Draws the panels of real organs into PNG files, to check a loader by eye:
/// `RUSTY_PIPES_TEST_ORGANS=a.organ:b.Organ_Hauptwerk_xml
/// RUSTY_PIPES_PANEL_OUT=/some/dir cargo test real_panel_renders -- --ignored`
///
/// The organs are loaded as at a normal start, which converts their samples
/// into the cache where that is needed and can take gigabytes of disk.
#[cfg(test)]
mod real_render_tests {
    use super::*;
    use crate::organ::PerspectiveSelection;
    use image::{Rgba, RgbaImage};

    fn blit(canvas: &mut RgbaImage, picture: &RgbaImage, rect: PanelRect, offset: (i32, i32)) {
        for dy in 0..rect.h {
            for dx in 0..rect.w {
                let (x, y) = (rect.x + dx, rect.y + dy);
                if x < 0 || y < 0 || x >= canvas.width() as i32 || y >= canvas.height() as i32 {
                    continue;
                }
                let sx = (dx + offset.0).rem_euclid(picture.width() as i32) as u32;
                let sy = (dy + offset.1).rem_euclid(picture.height() as i32) as u32;
                let src = picture.get_pixel(sx, sy).0;
                let dst = canvas.get_pixel_mut(x as u32, y as u32);
                let a = src[3] as u32;
                for c in 0..3 {
                    dst.0[c] = ((src[c] as u32 * a + dst.0[c] as u32 * (255 - a)) / 255) as u8;
                }
                dst.0[3] = 255;
            }
        }
    }

    fn frame(canvas: &mut RgbaImage, rect: PanelRect, color: [u8; 3], filled: bool) {
        for dy in 0..rect.h {
            for dx in 0..rect.w {
                let edge = dx == 0 || dy == 0 || dx == rect.w - 1 || dy == rect.h - 1;
                let (x, y) = (rect.x + dx, rect.y + dy);
                if (filled || edge)
                    && x >= 0
                    && y >= 0
                    && x < canvas.width() as i32
                    && y < canvas.height() as i32
                {
                    let c = if edge && filled { [0, 0, 0] } else { color };
                    canvas.put_pixel(x as u32, y as u32, Rgba([c[0], c[1], c[2], 255]));
                }
            }
        }
    }

    /// True when the panel has something that can be operated or played.
    fn is_interactive(panel: &Panel) -> bool {
        panel.elements.iter().any(|e| match e {
            PanelElement::Button(b) => !matches!(b.target, PanelTarget::Fixed(_)),
            PanelElement::Enclosure(e) => e.enclosure.is_some(),
            PanelElement::Keyboard(_) => true,
            _ => false,
        })
    }

    fn render(panel: &Panel, engaged: bool) -> RgbaImage {
        let mut canvas = RgbaImage::from_pixel(
            panel.width as u32,
            panel.height as u32,
            Rgba([30, 30, 30, 255]),
        );
        let mut cache: HashMap<ImageRef, Option<RgbaImage>> = HashMap::new();
        let mut draw = |canvas: &mut RgbaImage,
                        image: Option<&ImageRef>,
                        rect: PanelRect,
                        offset: (i32, i32),
                        fallback: [u8; 3]| {
            let picture = image.and_then(|i| {
                cache
                    .entry(i.clone())
                    .or_insert_with(|| load_rgba(i, 16384).ok())
                    .as_ref()
            });
            match picture {
                Some(p) => blit(canvas, p, rect, offset),
                None => frame(canvas, rect, fallback, true),
            }
        };
        for element in &panel.elements {
            match element {
                PanelElement::Fill(f) => frame(&mut canvas, f.rect, f.color, true),
                PanelElement::Image(i) => {
                    draw(&mut canvas, Some(&i.image), i.rect, i.tile_offset, [255, 0, 255])
                }
                PanelElement::Button(b) => {
                    let image = if engaged { &b.image_on } else { &b.image_off };
                    let color = match (&b.target, engaged) {
                        (PanelTarget::Fixed(_), _) => [120, 120, 120],
                        (_, true) => [250, 220, 120],
                        (_, false) => [230, 230, 220],
                    };
                    draw(&mut canvas, image.as_ref(), b.rect, (0, 0), color);
                    if !matches!(b.target, PanelTarget::Fixed(_)) {
                        frame(&mut canvas, b.hit, [0, 255, 0], false);
                    }
                }
                PanelElement::Enclosure(e) => {
                    let image = if engaged { e.frames.last() } else { e.frames.first() };
                    draw(&mut canvas, image, e.rect, (0, 0), [90, 90, 160]);
                    frame(&mut canvas, e.hit, [0, 255, 255], false);
                }
                PanelElement::Keyboard(k) => {
                    for pass in [false, true] {
                        for key in k.keys.iter().filter(|key| key.sharp == pass) {
                            let image = if engaged { &key.image_on } else { &key.image_off };
                            let color = if key.sharp { [20, 20, 20] } else { [240, 240, 240] };
                            draw(&mut canvas, image.as_ref(), key.rect, (0, 0), color);
                        }
                    }
                }
                PanelElement::Label(l) => {
                    draw(&mut canvas, l.image.as_ref(), l.rect, (0, 0), [200, 180, 120])
                }
            }
        }
        canvas
    }

    #[test]
    #[ignore]
    fn real_panel_renders() {
        let (Ok(list), Ok(out)) = (
            std::env::var("RUSTY_PIPES_TEST_ORGANS"),
            std::env::var("RUSTY_PIPES_PANEL_OUT"),
        ) else {
            return;
        };
        for path in list.split(':') {
            let p = Path::new(path);
            let selection = PerspectiveSelection::Primary;
            let organ = match p.extension().and_then(|s| s.to_str()) {
                Some("organ") => crate::organ_grandorgue::load_grandorgue_dir(
                    p, false, true, 48000, &None, &selection,
                ),
                Some("orgue") => crate::organ_grandorgue::load_grandorgue_zip(
                    p, false, true, 48000, &None, &selection,
                ),
                _ => crate::organ_hauptwerk::load_hauptwerk(
                    p, false, false, true, 48000, &None, &selection,
                ),
            }
            .unwrap();
            let Some(graphics) = &organ.console_graphics else {
                println!("PANELS {}: none", organ.name);
                continue;
            };
            for (i, panel) in graphics.panels.iter().enumerate() {
                let mut kinds: HashMap<&str, usize> = HashMap::new();
                let mut fixed = Vec::new();
                for element in &panel.elements {
                    let kind = match element {
                        PanelElement::Fill(_) => "fill",
                        PanelElement::Image(_) => "image",
                        PanelElement::Button(b) => {
                            match &b.target {
                                PanelTarget::Fixed(_) => fixed.push(b.name.as_str()),
                                PanelTarget::Elements(_) => {}
                                other => println!("PANELS   {:?} -> {:?}", b.name, other),
                            }
                            "button"
                        }
                        PanelElement::Enclosure(_) => "enclosure",
                        PanelElement::Keyboard(_) => "keyboard",
                        PanelElement::Label(_) => "label",
                    };
                    *kinds.entry(kind).or_default() += 1;
                }
                let mut kinds: Vec<_> = kinds.into_iter().collect();
                kinds.sort();
                println!(
                    "PANELS {} #{} {:?} {}x{} default {} interactive {} {:?} fixed {:?}",
                    organ.name,
                    i,
                    panel.name,
                    panel.width,
                    panel.height,
                    graphics.default_panel == i,
                    is_interactive(panel),
                    kinds,
                    fixed
                );
                for engaged in [false, true] {
                    let file = format!(
                        "{}/{}-{}-{}.png",
                        out,
                        organ.name.replace(' ', "_"),
                        i,
                        if engaged { "on" } else { "off" }
                    );
                    render(panel, engaged).save(&file).unwrap();
                }
            }
        }
    }
}
