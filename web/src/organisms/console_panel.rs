//! Organ mode: the console as the organ definition draws it.

use crate::atoms::tile::{Look, Tile};
use crate::organisms::learn_menu::open_learn_menu;
use crate::shared::api;
use crate::shared::api::{
    PanelButton, PanelElement, PanelEnclosure, PanelKeyboard, PanelText, Panels, Rect,
};
use crate::shared::connection::{operate, operate_quietly};
use crate::shared::panel_logic::{Fingers, Key, KeyChange, PanelState, find_learnable};
use crate::shared::store::store;
use leptos::ev;
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use web_sys::ResizeObserver;

const MIN_HEIGHT_PX: f64 = 240.0;
/// More than the padding of the page, otherwise the panel makes a scrollbar
/// that makes it smaller again.
const MARGIN_PX: f64 = 28.0;

fn place(rect: Rect) -> String {
    let [left, top, width, height] = rect;
    format!("left:{left}px;top:{top}px;width:{width}px;height:{height}px;")
}

const PICTURE: &str = "pointer-events-none absolute top-0 left-0 size-full max-w-none";

// Stand-ins for definitions that rely on built-in artwork. They are drawn
// with shadows: a border would shift the text inside.
const KNOB: &str = "rounded-full bg-[#eee8d6] shadow-[inset_0_0_0_3px_#3c2818,0_2px_3px_#00000073] data-on:bg-[#ffecaa] data-on:shadow-[inset_0_0_0_3px_#e69628,0_2px_3px_#00000073]";
const PISTON: &str = "rounded-full bg-[#d6d0c4] shadow-[inset_0_0_0_3px_#3c2818,0_2px_3px_#00000073] data-on:bg-[#ffecaa] data-on:shadow-[inset_0_0_0_3px_#e69628,0_2px_3px_#00000073]";
const KEY: &str =
    "rounded-[1px] bg-[#f0ece0] shadow-[inset_0_0_0_1px_#32281e] data-on:bg-[#e69628]";
const SHARP: &str =
    "rounded-[1px] bg-[#1c1816] shadow-[inset_0_0_0_1px_#32281e] data-on:bg-[#e69628]";
const PLATE: &str = "rounded-[2px] bg-[#e8dec4] shadow-[inset_0_0_0_1px_#5a4628]";
const SHOE: &str = "rounded-[3px] bg-[#282422] shadow-[inset_0_0_0_1px_#786e64]";

fn picture(url: Option<String>, class: &'static str) -> impl IntoView {
    url.map(
        |url| view! { <img class=format!("{PICTURE} {class}") src=url alt="" draggable="false" /> },
    )
}

/// `origin` is the place of the element that the text belongs to.
fn text_of(text: Option<PanelText>, origin: Rect) -> impl IntoView {
    text.map(|text| {
        let [left, top, width, height] = text.rect;
        let [red, green, blue] = text.color;
        let style = format!(
            "{}color:rgb({red},{green},{blue});font-size:{}px;",
            place([left - origin[0], top - origin[1], width, height]),
            text.size
        );
        view! {
            <div class="pointer-events-none absolute flex items-center justify-center text-center leading-[1.1]" style=style>
                <span style=format!("max-width:{}px", text.wrap)>{text.text}</span>
            </div>
        }
    })
}

/// A button or a key: both of its pictures are loaded at once, so that it
/// doesn't flicker when it changes. `shape` is drawn if it has none.
fn switch_picture(
    rect: Rect,
    on_url: Option<String>,
    off_url: Option<String>,
    text: Option<PanelText>,
    shape: &'static str,
    is_on: impl Fn() -> bool + Send + Sync + 'static,
) -> impl IntoView {
    let on_url = on_url.or_else(|| off_url.clone());
    let off_url = off_url.or_else(|| on_url.clone());
    let shape = if on_url.is_some() { "" } else { shape };
    view! {
        <div class=format!("group absolute {shape}") data-on=is_on style=place(rect)>
            {picture(off_url, "group-data-on:invisible")}
            {picture(on_url, "invisible group-data-on:visible")}
            {text_of(text, rect)}
        </div>
    }
}

/// The area of a swell pedal: dragging up opens it. A slider that is wider
/// than high goes from left to right.
fn swell_area(hit: Rect, name: String, index: usize) -> impl IntoView {
    #[derive(Clone, Copy, Default)]
    struct Drag {
        is_dragging: bool,
        is_sending: bool,
        wanted: Option<f64>,
    }
    let node = NodeRef::<html::Div>::new();
    let drag = StoredValue::new(Drag::default());
    // One request at a time, and only the newest position.
    let send = move || {
        if drag.get_value().is_sending {
            return;
        }
        drag.update_value(|drag| drag.is_sending = true);
        spawn_local(async move {
            while let Some(position) = drag.try_update_value(|drag| drag.wanted.take()).flatten() {
                // The next movement tries again.
                let _ = operate_quietly(
                    json!({ "action": "set_enclosure", "index": index, "position": position }),
                )
                .await;
            }
            drag.try_update_value(|drag| drag.is_sending = false);
        });
    };
    let follow = move |event: &ev::PointerEvent| {
        let Some(area) = node
            .get_untracked()
            .filter(|_| drag.get_value().is_dragging)
        else {
            return;
        };
        let area = area.get_bounding_client_rect();
        let along = if area.width() > 2.0 * area.height() {
            (event.client_x() as f64 - area.left()) / area.width().max(1.0)
        } else {
            1.0 - (event.client_y() as f64 - area.top()) / area.height().max(1.0)
        };
        drag.update_value(|drag| drag.wanted = Some(along.clamp(0.0, 1.0)));
        send();
    };
    let stop = move |_| drag.update_value(|drag| drag.is_dragging = false);
    view! {
        <div
            node_ref=node
            class="absolute cursor-pointer touch-none [-webkit-touch-callout:none]"
            style=place(hit)
            title=name
            on:pointerdown=move |event: ev::PointerEvent| {
                if event.pointer_type() == "mouse" && event.button() != 0 {
                    return;
                }
                event.prevent_default();
                if let Some(area) = node.get_untracked() {
                    let _ = area.set_pointer_capture(event.pointer_id());
                }
                drag.update_value(|drag| drag.is_dragging = true);
                follow(&event);
            }
            on:pointermove=move |event: ev::PointerEvent| follow(&event)
            on:pointerup=stop
            on:pointercancel=stop
        ></div>
    }
}

fn key_at(x: i32, y: i32) -> Option<Key> {
    let area = document()
        .element_from_point(x as f32, y as f32)?
        .closest("[data-note]")
        .ok()
        .flatten()?;
    let number = |name: &str| area.get_attribute(name)?.parse::<usize>().ok();
    Some((number("data-manual")?, number("data-note")? as u8))
}

/// Scales the panel to the width of the page and the height of the window.
/// Returns the scale, the offset from the left and the height of the stage.
fn fit(width: f64, height: f64, (room_width, room_height): (f64, f64)) -> (f64, f64, f64) {
    let is_low = room_height < MIN_HEIGHT_PX;
    let scale = (room_width / width).min(if is_low { MIN_HEIGHT_PX } else { room_height } / height);
    // In a low window the page always scrolls, for the same reason as the margin.
    let stage_height = (height * scale).max(if is_low { MIN_HEIGHT_PX } else { 0.0 });
    (scale, (room_width - width * scale) / 2.0, stage_height)
}

#[component]
pub fn ConsolePanel(panels: Arc<Panels>, index: usize) -> impl IntoView {
    let s = store();
    let Some(panel) = panels.panels.get(index).cloned() else {
        return ().into_any();
    };
    let organ = api::encode(panels.organ_id.as_deref().unwrap_or_default());
    let url = move |image: usize| format!("/console/panels/image/{image}?o={organ}");
    let state = Memo::new(move |_| {
        let tremulants = s.tremulants.get().unwrap_or_default();
        s.console.with(|console| {
            console
                .as_ref()
                .map(|c| PanelState::of(c, &tremulants))
                .unwrap_or_default()
        })
    });

    // ----- Keys held down here -----
    let fingers = StoredValue::new(Fingers::default());
    let held = RwSignal::new(HashSet::<Key>::new());
    let place_finger = move |finger: i32, key: Option<Key>| {
        let Some(KeyChange { released, pressed }) =
            fingers.try_update_value(|fingers| fingers.place(finger, key))
        else {
            return;
        };
        for (key, on) in [(released, false), (pressed, true)] {
            if let Some((manual, note)) = key {
                spawn_local(async move {
                    let _ = api::console_key(manual, note, on).await;
                });
            }
        }
        if let Some(now) = fingers.try_with_value(Fingers::held) {
            held.try_set(now);
        }
    };
    let release_all = move || {
        for finger in fingers.try_with_value(Fingers::fingers).unwrap_or_default() {
            place_finger(finger, None);
        }
    };
    let is_down = move |finger: i32| fingers.with_value(|fingers| fingers.is_down(finger));
    let listeners = [
        window_event_listener(ev::pointermove, move |event| {
            // Sliding moves on to the next key.
            if is_down(event.pointer_id())
                && let Some(key) = key_at(event.client_x(), event.client_y())
            {
                place_finger(event.pointer_id(), Some(key));
            }
        }),
        window_event_listener(ev::pointerup, move |event| {
            place_finger(event.pointer_id(), None)
        }),
        window_event_listener(ev::pointercancel, move |event| {
            place_finger(event.pointer_id(), None)
        }),
        window_event_listener(ev::blur, move |_| release_all()),
    ];
    on_cleanup(move || {
        listeners.into_iter().for_each(WindowListenerHandle::remove);
        release_all();
    });

    // ----- Size -----
    let stage = NodeRef::<html::Div>::new();
    let room = RwSignal::new((0.0, 0.0));
    let measure = move || {
        if let Some(stage) = stage.get_untracked() {
            let top = stage.get_bounding_client_rect().top() + window().scroll_y().unwrap_or(0.0);
            let height = window()
                .inner_height()
                .ok()
                .and_then(|h| h.as_f64())
                .unwrap_or(0.0);
            let bottom = s.footer_height.get_untracked() + MARGIN_PX;
            room.try_set((stage.client_width() as f64, height - top - bottom));
        }
    };
    Effect::new(move |_| {
        s.footer_height.track();
        measure();
    });
    let observer = StoredValue::new_local(None::<(ResizeObserver, Closure<dyn FnMut()>)>);
    Effect::new(move |_| {
        let Some(stage) = stage.get() else {
            return;
        };
        measure();
        let on_resize = Closure::<dyn FnMut()>::new(measure);
        if let Ok(resizes) = ResizeObserver::new(on_resize.as_ref().unchecked_ref()) {
            resizes.observe(&stage);
            observer.set_value(Some((resizes, on_resize)));
        }
    });
    let resize_listener = window_event_listener(ev::resize, move |_| measure());
    on_cleanup(move || {
        resize_listener.remove();
        if let Some(Some((resizes, _))) = observer.try_update_value(Option::take) {
            resizes.disconnect();
        }
    });
    let (width, height) = (panel.width, panel.height);
    let layout = Memo::new(move |_| fit(width, height, room.get()));

    // ----- What is drawn -----
    let draw = |element: &PanelElement| {
        match element.clone() {
        PanelElement::Fill { rect, color: [red, green, blue] } => {
            view! { <div class="absolute" style=format!("{}background:rgb({red},{green},{blue});", place(rect))></div> }.into_any()
        }
        PanelElement::Image { rect, image, offset } => {
            // As a background it repeats when the area is larger.
            let style = format!(
                "{}background-image:url(\"{}\");background-position:{}px {}px;",
                place(rect),
                url(image),
                -offset[0],
                -offset[1]
            );
            view! { <div class="absolute" style=style></div> }.into_any()
        }
        PanelElement::Button(PanelButton { rect, on, off, piston, target, text, .. }) => {
            let shape = if piston { PISTON } else { KNOB };
            let is_on = move || state.with(|state| state.is_on(&target));
            switch_picture(rect, on.map(&url), off.map(&url), text, shape, is_on).into_any()
        }
        PanelElement::Enclosure(PanelEnclosure { rect, frames, enclosure, text, .. }) => {
            let position = move || state.with(|state| state.position(enclosure));
            let count = frames.len();
            let shape = if count == 0 { SHOE } else { "" };
            view! {
                <div class=format!("absolute {shape}") style=place(rect)>
                    {frames
                        .into_iter()
                        .enumerate()
                        .map(|(frame, image)| {
                            let is_shown = move || (position() * (count - 1) as f64).round() as usize == frame;
                            view! { <img
                                    class=format!("{PICTURE} invisible data-shown:visible")
                                    data-shown=is_shown
                                    src=url(image)
                                    alt=""
                                    draggable="false"
                                /> }
                        })
                        .collect_view()}
                    {(count == 0)
                        .then(|| view! { <div class="absolute inset-x-[18%] bottom-[12%] max-h-[76%] rounded-[2px] bg-[#c89646]" style:height=move || format!("{}%", position() * 100.0)></div> })}
                    {text_of(text, rect)}
                </div>
            }
            .into_any()
        }
        PanelElement::Keyboard(PanelKeyboard { manual, mut keys }) => {
            // Keys with pictures fit each other in their order, others need
            // the sharps on top.
            if keys.iter().all(|key| key.on.is_none() && key.off.is_none()) {
                keys.sort_by_key(|key| key.sharp);
            }
            keys.into_iter()
                .map(|key| {
                    let id = (manual, key.note);
                    let is_on = move || held.with(|held| held.contains(&id)) || state.with(|state| state.held.contains(&id));
                    let shape = if key.sharp { SHARP } else { KEY };
                    switch_picture(key.rect, key.on.map(&url), key.off.map(&url), None, shape, is_on)
                })
                .collect_view()
                .into_any()
        }
        PanelElement::Label { rect, image, plate, text } => {
            let shape = if image.is_none() && plate { PLATE } else { "" };
            view! {
                <div class=format!("absolute {shape}") style=place(rect)>
                    {picture(image.map(&url), "")}
                    {text_of(text, rect)}
                </div>
            }
            .into_any()
        }
        PanelElement::Unknown => ().into_any(),
    }
    };

    // ----- What reacts to the pointer: it lies above everything drawn -----
    let key_areas = |keyboard: &PanelKeyboard, sharp: bool| {
        let manual = keyboard.manual;
        keyboard
            .keys
            .iter()
            .filter(|key| key.sharp == sharp)
            .map(|key| {
                // Some organs leave gaps between the sensitive areas of their
                // keys; the whole width of the key is used instead.
                let style = place([key.rect[0], key.hit[1], key.rect[2], key.hit[3]]);
                view! { <div class="absolute cursor-pointer touch-none [-webkit-touch-callout:none]" style=style data-manual=manual data-note=key.note></div> }
            })
            .collect_view()
    };
    let area = |element: &PanelElement| match element {
        PanelElement::Button(button)
            if !matches!(button.target, api::PanelTarget::Fixed { .. }) =>
        {
            let [left, top, ..] = button.hit;
            let style = if button.radius > 0.0 {
                format!(
                    "{}border-radius:50%;",
                    place([left, top, 2.0 * button.radius, 2.0 * button.radius])
                )
            } else {
                place(button.hit)
            };
            let (tapped, pressed, shown) = (
                button.target.clone(),
                button.target.clone(),
                button.target.clone(),
            );
            let tap = move |_| operate(state.with_untracked(|state| state.actions(&tapped)));
            let long = move |_| {
                let learnable = s
                    .console
                    .with_untracked(|c| c.as_ref().and_then(|c| find_learnable(c, &pressed)));
                if let Some(learnable) = learnable {
                    open_learn_menu(learnable);
                }
            };
            view! {
                <Tile
                    look=Look::Invisible
                    class="absolute"
                    style=style
                    title=button.name.clone()
                    label=button.name.clone()
                    active=Signal::derive(move || state.with(|state| state.is_on(&shown)))
                    on_tap=Callback::new(tap)
                    on_long=Some(Callback::new(long))
                />
            }
            .into_any()
        }
        PanelElement::Enclosure(PanelEnclosure {
            hit,
            name,
            enclosure: Some(index),
            ..
        }) => swell_area(*hit, name.clone(), *index).into_any(),
        PanelElement::Keyboard(keyboard) => key_areas(keyboard, false).into_any(),
        _ => ().into_any(),
    };
    let sharps = |element: &PanelElement| match element {
        PanelElement::Keyboard(keyboard) => Some(key_areas(keyboard, true)),
        _ => None,
    };

    view! {
        <div class="relative w-full overflow-hidden rounded-lg bg-[#181412]" node_ref=stage style:height=move || format!("{}px", layout.get().2)>
            <div
                class="absolute top-0 left-0 origin-top-left overflow-hidden select-none"
                style=format!("width:{width}px;height:{height}px;")
                style:transform=move || {
                    let (scale, left, _) = layout.get();
                    format!("translate({left}px, 0) scale({scale})")
                }
                on:pointerdown=move |event: ev::PointerEvent| {
                    if event.pointer_type() == "mouse" && event.button() != 0 {
                        return;
                    }
                    if let Some(key) = key_at(event.client_x(), event.client_y()) {
                        event.prevent_default();
                        place_finger(event.pointer_id(), Some(key));
                    }
                }
            >
                {panel.elements.iter().map(draw).collect_view()}
                {panel.elements.iter().map(area).collect_view()}
                {panel.elements.iter().filter_map(sharps).collect_view()}
            </div>
        </div>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_fits_the_width_or_the_height() {
        // Limited by the width.
        assert_eq!(fit(1000.0, 500.0, (500.0, 800.0)), (0.5, 0.0, 250.0));
        // Limited by the height, and centred.
        assert_eq!(fit(1000.0, 500.0, (1000.0, 250.0)), (0.5, 250.0, 250.0));
        // A low window gets a panel that is worth looking at.
        assert_eq!(fit(1000.0, 500.0, (1000.0, 100.0)), (0.48, 260.0, 240.0));
    }
}
