use crate::shared::keys::{DrawnKey, list_keys};
use crate::shared::played_keys::set_played_keys;
use leptos::ev;
use leptos::prelude::*;
use std::collections::{HashMap, HashSet};
use wasm_bindgen::JsCast;
use web_sys::Element;

const HEIGHT: f64 = 10.0;
const SHARP_COLOR: &str = "#1b1d22";

/// The key of this keyboard that a finger is on.
fn find_note(event: &ev::PointerEvent) -> Option<u8> {
    let picture: Element = event.current_target()?.dyn_into().ok()?;
    let key = document().element_from_point(event.client_x() as f32, event.client_y() as f32)?;
    let key = Some(key).filter(|key| picture.contains(Some(key)))?;
    key.get_attribute("data-note")?.parse().ok()
}

/// A keyboard that can be played. The color is that of the held keys.
#[component]
pub fn KeyboardPicture(
    manual: usize,
    first_note: u8,
    key_count: u8,
    is_pedal: bool,
    color: &'static str,
    /// Notes that are held anywhere.
    #[prop(into)]
    held: Signal<Vec<u8>>,
) -> impl IntoView {
    // All fingers that are down, also those that have left the keys
    let fingers = StoredValue::new(HashMap::<i32, Option<u8>>::new());
    let played = RwSignal::new(HashSet::<u8>::new());
    let update = move || {
        let Some(now) = fingers.try_with_value(|fingers| {
            let notes = fingers.values().flatten();
            notes.copied().collect::<HashSet<u8>>()
        }) else {
            return;
        };
        if played.try_get_untracked().as_ref() != Some(&now) {
            set_played_keys(manual, now.clone());
            played.try_set(now);
        }
    };
    let release_all = move || {
        fingers.try_update_value(HashMap::clear);
        update();
    };
    let lift = move |event: ev::PointerEvent| {
        let finger = event.pointer_id();
        if fingers
            .try_update_value(|fingers| fingers.remove(&finger))
            .flatten()
            .is_some()
        {
            update();
        }
    };
    let press = move |event: ev::PointerEvent| {
        if event.button() != 0 {
            return;
        }
        let picture = event
            .current_target()
            .and_then(|target| target.dyn_into::<Element>().ok());
        if let Some(picture) = picture {
            let _ = picture.set_pointer_capture(event.pointer_id());
        }
        fingers.update_value(|fingers| {
            fingers.insert(event.pointer_id(), find_note(&event));
        });
        update();
    };
    let slide = move |event: ev::PointerEvent| {
        let finger = event.pointer_id();
        if fingers.with_value(|fingers| fingers.contains_key(&finger)) {
            let note = find_note(&event);
            fingers.update_value(|fingers| {
                fingers.insert(finger, note);
            });
            update();
        }
    };
    let blur = window_event_listener(ev::blur, move |_| release_all());
    // A picture that disappears under a finger never hears that it was lifted
    on_cleanup(move || {
        blur.remove();
        release_all();
    });

    let (mut keys, width) = list_keys(first_note, key_count);
    // The sharps are drawn last because they lie on top.
    keys.sort_by_key(|key| key.is_sharp);
    let gap = if is_pedal { 0.3 } else { 0.0 };
    let sharp_width = if is_pedal { 0.5 } else { 0.6 };
    let natural_color = if is_pedal { "#c39a6b" } else { "#e9ebef" };
    // Dark wood: black would vanish against the dark theme, as nothing lies behind these
    let sharp_color = if is_pedal { "#5f4128" } else { SHARP_COLOR };
    let size = if is_pedal {
        "h-14 max-w-2xl"
    } else {
        "h-16 max-w-5xl"
    };
    let key = move |key: DrawnKey| {
        let note = key.note;
        let is_held = Memo::new(move |_| {
            held.with(|held| held.contains(&note)) || played.with(|played| played.contains(&note))
        });
        let (x, key_width, height, rest) = if key.is_sharp {
            (
                key.position - sharp_width / 2.0,
                sharp_width,
                HEIGHT * 0.6,
                sharp_color,
            )
        } else {
            (key.position + gap / 2.0, 1.0 - gap, HEIGHT, natural_color)
        };
        view! {
            <rect
                data-manual=manual
                data-note=note
                data-held=move || is_held.get().to_string()
                x=x
                y="0"
                width=key_width
                height=height
                fill=move || if is_held.get() { color } else { rest }
                stroke=SHARP_COLOR
                stroke-width="1"
                vector-effect="non-scaling-stroke"
            ></rect>
        }
    };
    view! {
        <svg
            aria-hidden="true"
            viewBox=format!("0 0 {width} {HEIGHT}")
            preserveAspectRatio="none"
            class=format!("block w-full cursor-pointer touch-pan-y rounded-sm select-none {size}")
            on:pointerdown=press
            on:pointermove=slide
            on:pointerup=lift
            on:pointercancel=lift
            on:lostpointercapture=lift
        >
            {keys.into_iter().map(key).collect_view()}
        </svg>
    }
}
