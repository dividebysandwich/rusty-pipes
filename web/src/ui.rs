//! The building blocks of the pages.

use crate::connection::change_language;
use crate::store::{Status, store, t};
use crate::theme::{Theme, change_theme, is_dark};
use leptos::ev;
use leptos::html;
use leptos::prelude::*;
use std::time::Duration;

const LONG_PRESS_MS: u64 = 500;
const MAX_MOVE_PX: f64 = 8.0;
/// How long a slider keeps showing what was chosen while the server takes it over.
const SLIDER_HOLD_MS: u64 = 600;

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

/// A slider with its value next to it. `on_commit` gets the value when the
/// slider is let go.
#[component]
pub fn Slider(
    #[prop(into)] label: String,
    #[prop(into)] value: Signal<f64>,
    min: f64,
    max: f64,
    step: f64,
    #[prop(optional)] decimals: usize,
    #[prop(optional)] unit: &'static str,
    #[prop(into, optional)] disabled: Signal<bool>,
    on_commit: Callback<f64>,
) -> impl IntoView {
    let moved = RwSignal::new(None::<f64>);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let clear_timer = move || {
        if let Some(timer) = timer.get_value() {
            timer.clear();
        }
    };
    let shown = move || moved.get().unwrap_or_else(|| value.get());
    let parse = |event: &ev::Event| event_target_value(event).parse::<f64>().ok();
    on_cleanup(clear_timer);

    view! {
        <div class="slider">
            <input
                type="range"
                aria-label=label
                min=min
                // The saved value may be higher than the slider usually goes.
                max=move || max.max(value.get())
                step=step
                disabled=move || disabled.get()
                prop:value=shown
                on:input=move |event| {
                    clear_timer();
                    moved.set(parse(&event));
                }
                on:change=move |event| {
                    let Some(chosen) = parse(&event) else {
                        return;
                    };
                    clear_timer();
                    moved.set(Some(chosen));
                    timer.set_value(
                        set_timeout_with_handle(move || moved.set(None), Duration::from_millis(SLIDER_HOLD_MS)).ok(),
                    );
                    on_commit.run(chosen);
                }
            />
            <output>{move || format!("{:.*}{unit}", decimals, shown())}</output>
        </div>
    }
}

/// A selection list. `choices` are pairs of value and text.
#[component]
pub fn SelectBox(
    #[prop(into)] label: String,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] choices: Signal<Vec<(String, String)>>,
    on_select: Callback<String>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <select aria-label=label class=class disabled=move || disabled.get() on:change=move |event| on_select.run(event_target_value(&event))>
            {move || {
                choices
                    .get()
                    .into_iter()
                    .map(|(choice, text)| {
                        let is_selected = {
                            let choice = choice.clone();
                            move || value.get() == choice
                        };
                        view! {
                            <option value=choice prop:selected=is_selected>
                                {text}
                            </option>
                        }
                    })
                    .collect_view()
            }}
        </select>
    }
}

/// A selection list that only shows an icon.
#[component]
fn IconSelect(
    #[prop(into)] label: String,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] choices: Signal<Vec<(String, String)>>,
    on_select: Callback<String>,
    children: Children,
) -> impl IntoView {
    let title = label.clone();
    view! {
        <div class="icon-select" title=title>
            {children()}
            <SelectBox label=label value=value choices=choices on_select=on_select />
        </div>
    }
}

const SYSTEM_LANGUAGE: &str = "";

/// The language of the program and the theme of the page.
#[component]
fn Preferences() -> impl IntoView {
    let s = store();
    let (language, languages) = s
        .i18n
        .with_untracked(|i18n| {
            i18n.as_ref().map(|i18n| {
                let languages = i18n.languages.iter();
                (
                    i18n.language.clone(),
                    languages
                        .map(|l| (l.code.clone(), format!("{} {}", l.flag, l.native_name)))
                        .collect(),
                )
            })
        })
        .unwrap_or_else(|| (None, Vec::new()));
    let mut choices = vec![(SYSTEM_LANGUAGE.to_string(), t("language_system"))];
    choices.extend(languages);
    let themes = Theme::ALL
        .map(|theme| (theme.id().to_string(), t(&format!("theme_{}", theme.id()))))
        .to_vec();
    view! {
        <IconSelect
            label=t("language_title")
            value=language.unwrap_or_else(|| SYSTEM_LANGUAGE.to_string())
            choices=choices
            on_select=Callback::new(|code: String| {
                change_language(Some(code).filter(|code| code != SYSTEM_LANGUAGE))
            })
        >
            <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M4 6h10M9 3v3M12 6c-1 5-4 8-8 10M6 9c1 3 4 5 7 6M12 21l4.5-10L21 21M13.6 17.5h5.8" />
            </svg>
        </IconSelect>
        <IconSelect
            label=t("theme_title")
            value=Signal::derive(move || s.theme.get().id().to_string())
            choices=themes
            on_select=Callback::new(|id: String| change_theme(Theme::from_id(&id)))
        >
            <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d=move || if is_dark() { MOON } else { SUN } />
            </svg>
        </IconSelect>
    }
}

const MOON: &str = "M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5z";
const SUN: &str = "M12 8a4 4 0 1 0 0 8a4 4 0 1 0 0-8M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4";

/// A checkbox with its text.
#[component]
pub fn Checkbox(
    #[prop(into)] label: String,
    #[prop(into)] checked: Signal<bool>,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(into, optional)] title: String,
    #[prop(into, optional)] class: String,
    on_change: Callback<bool>,
) -> impl IntoView {
    view! {
        <label class=format!("check {class}") title=title class:disabled=move || disabled.get()>
            <input
                type="checkbox"
                prop:checked=move || checked.get()
                disabled=move || disabled.get()
                on:change=move |event| on_change.run(event_target_checked(&event))
            />
            <span>{label}</span>
        </label>
    }
}

#[component]
pub fn Card(#[prop(into, optional)] title: String, children: Children) -> impl IntoView {
    view! {
        <section class="card">
            {(!title.is_empty()).then(|| view! { <h3>{title}</h3> })}
            {children()}
        </section>
    }
}

/// A group of tiles under a small heading.
#[component]
pub fn TileGroup(#[prop(into)] title: String, children: Children) -> impl IntoView {
    view! {
        <div class="tile-group">
            <h4>{title}</h4>
            <div class="tiles">{children()}</div>
        </div>
    }
}

/// A dialog above the page. Without `on_close` it can't be closed by the user.
#[component]
pub fn Modal(
    #[prop(optional)] wide: bool,
    #[prop(optional)] on_close: Option<Callback<()>>,
    children: Children,
) -> impl IntoView {
    let backdrop = NodeRef::<html::Div>::new();
    // A click only closes the dialog if it began next to it: the one that
    // ends the touch which opened the dialog doesn't.
    let began_outside = StoredValue::new(false);
    let is_backdrop = move |target: Option<web_sys::EventTarget>| {
        backdrop
            .get_untracked()
            .is_some_and(|backdrop| target.is_some_and(|target| target == ****backdrop))
    };
    if let Some(on_close) = on_close {
        let listener = window_event_listener(ev::keydown, move |event| {
            if event.key() == "Escape" {
                on_close.run(());
            }
        });
        on_cleanup(move || listener.remove());
    }
    view! {
        <div
            class="modal"
            node_ref=backdrop
            on:pointerdown=move |event| began_outside.set_value(is_backdrop(event.target()))
            on:click=move |event| {
                let closes = began_outside.get_value() && is_backdrop(event.target());
                began_outside.set_value(false);
                if let Some(on_close) = on_close.filter(|_| closes) {
                    on_close.run(());
                }
            }
        >
            <div class="modal-card" class:wide=wide role="dialog" aria-modal="true">
                {children()}
            </div>
        </div>
    }
}

#[component]
pub fn StatusDot() -> impl IntoView {
    let status = store().status;
    let label = move || match status.get() {
        Status::Connected => t("status_connected"),
        Status::Connecting | Status::Reconnecting => t("status_connecting"),
    };
    let class = move || match status.get() {
        Status::Connected => "status-dot connected",
        Status::Connecting => "status-dot connecting",
        Status::Reconnecting => "status-dot reconnecting",
    };
    view! { <output class=class title=label aria-label=label></output> }
}

/// The frame of a page: the bar with its title and tabs, and the section
/// of the chosen tab below. `tabs` are pairs of id and text.
#[component]
pub fn Shell(
    #[prop(into)] title: Signal<String>,
    tabs: Vec<(&'static str, String)>,
    tab: RwSignal<String>,
    #[prop(optional)] actions: Option<AnyView>,
    children: Children,
) -> impl IntoView {
    view! {
        <header class="topbar">
            <div class="topbar-title">
                <StatusDot />
                <h1>{move || title.get()}</h1>
            </div>
            <div class="topbar-actions">
                <Preferences />
                {actions}
            </div>
            <nav class="tabs" role="tablist">
                {tabs
                    .into_iter()
                    .map(|(id, text)| {
                        view! {
                            <button
                                type="button"
                                role="tab"
                                class="tab"
                                aria-selected=move || (tab.get() == id).to_string()
                                on:click=move |_| {
                                    tab.set(id.to_string());
                                    window().scroll_to_with_x_and_y(0.0, 0.0);
                                }
                            >
                                {text}
                            </button>
                        }
                    })
                    .collect_view()}
            </nav>
        </header>
        <main class="content">{children()}</main>
    }
}

/// The heading of a tab, with something to operate on its right.
#[component]
pub fn SectionHead(
    #[prop(into)] title: String,
    #[prop(into, optional)] hint: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div class="section-head">
            <div>
                <h2>{title}</h2>
                {(!hint.is_empty()).then(|| view! { <p class="muted">{hint}</p> })}
            </div>
            {children.map(|children| children())}
        </div>
    }
}
