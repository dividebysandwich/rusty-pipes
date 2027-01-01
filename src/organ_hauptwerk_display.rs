//! Reads the display pages of a Hauptwerk definition into the console
//! graphics model.
//!
//! Hauptwerk places image set instances on pages; switches, keys and
//! continuous controls pick which image of their instance is shown. A switch
//! on screen is usually not the switch that controls a stop but one that is
//! linked to it. If the switches of the console are modelled as a network
//! (`organ_hauptwerk_switches`), a click turns the switch itself and a lamp
//! shows the state of its switch. Otherwise the links are followed to find what
//! a click operates, and switches whose purpose cannot be told are shown but
//! cannot be operated.

use std::collections::{HashMap, HashSet};

use crate::console_graphics::{
    ConsoleGraphics, ImageLocator, ImageRef, Panel, PanelButton, PanelElement, PanelEnclosure,
    PanelImage, PanelKey, PanelKeyboard, PanelLabel, PanelRect, PanelTarget, PanelText,
};
use crate::organ::{ConsoleElement, Organ};
use crate::organ_hauptwerk::{Fields, field, field_num, numeric};
use crate::organ_hauptwerk_switches::NetworkRefs;

/// How many links are followed from a switch on screen.
const MAX_LINK_DEPTH: usize = 6;

/// What the console model knows about the objects the display refers to.
pub(crate) struct DisplayRefs<'a> {
    pub extras: &'a HashMap<String, Vec<Fields>>,
    /// Switch id -> the stop, coupler or tremulant it controls.
    pub switch_element: &'a HashMap<String, ConsoleElement>,
    /// The switches and controls of the console, if they act by themselves.
    pub network: Option<&'a NetworkRefs>,
    /// Keyboard id -> index into `Organ::manuals`.
    pub manual_index: &'a HashMap<String, usize>,
    /// Enclosure id -> index into `Organ::enclosures`.
    pub enclosure_index: HashMap<String, usize>,
}

/// An image set: the pictures an instance can show.
struct ImageSet<'a> {
    fields: &'a Fields,
    /// Picture number -> file name inside the installation package.
    files: HashMap<u32, &'a str>,
}

fn normalized(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn is_sharp(note: u8) -> bool {
    matches!(note % 12, 1 | 3 | 6 | 8 | 10)
}

struct Builder<'a> {
    organ: &'a Organ,
    refs: &'a DisplayRefs<'a>,
    locator: ImageLocator,
    sets: HashMap<&'a str, ImageSet<'a>>,
    /// Links that engage their destination when the source is engaged:
    /// source -> (destination, depends on a condition).
    links: HashMap<&'a str, Vec<(&'a str, bool)>>,
    switch_combination: HashMap<&'a str, usize>,
    switch_names: HashMap<&'a str, &'a str>,
    capture_switch: Option<&'a str>,
}

impl<'a> Builder<'a> {
    fn list(&self, name: &str) -> &'a [Fields] {
        self.refs.extras.get(name).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Picture `index` of an image set, with its size.
    fn picture(&mut self, set_id: &str, index: u32) -> Option<(ImageRef, (i32, i32))> {
        let set = self.sets.get(set_id)?;
        let file = set.files.get(&index)?;
        let package = field(set.fields, "InstallationPackageID").unwrap_or("0");
        let folder = format!("OrganInstallationPackages/{:0>6}", package);
        let mask = field(set.fields, "TransparencyMaskBitmapFilename")
            .map(|m| format!("{}/{}", folder, m));
        let found = self
            .locator
            .image(&format!("{}/{}", folder, file), mask.as_deref());
        if found.is_none() {
            log::warn!("Console image not found or unreadable: {}/{}", folder, file);
        }
        found
    }

    /// The part of an image that reacts to the mouse, relative to it.
    fn clickable(&self, set_id: &str, size: (i32, i32)) -> PanelRect {
        let Some(set) = self.sets.get(set_id) else {
            return PanelRect::new(0, 0, size.0, size.1);
        };
        let left: i32 = field_num(set.fields, "ClickableAreaLeftRelativeXPosPixels").unwrap_or(0);
        let top: i32 = field_num(set.fields, "ClickableAreaTopRelativeYPosPixels").unwrap_or(0);
        let right: i32 =
            field_num(set.fields, "ClickableAreaRightRelativeXPosPixels").unwrap_or(size.0);
        let bottom: i32 =
            field_num(set.fields, "ClickableAreaBottomRelativeYPosPixels").unwrap_or(size.1);
        if right > left && bottom > top {
            PanelRect::new(left, top, right - left, bottom - top)
        } else {
            PanelRect::new(0, 0, size.0, size.1)
        }
    }

    fn element_name(&self, element: &ConsoleElement) -> String {
        match element {
            ConsoleElement::Stop(i) => self.organ.stops[*i].name.clone(),
            ConsoleElement::Coupler(i) => self.organ.couplers[*i].name.clone(),
            ConsoleElement::Tremulant(id) => self
                .organ
                .tremulants
                .get(id)
                .map(|t| t.name.clone())
                .unwrap_or_default(),
            ConsoleElement::Switch(i) => self.organ.switches[*i].name.clone(),
        }
    }

    /// What a switch of a console with a network operates or shows.
    fn network_target(&self, network: &NetworkRefs, switch_id: &str) -> Option<PanelTarget> {
        if Some(switch_id) == self.capture_switch {
            return Some(PanelTarget::Set);
        }
        if let Some(&index) = self.switch_combination.get(switch_id) {
            return Some(PanelTarget::Combination(index));
        }
        let index = *network.switches.get(switch_id)?;
        Some(PanelTarget::Elements(vec![self.organ.switch_element(index)]))
    }

    /// What clicking the switch operates.
    fn target(&self, switch_id: &'a str) -> Option<PanelTarget> {
        // Names the switch goes by: its own and those of the switches it
        // is linked to unconditionally (its twins on other pages).
        let mut aliases: Vec<String> = Vec::new();
        let mut twins = vec![switch_id];
        let mut index = 0;
        while index < twins.len() && twins.len() <= 16 {
            let twin = twins[index];
            index += 1;
            aliases.extend(self.switch_names.get(twin).map(|n| normalized(n)));
            for &(dest, conditional) in self.links.get(twin).map(|v| v.as_slice()).unwrap_or(&[]) {
                if !conditional && !twins.contains(&dest) {
                    twins.push(dest);
                }
            }
        }
        // The loader may have put the division in front of a stop's name.
        let known_as = |name: &str| {
            let name = normalized(name);
            aliases.iter().any(|alias| !alias.is_empty() && name.ends_with(alias.as_str()))
        };

        // (switch, reached through a conditional link)
        let mut frontier: Vec<(&str, bool)> = vec![(switch_id, false)];
        let mut seen: HashSet<&str> = HashSet::from([switch_id]);
        for depth in 0..=MAX_LINK_DEPTH {
            let mut found: Vec<(PanelTarget, String, bool)> = Vec::new();
            for &(switch, conditional) in &frontier {
                let hit = if Some(switch) == self.capture_switch {
                    Some((PanelTarget::Set, String::new()))
                } else if let Some(element) = self.refs.switch_element.get(switch) {
                    Some((
                        PanelTarget::Elements(vec![element.clone()]),
                        self.element_name(element),
                    ))
                } else {
                    self.switch_combination.get(switch).map(|&index| {
                        (
                            PanelTarget::Combination(index),
                            self.organ.combinations[index].name.clone(),
                        )
                    })
                };
                if let Some((target, name)) = hit {
                    if !found.iter().any(|(t, _, _)| *t == target) {
                        found.push((target, name, conditional));
                    }
                }
            }
            match found.as_slice() {
                [] => {}
                [(target, name, conditional)] => {
                    // A link that only acts under a condition belongs to
                    // logic that is not modelled (e.g. a programmable
                    // combination), unless the switch is plainly the
                    // on-screen twin of what it reaches.
                    let trusted = depth == 0 || !conditional || known_as(name);
                    return trusted.then(|| target.clone());
                }
                _ => return None, // acts on several things at once
            }
            let mut next = Vec::new();
            for &(switch, conditional) in &frontier {
                for &(dest, link_conditional) in
                    self.links.get(switch).map(|v| v.as_slice()).unwrap_or(&[])
                {
                    if seen.insert(dest) {
                        next.push((dest, conditional || link_conditional));
                    }
                }
            }
            if next.is_empty() || next.len() > 64 {
                break;
            }
            frontier = next;
        }
        None
    }

    /// The enclosure a continuous control moves, directly or through links.
    fn enclosure_of(&self, control_id: &str) -> Option<usize> {
        let shutter: HashMap<&str, usize> = self
            .list("Enclosure")
            .iter()
            .filter_map(|e| {
                let index = self.refs.enclosure_index.get(field(e, "EnclosureID")?)?;
                Some((field(e, "ShutterPositionContinuousControlID")?, *index))
            })
            .collect();
        let mut frontier = vec![control_id];
        let mut seen: HashSet<&str> = HashSet::from([control_id]);
        for _ in 0..=MAX_LINK_DEPTH {
            if let Some(index) = frontier.iter().find_map(|c| shutter.get(c)) {
                return Some(*index);
            }
            let mut next = Vec::new();
            for l in self.list("ContinuousControlLinkage") {
                let (Some(source), Some(dest)) =
                    (field(l, "SourceControlID"), field(l, "DestControlID"))
                else {
                    continue;
                };
                if frontier.contains(&source) && seen.insert(dest) {
                    next.push(dest);
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        None
    }

    /// Keys of keyboards that generate them from a key image set.
    fn generated_keyboards(&mut self, page_id: &str) -> Vec<PanelElement> {
        let mut out = Vec::new();
        for keyboard in self.list("Keyboard") {
            if field(keyboard, "KeyGen_DisplayPageID") != Some(page_id)
                || field(keyboard, "KeyGen_GenerateKeysAutomatically") != Some("Y")
            {
                continue;
            }
            let Some(&manual) = field(keyboard, "KeyboardID")
                .and_then(|id| self.refs.manual_index.get(id))
            else {
                continue;
            };
            let Some(shapes) = field(keyboard, "KeyGen_KeyImageSetID").and_then(|id| {
                self.list("KeyImageSet")
                    .iter()
                    .find(|s| field(s, "KeyImageSetID") == Some(id))
            }) else {
                continue;
            };
            let count: i32 = field_num(keyboard, "KeyGen_NumberOfKeys").unwrap_or(0);
            let first: i32 = field_num(keyboard, "KeyGen_MIDINoteNumberOfFirstKey").unwrap_or(36);
            let left: i32 = field_num(keyboard, "KeyGen_DispKeyboardLeftXPos").unwrap_or(0);
            let top: i32 = field_num(keyboard, "KeyGen_DispKeyboardTopYPos").unwrap_or(0);
            let engaged: u32 = field_num(shapes, "ImageIndexWithinImageSets_Engaged").unwrap_or(1);
            let disengaged: u32 =
                field_num(shapes, "ImageIndexWithinImageSets_Disengaged").unwrap_or(2);
            let spacing = |name: &str| -> i32 {
                field_num(shapes, &format!("HorizSpacingPixels_{}", name)).unwrap_or(0)
            };

            let mut keys = Vec::new();
            let mut x = left;
            for i in 0..count {
                let note = first + i;
                if !(0..=127).contains(&note) {
                    break;
                }
                let step = note.rem_euclid(12);
                if i > 0 {
                    // Distance from the previous key, by the pair of shapes.
                    x += match step {
                        0 | 5 => spacing("LeftOfNaturalFromLeftOfNatural"),
                        1 | 6 => spacing("LeftOfCFSharpFromLeftOfCF"),
                        2 | 7 => spacing("LeftOfDGFromLeftOfCFSharp"),
                        3 | 10 => spacing("LeftOfDASharpFromLeftOfDA"),
                        4 | 11 => spacing("LeftOfEBFromLeftOfDASharp"),
                        8 => spacing("LeftOfGSharpFromLeftOfG"),
                        _ => spacing("LeftOfAFromLeftOfGSharp"),
                    };
                }
                let is_first = i == 0;
                let is_last = i + 1 == count;
                let shape = match step {
                    1 | 3 | 6 | 8 | 10 => "Sharp",
                    0 | 5 if is_last => "WholeNatural",
                    0 | 5 => "CF",
                    4 | 11 if is_first => "WholeNatural",
                    4 | 11 => "EB",
                    2 | 9 if is_first => "FirstKeyDA",
                    7 if is_first => "FirstKeyG",
                    2 | 7 if is_last => "LastKeyDG",
                    9 if is_last => "LastKeyA",
                    2 => "D",
                    7 => "G",
                    _ => "A",
                };
                let Some(set_id) = field(shapes, &format!("KeyShapeImageSetID_{}", shape)) else {
                    continue;
                };
                let on = self.picture(set_id, engaged);
                let off = self.picture(set_id, disengaged);
                let Some(size) = on.as_ref().or(off.as_ref()).map(|p| p.1) else {
                    continue;
                };
                let rect = PanelRect::new(x, top, size.0, size.1);
                keys.push(PanelKey {
                    note: note as u8,
                    rect,
                    hit: rect,
                    sharp: is_sharp(note as u8),
                    image_on: on.map(|p| p.0),
                    image_off: off.map(|p| p.0),
                });
            }
            if !keys.is_empty() {
                out.push(PanelElement::Keyboard(PanelKeyboard { manual, keys }));
            }
        }
        out
    }

    fn page(&mut self, page: &Fields, width: i32, height: i32) -> Option<Panel> {
        let page_id = field(page, "PageID")?;

        // What shows each instance.
        let mut switch_of: HashMap<&str, &Fields> = HashMap::new();
        for switch in self.list("Switch") {
            if let Some(instance) = field(switch, "Disp_ImageSetInstanceID") {
                switch_of.entry(instance).or_insert(switch);
            }
        }
        let mut control_of: HashMap<&str, &Fields> = HashMap::new();
        for control in self.list("ContinuousControl") {
            if let Some(instance) = field(control, "ImageSetInstanceID") {
                control_of.entry(instance).or_insert(control);
            }
        }
        // Switch id -> (manual, note) for keys that are placed one by one.
        let mut key_of: HashMap<&str, (usize, u8)> = HashMap::new();
        for key in self.list("KeyboardKey") {
            let (Some(switch), Some(&manual), Some(note)) = (
                field(key, "SwitchID"),
                field(key, "KeyboardID").and_then(|id| self.refs.manual_index.get(id)),
                field_num::<u8>(key, "NormalMIDINoteNumber"),
            ) else {
                continue;
            };
            key_of.insert(switch, (manual, note));
        }

        let mut instances: Vec<(i32, usize, &Fields)> = self
            .list("ImageSetInstance")
            .iter()
            .enumerate()
            .filter(|(_, i)| field(i, "DisplayPageID") == Some(page_id))
            .map(|(order, i)| (field_num(i, "ScreenLayerNumber").unwrap_or(0), order, i))
            .collect();
        instances.sort_by_key(|(layer, order, _)| (*layer, *order));

        let mut elements: Vec<PanelElement> = Vec::new();
        // Manual -> position of its keyboard in `elements`.
        let mut keyboards: HashMap<usize, usize> = HashMap::new();
        // Instance id -> its place, for texts attached to it.
        let mut placed: HashMap<&str, PanelRect> = HashMap::new();

        for (_, _, instance) in instances {
            let (Some(instance_id), Some(set_id)) = (
                field(instance, "ImageSetInstanceID"),
                field(instance, "ImageSetID"),
            ) else {
                continue;
            };
            let x: i32 = field_num(instance, "LeftXPosPixels").unwrap_or(0);
            let y: i32 = field_num(instance, "TopYPosPixels").unwrap_or(0);
            let default_index: u32 =
                field_num(instance, "DefaultImageIndexWithinSet").unwrap_or(1);

            if let Some(switch) = switch_of.get(instance_id) {
                let switch_id = field(switch, "SwitchID").unwrap_or("");
                let name = field(switch, "Name").unwrap_or("").to_string();
                let on_index = field_num(switch, "Disp_ImageSetIndexEngaged").unwrap_or(1);
                let off_index = field_num(switch, "Disp_ImageSetIndexDisengaged").unwrap_or(2);
                let on = self.picture(set_id, on_index);
                let off = self.picture(set_id, off_index);
                let Some(size) = off.as_ref().or(on.as_ref()).map(|p| p.1) else {
                    continue;
                };
                let rect = PanelRect::new(x, y, size.0, size.1);
                placed.insert(instance_id, rect);
                let hit = self.clickable(set_id, size).moved(x, y);

                if let Some(&(manual, note)) = key_of.get(switch_id) {
                    let key = PanelKey {
                        note,
                        rect,
                        hit,
                        sharp: is_sharp(note),
                        image_on: on.map(|p| p.0),
                        image_off: off.map(|p| p.0),
                    };
                    let position = *keyboards.entry(manual).or_insert_with(|| {
                        elements.push(PanelElement::Keyboard(PanelKeyboard {
                            manual,
                            keys: Vec::new(),
                        }));
                        elements.len() - 1
                    });
                    if let PanelElement::Keyboard(keyboard) = &mut elements[position] {
                        keyboard.keys.push(key);
                    }
                    continue;
                }

                let default_on = field(switch, "DefaultToEngaged") == Some("Y");
                let target = if let Some(network) = self.refs.network {
                    // A lamp shows the state of its switch
                    self.network_target(network, switch_id)
                } else if field(switch, "Clickable") == Some("N") {
                    None
                } else {
                    self.target(switch_id)
                };
                elements.push(PanelElement::Button(PanelButton {
                    name,
                    rect,
                    image_on: on.map(|p| p.0),
                    image_off: off.map(|p| p.0),
                    piston: false,
                    hit,
                    hit_radius: 0,
                    target: target.unwrap_or(PanelTarget::Fixed(default_on)),
                    text: None,
                }));
            } else if let Some(control) = control_of.get(instance_id) {
                let mut stages: Vec<(u32, u32)> = self
                    .list("ContinuousControlImageSetStage")
                    .iter()
                    .filter(|s| field(s, "ImageSetID") == Some(set_id))
                    .filter_map(|s| {
                        Some((
                            field_num(s, "HighestContinuousControlValue")?,
                            field_num(s, "ImageSetIndex")?,
                        ))
                    })
                    .collect();
                stages.sort();
                if stages.is_empty() {
                    stages.push((127, default_index));
                }
                let frames: Vec<(ImageRef, (i32, i32))> = stages
                    .iter()
                    .filter_map(|&(_, index)| self.picture(set_id, index))
                    .collect();
                let Some(size) = frames.first().map(|f| f.1) else {
                    continue;
                };
                let rect = PanelRect::new(x, y, size.0, size.1);
                placed.insert(instance_id, rect);
                let control_id = field(control, "ControlID");
                let network = self.refs.network;
                let own = control_id.and_then(|id| network?.enclosures.get(id).copied());
                let enclosure = own.or_else(|| {
                    control_id
                        .filter(|_| field(control, "Clickable") != Some("N"))
                        .and_then(|id| self.enclosure_of(id))
                });
                elements.push(PanelElement::Enclosure(PanelEnclosure {
                    name: field(control, "Name").unwrap_or("").to_string(),
                    rect,
                    frames: frames.into_iter().map(|f| f.0).collect(),
                    hit: self.clickable(set_id, size).moved(x, y),
                    enclosure,
                    text: None,
                }));
            } else {
                let Some((image, size)) = self.picture(set_id, default_index) else {
                    continue;
                };
                // The picture is repeated up to the far corner, if one is given.
                let right: i32 = field_num(instance, "RightXPosPixelsIfTiling").unwrap_or(0);
                let bottom: i32 = field_num(instance, "BottomYPosPixelsIfTiling").unwrap_or(0);
                let rect = PanelRect::new(
                    x,
                    y,
                    if right > x { right - x } else { size.0 },
                    if bottom > y { bottom - y } else { size.1 },
                );
                placed.insert(instance_id, rect);
                elements.push(PanelElement::Image(PanelImage {
                    rect,
                    image,
                    tile_offset: (0, 0),
                }));
            }
        }

        elements.extend(self.generated_keyboards(page_id));
        elements.extend(self.texts(page_id, &placed));

        if elements.is_empty() {
            return None;
        }
        Some(Panel {
            name: field(page, "Name").unwrap_or("Console").to_string(),
            width,
            height,
            elements,
        })
    }

    /// Free-standing texts and those written onto an image.
    fn texts(&self, page_id: &str, placed: &HashMap<&str, PanelRect>) -> Vec<PanelElement> {
        let mut out = Vec::new();
        for text in self.list("TextInstance") {
            let Some(content) = field(text, "Text") else {
                continue;
            };
            let anchor = field(text, "AttachedToImageSetInstanceID").and_then(|id| placed.get(id));
            if anchor.is_none() && field(text, "DisplayPageID") != Some(page_id) {
                continue;
            }
            if field(text, "AttachedToImageSetInstanceID").is_some() && anchor.is_none() {
                continue; // attached to an image of another page
            }
            let style = field(text, "TextStyleID").and_then(|id| {
                self.list("TextStyle")
                    .iter()
                    .find(|s| field(s, "StyleID").or(field(s, "TextStyleID")) == Some(id))
            });
            let style_num = |name: &str, default: i32| -> i32 {
                style.and_then(|s| field_num(s, name)).unwrap_or(default)
            };
            let size = style_num("Font_SizePixels", 13) as f32;
            let color = [
                style_num("Colour_Red", 255).clamp(0, 255) as u8,
                style_num("Colour_Green", 255).clamp(0, 255) as u8,
                style_num("Colour_Blue", 255).clamp(0, 255) as u8,
            ];
            let mut x: i32 = field_num(text, "XPosPixels").unwrap_or(0);
            let mut y: i32 = field_num(text, "YPosPixels").unwrap_or(0);
            let mut w: i32 = field_num(text, "BoundingBoxWidthPixelsIfWordWrap").unwrap_or(0);
            let mut h: i32 = field_num(text, "BoundingBoxHeightPixelsIfWordWrap").unwrap_or(0);
            if let Some(anchor) = anchor {
                x += anchor.x;
                y += anchor.y;
                if w <= 0 {
                    w = anchor.w;
                }
                if h <= 0 {
                    h = anchor.h;
                }
            }
            if w <= 0 {
                w = (content.chars().count() as f32 * size * 0.6) as i32 + 4;
            }
            if h <= 0 {
                h = (size * 1.4) as i32;
            }
            let rect = PanelRect::new(x, y, w, h);
            out.push(PanelElement::Label(PanelLabel {
                rect,
                image: None,
                plate: false,
                text: Some(PanelText {
                    text: content.to_string(),
                    rect,
                    color,
                    size,
                    wrap: w,
                }),
            }));
        }
        out
    }
}

/// Reads the display pages. Returns `None` when the definition shows nothing.
pub(crate) fn build_display(organ: &Organ, refs: &DisplayRefs) -> Option<ConsoleGraphics> {
    let list = |name: &str| refs.extras.get(name).map(|v| v.as_slice()).unwrap_or(&[]);
    let general = list("_General").first();

    let mut sets: HashMap<&str, ImageSet> = HashMap::new();
    for set in list("ImageSet") {
        if let Some(id) = field(set, "ImageSetID") {
            sets.insert(
                id,
                ImageSet {
                    fields: set,
                    files: HashMap::new(),
                },
            );
        }
    }
    for element in list("ImageSetElement") {
        let (Some(set), Some(index), Some(file)) = (
            field(element, "ImageSetID").and_then(|id| sets.get_mut(id)),
            field_num::<u32>(element, "ImageIndexWithinSet"),
            field(element, "BitmapFilename"),
        ) else {
            continue;
        };
        set.files.insert(index, file);
    }

    let mut links: HashMap<&str, Vec<(&str, bool)>> = HashMap::new();
    for link in list("SwitchLinkage") {
        let (Some(source), Some(dest)) =
            (field(link, "SourceSwitchID"), field(link, "DestSwitchID"))
        else {
            continue;
        };
        // Only links that engage their destination when the source is
        // engaged pass a click on.
        if field(link, "EngageLinkActionCode").unwrap_or("1") != "1"
            || field(link, "SourceSwitchLinkIfEngaged") == Some("N")
        {
            continue;
        }
        links
            .entry(source)
            .or_default()
            .push((dest, field(link, "ConditionSwitchID").is_some()));
    }

    let mut switch_combination: HashMap<&str, usize> = HashMap::new();
    for combination in list("Combination") {
        let (Some(id), Some(switch)) = (
            field(combination, "CombinationID"),
            field(combination, "ActivatingSwitchID"),
        ) else {
            continue;
        };
        if let Some(index) = organ.combinations.iter().position(|c| c.id == id) {
            switch_combination.insert(switch, index);
        }
    }

    let mut builder = Builder {
        organ,
        refs,
        locator: ImageLocator::new(&organ.base_path),
        sets,
        links,
        switch_combination,
        switch_names: list("Switch")
            .iter()
            .filter_map(|s| Some((field(s, "SwitchID")?, field(s, "Name")?)))
            .collect(),
        capture_switch: general.and_then(|g| field(g, "SpecialObjects_MasterCaptureSwitchID")),
    };

    let width: i32 = general
        .and_then(|g| field_num(g, "Display_ConsoleScreenWidthPixels"))
        .unwrap_or(1024);
    let height: i32 = general
        .and_then(|g| field_num(g, "Display_ConsoleScreenHeightPixels"))
        .unwrap_or(768);
    let default_page = general.and_then(|g| field(g, "SpecialObjects_DefaultDisplayPageID"));

    let mut pages: Vec<&Fields> = list("DisplayPage").iter().collect();
    pages.sort_by_key(|p| numeric(field(p, "PageID").unwrap_or("")));
    let mut panels = Vec::new();
    let mut default_panel = 0;
    for page in pages {
        if let Some(panel) = builder.page(page, width.max(1), height.max(1)) {
            if field(page, "PageID") == default_page {
                default_panel = panels.len();
            }
            panels.push(panel);
        }
    }
    if panels.is_empty() {
        return None;
    }
    Some(ConsoleGraphics {
        panels,
        default_panel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::{Combination, CombinationKind, Enclosure, Manual, Stop};
    use crate::test_support::TempDir;

    fn png(dir: &TempDir, name: &str, width: u32, height: u32) {
        let path = dir
            .path()
            .join("OrganInstallationPackages/000042/Images")
            .join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbaImage::new(width, height).save(path).unwrap();
    }

    fn row(values: &[(&str, &str)]) -> Fields {
        values
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// An image set with the given pictures (1 = engaged, 2 = disengaged).
    fn image_set(extras: &mut HashMap<String, Vec<Fields>>, id: &str, files: &[&str]) {
        extras.entry("ImageSet".to_string()).or_default().push(row(&[
            ("ImageSetID", id),
            ("InstallationPackageID", "42"),
            ("ClickableAreaLeftRelativeXPosPixels", "2"),
            ("ClickableAreaRightRelativeXPosPixels", "18"),
            ("ClickableAreaTopRelativeYPosPixels", "3"),
            ("ClickableAreaBottomRelativeYPosPixels", "27"),
        ]));
        for (i, file) in files.iter().enumerate() {
            extras
                .entry("ImageSetElement".to_string())
                .or_default()
                .push(row(&[
                    ("ImageSetID", id),
                    ("ImageIndexWithinSet", &(i + 1).to_string()),
                    ("BitmapFilename", &format!("images/{}", file)),
                ]));
        }
    }

    fn instance(
        extras: &mut HashMap<String, Vec<Fields>>,
        id: &str,
        set: &str,
        page: &str,
        layer: &str,
        x: &str,
        y: &str,
    ) {
        extras
            .entry("ImageSetInstance".to_string())
            .or_default()
            .push(row(&[
                ("ImageSetInstanceID", id),
                ("ImageSetID", set),
                ("DefaultImageIndexWithinSet", "1"),
                ("DisplayPageID", page),
                ("ScreenLayerNumber", layer),
                ("LeftXPosPixels", x),
                ("TopYPosPixels", y),
            ]));
    }

    fn switch(extras: &mut HashMap<String, Vec<Fields>>, id: &str, name: &str, instance: &str) {
        extras.entry("Switch".to_string()).or_default().push(row(&[
            ("SwitchID", id),
            ("Name", name),
            ("Clickable", "Y"),
            ("Disp_ImageSetInstanceID", instance),
            ("Disp_ImageSetIndexEngaged", "1"),
            ("Disp_ImageSetIndexDisengaged", "2"),
        ]));
    }

    fn link(extras: &mut HashMap<String, Vec<Fields>>, source: &str, dest: &str, condition: Option<&str>) {
        let mut fields = row(&[
            ("SourceSwitchID", source),
            ("DestSwitchID", dest),
            ("EngageLinkActionCode", "1"),
        ]);
        if let Some(condition) = condition {
            fields.insert("ConditionSwitchID".to_string(), condition.to_string());
        }
        extras.entry("SwitchLinkage".to_string()).or_default().push(fields);
    }

    fn buttons(panel: &Panel) -> HashMap<String, PanelButton> {
        panel
            .elements
            .iter()
            .filter_map(|e| match e {
                PanelElement::Button(b) => Some((b.name.clone(), b.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reads_display_pages() {
        let dir = TempDir::new("hw-display");
        for (name, w, h) in [
            ("on.png", 20, 30),
            ("off.png", 20, 30),
            ("back.png", 64, 48),
            ("key.png", 10, 40),
            ("key_down.png", 10, 40),
            ("sharp.png", 6, 25),
            ("sharp_down.png", 6, 25),
            ("shoe1.png", 30, 60),
            ("shoe2.png", 30, 60),
            ("shoe3.png", 30, 60),
        ] {
            png(&dir, name, w, h);
        }
        let organ = Organ {
            base_path: dir.path().to_path_buf(),
            stops: vec![
                Stop {
                    // The loader put the division in front of the name.
                    name: "Gt Principal 8".to_string(),
                    id_str: "1".to_string(),
                    ..Default::default()
                },
                Stop {
                    name: "Flute 4".to_string(),
                    id_str: "2".to_string(),
                    ..Default::default()
                },
            ],
            manuals: vec![Manual {
                id: "1".to_string(),
                name: "Great".to_string(),
                ..Default::default()
            }],
            enclosures: vec![Enclosure {
                id: "1".to_string(),
                name: "Swell".to_string(),
                min_level: 0.3,
                ..Default::default()
            }],
            combinations: vec![Combination {
                id: "7".to_string(),
                name: "Tutti".to_string(),
                kind: CombinationKind::General,
                elements: vec![(ConsoleElement::Stop(0), true)],
            }],
            ..Default::default()
        };

        let mut extras: HashMap<String, Vec<Fields>> = HashMap::new();
        extras.insert(
            "_General".to_string(),
            vec![row(&[
                ("Display_ConsoleScreenWidthPixels", "640"),
                ("Display_ConsoleScreenHeightPixels", "480"),
                ("SpecialObjects_DefaultDisplayPageID", "2"),
                ("SpecialObjects_MasterCaptureSwitchID", "900"),
            ])],
        );
        extras.insert(
            "DisplayPage".to_string(),
            vec![
                row(&[("PageID", "2"), ("Name", "Console")]),
                row(&[("PageID", "1"), ("Name", "Stops")]),
                row(&[("PageID", "3"), ("Name", "Unused")]),
            ],
        );
        image_set(&mut extras, "10", &["on.png", "off.png"]);
        image_set(&mut extras, "11", &["back.png"]);
        image_set(&mut extras, "12", &["key_down.png", "key.png"]);
        image_set(&mut extras, "13", &["sharp_down.png", "sharp.png"]);
        image_set(&mut extras, "14", &["shoe1.png", "shoe2.png", "shoe3.png"]);

        // Page 2: a tiled background below everything, then the controls.
        instance(&mut extras, "100", "10", "2", "5", "50", "60"); // principal
        instance(&mut extras, "101", "10", "2", "5", "80", "60"); // programmable
        instance(&mut extras, "102", "10", "2", "5", "110", "60"); // tutti
        instance(&mut extras, "103", "10", "2", "5", "140", "60"); // set
        instance(&mut extras, "104", "10", "2", "5", "170", "60"); // lamp
        instance(&mut extras, "105", "10", "2", "5", "200", "60"); // acts on two stops
        extras.get_mut("ImageSetInstance").unwrap().push(row(&[
            ("ImageSetInstanceID", "1"),
            ("ImageSetID", "11"),
            ("DefaultImageIndexWithinSet", "1"),
            ("DisplayPageID", "2"),
            ("ScreenLayerNumber", "1"),
            ("LeftXPosPixels", "0"),
            ("TopYPosPixels", "0"),
            ("RightXPosPixelsIfTiling", "640"),
            ("BottomYPosPixelsIfTiling", "480"),
        ]));
        instance(&mut extras, "110", "12", "2", "6", "300", "400"); // key placed by hand
        instance(&mut extras, "120", "14", "2", "5", "500", "300"); // swell pedal
        // Page 1: the twin of the principal, with a misspelt name.
        instance(&mut extras, "200", "10", "1", "5", "10", "10");

        switch(&mut extras, "1", "Principal 8", "100");
        switch(&mut extras, "2", "Free combination 1: Flute 4", "101");
        switch(&mut extras, "3", "Tutti", "102");
        switch(&mut extras, "4", "Setter", "103");
        switch(&mut extras, "5", "Lamp", "104");
        extras.get_mut("Switch").unwrap().last_mut().unwrap().insert("Clickable".into(), "N".into());
        extras.get_mut("Switch").unwrap().last_mut().unwrap().insert("DefaultToEngaged".into(), "Y".into());
        switch(&mut extras, "6", "Both", "105");
        switch(&mut extras, "7", "Key C", "110");
        switch(&mut extras, "20", "Principal", "200");

        // 1 -> 51 (under a condition) -> 81, which controls the stop.
        link(&mut extras, "1", "51", Some("78"));
        link(&mut extras, "51", "81", None);
        link(&mut extras, "20", "1", None);
        // The programmable switch also reaches a stop, but only under a
        // condition and under another name.
        link(&mut extras, "2", "82", Some("62"));
        link(&mut extras, "3", "70", None);
        link(&mut extras, "4", "900", None);
        link(&mut extras, "6", "81", None);
        link(&mut extras, "6", "82", None);
        // A link that disengages its destination passes no click on.
        extras.get_mut("SwitchLinkage").unwrap().push(row(&[
            ("SourceSwitchID", "5"),
            ("DestSwitchID", "81"),
            ("EngageLinkActionCode", "2"),
        ]));

        extras.insert(
            "Combination".to_string(),
            vec![row(&[("CombinationID", "7"), ("ActivatingSwitchID", "70")])],
        );
        extras.insert(
            "KeyboardKey".to_string(),
            vec![row(&[
                ("KeyboardID", "1"),
                ("SwitchID", "7"),
                ("NormalMIDINoteNumber", "36"),
            ])],
        );
        // The pedal on screen moves the shutters through another control.
        extras.insert(
            "ContinuousControl".to_string(),
            vec![row(&[("ControlID", "1"), ("Name", "Pedal"), ("ImageSetInstanceID", "120")])],
        );
        extras.insert(
            "ContinuousControlLinkage".to_string(),
            vec![row(&[("SourceControlID", "1"), ("DestControlID", "9")])],
        );
        extras.insert(
            "Enclosure".to_string(),
            vec![row(&[("EnclosureID", "1"), ("ShutterPositionContinuousControlID", "9")])],
        );
        extras.insert(
            "ContinuousControlImageSetStage".to_string(),
            vec![
                row(&[("ImageSetID", "14"), ("HighestContinuousControlValue", "127"), ("ImageSetIndex", "3")]),
                row(&[("ImageSetID", "14"), ("HighestContinuousControlValue", "40"), ("ImageSetIndex", "1")]),
                row(&[("ImageSetID", "14"), ("HighestContinuousControlValue", "80"), ("ImageSetIndex", "2")]),
            ],
        );
        // A keyboard that generates its keys: C, C sharp, D.
        extras.insert(
            "Keyboard".to_string(),
            vec![row(&[
                ("KeyboardID", "1"),
                ("KeyGen_GenerateKeysAutomatically", "Y"),
                ("KeyGen_NumberOfKeys", "3"),
                ("KeyGen_MIDINoteNumberOfFirstKey", "48"),
                ("KeyGen_KeyImageSetID", "1"),
                ("KeyGen_DisplayPageID", "1"),
                ("KeyGen_DispKeyboardLeftXPos", "100"),
                ("KeyGen_DispKeyboardTopYPos", "200"),
            ])],
        );
        extras.insert(
            "KeyImageSet".to_string(),
            vec![row(&[
                ("KeyImageSetID", "1"),
                ("KeyShapeImageSetID_CF", "12"),
                ("KeyShapeImageSetID_Sharp", "13"),
                ("KeyShapeImageSetID_LastKeyDG", "12"),
                ("ImageIndexWithinImageSets_Engaged", "1"),
                ("ImageIndexWithinImageSets_Disengaged", "2"),
                ("HorizSpacingPixels_LeftOfCFSharpFromLeftOfCF", "7"),
                ("HorizSpacingPixels_LeftOfDGFromLeftOfCFSharp", "4"),
            ])],
        );

        let switch_element = HashMap::from([
            ("81".to_string(), ConsoleElement::Stop(0)),
            ("82".to_string(), ConsoleElement::Stop(1)),
        ]);
        let manual_index = HashMap::from([("1".to_string(), 0usize)]);
        let refs = DisplayRefs {
            extras: &extras,
            switch_element: &switch_element,
            network: None,
            manual_index: &manual_index,
            enclosure_index: HashMap::from([("1".to_string(), 0usize)]),
        };
        let graphics = build_display(&organ, &refs).unwrap();

        // Pages in the order of their ids; the empty one is left out.
        let names: Vec<&str> = graphics.panels.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Stops", "Console"]);
        assert_eq!(graphics.default_panel, 1);
        let console = &graphics.panels[1];
        assert_eq!((console.width, console.height), (640, 480));

        // The lowest layer comes first, repeated over its whole area.
        let PanelElement::Image(background) = &console.elements[0] else {
            panic!("background expected first");
        };
        assert_eq!(background.rect, PanelRect::new(0, 0, 640, 480));
        assert!(background.image.path.ends_with("Images/back.png"));

        let buttons = buttons(console);
        let principal = &buttons["Principal 8"];
        assert_eq!(principal.rect, PanelRect::new(50, 60, 20, 30));
        assert_eq!(principal.hit, PanelRect::new(52, 63, 16, 24));
        assert_eq!(principal.target, PanelTarget::Elements(vec![ConsoleElement::Stop(0)]));
        assert!(principal.image_on.as_ref().unwrap().path.ends_with("Images/on.png"));
        assert!(principal.image_off.as_ref().unwrap().path.ends_with("Images/off.png"));
        assert_eq!(
            buttons["Free combination 1: Flute 4"].target,
            PanelTarget::Fixed(false)
        );
        assert_eq!(buttons["Tutti"].target, PanelTarget::Combination(0));
        assert_eq!(buttons["Setter"].target, PanelTarget::Set);
        assert_eq!(buttons["Lamp"].target, PanelTarget::Fixed(true));
        assert_eq!(buttons["Both"].target, PanelTarget::Fixed(false));

        let keyboard = console
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Keyboard(k) => Some(k),
                _ => None,
            })
            .unwrap();
        assert_eq!(keyboard.manual, 0);
        assert_eq!(keyboard.keys.len(), 1);
        assert_eq!(keyboard.keys[0].note, 36);
        assert_eq!(keyboard.keys[0].rect, PanelRect::new(300, 400, 10, 40));
        assert!(keyboard.keys[0].image_on.as_ref().unwrap().path.ends_with("key_down.png"));

        let pedal = console
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Enclosure(e) => Some(e),
                _ => None,
            })
            .unwrap();
        assert_eq!(pedal.enclosure, Some(0));
        assert_eq!(pedal.rect, PanelRect::new(500, 300, 30, 60));
        let frames: Vec<_> = pedal
            .frames
            .iter()
            .map(|f| f.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(frames, ["shoe1.png", "shoe2.png", "shoe3.png"]);

        // The twin on the other page is the same stop, whatever it is called.
        let stops = &graphics.panels[0];
        assert_eq!(
            self::buttons(stops)["Principal"].target,
            PanelTarget::Elements(vec![ConsoleElement::Stop(0)])
        );
        let generated = stops
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Keyboard(k) => Some(k),
                _ => None,
            })
            .unwrap();
        let keys: Vec<(u8, bool, PanelRect)> =
            generated.keys.iter().map(|k| (k.note, k.sharp, k.rect)).collect();
        assert_eq!(
            keys,
            vec![
                (48, false, PanelRect::new(100, 200, 10, 40)),
                (49, true, PanelRect::new(107, 200, 6, 25)),
                (50, false, PanelRect::new(111, 200, 10, 40)),
            ]
        );
    }

    #[test]
    fn a_definition_without_pages_has_no_graphics() {
        let extras: HashMap<String, Vec<Fields>> = HashMap::new();
        let refs = DisplayRefs {
            extras: &extras,
            switch_element: &HashMap::new(),
            network: None,
            manual_index: &HashMap::new(),
            enclosure_index: HashMap::new(),
        };
        assert_eq!(build_display(&Organ::default(), &refs), None);
    }
}
