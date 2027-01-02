use leptos::prelude::*;
use leptos::{ev, html};
use std::time::Duration;

const LONG_PRESS_MS: u64 = 500;

const MAX_MOVE_PX: f64 = 8.0;

#[derive(Clone, Copy, Default)]
struct Press {
    timer: Option<TimeoutHandle>,
    was_long: bool,
    was_touch: bool,
    x: f64,
    y: f64,
}

/// A button that can be tapped, and pressed for long or clicked with the
/// right button. Works with several fingers at once: browsers only make a
/// click of the first finger, and others may be holding keys meanwhile.
#[component]
pub fn Tile(
    #[prop(into)] class: String,
    #[prop(into)] active: Signal<bool>,
    #[prop(into, optional)] title: MaybeProp<String>,
    #[prop(into, optional)] label: MaybeProp<String>,
    #[prop(into, optional)] style: String,
    on_tap: Callback<()>,
    #[prop(optional_no_strip)] on_long: Option<Callback<()>>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let node = NodeRef::<html::Button>::new();
    let press = StoredValue::new(Press::default());
    let cancel = move || {
        if let Some(timer) = press.get_value().timer {
            timer.clear();
        }
    };
    let long_press = move || {
        cancel();
        let mut state = press.get_value();
        // Touch screens report a long press as a right click, too.
        let Some(on_long) = on_long.filter(|_| !state.was_long) else {
            return;
        };
        state.was_long = true;
        press.set_value(state);
        on_long.run(());
    };

    view! {
        <button
            type="button"
            node_ref=node
            class=class
            style=style
            title=move || title.get()
            aria-label=move || label.get()
            aria-pressed=move || active.get().to_string()
            on:pointerdown=move |event: ev::PointerEvent| {
                cancel();
                let timer = (event.button() == 0)
                    .then(|| set_timeout_with_handle(long_press, Duration::from_millis(LONG_PRESS_MS)).ok())
                    .flatten();
                press.set_value(Press {
                    timer,
                    was_long: false,
                    was_touch: false,
                    x: event.client_x() as f64,
                    y: event.client_y() as f64,
                });
            }
            on:pointermove=move |event: ev::PointerEvent| {
                let state = press.get_value();
                let (dx, dy) = (event.client_x() as f64 - state.x, event.client_y() as f64 - state.y);
                if dx.hypot(dy) > MAX_MOVE_PX {
                    cancel();
                }
            }
            on:pointerup=move |event: ev::PointerEvent| {
                cancel();
                let mut state = press.get_value();
                if event.pointer_type() != "touch" || state.was_long {
                    return;
                }
                let under = document().element_from_point(event.client_x() as f32, event.client_y() as f32);
                let is_inside = node
                    .get_untracked()
                    .is_some_and(|button| button.contains(under.as_ref().map(|element| element.as_ref())));
                if !is_inside {
                    return;
                }
                state.was_touch = true;
                press.set_value(state);
                on_tap.run(());
            }
            // Otherwise the click of the same touch hits what the tap or the
            // long press has opened.
            on:touchend=move |event: ev::TouchEvent| {
                let state = press.get_value();
                if (state.was_touch || state.was_long) && event.cancelable() {
                    event.prevent_default();
                }
            }
            on:pointercancel=move |_| cancel()
            on:pointerleave=move |_| cancel()
            on:contextmenu=move |event: ev::MouseEvent| {
                event.prevent_default();
                long_press();
            }
            on:click=move |event: ev::MouseEvent| {
                // The click that ends a long press or a touch doesn't count.
                // Clicks of the keyboard have no detail.
                let state = press.get_value();
                if event.detail() == 0 || !(state.was_long || state.was_touch) {
                    on_tap.run(());
                }
            }
        >
            {children.map(|children| children())}
        </button>
    }
}
