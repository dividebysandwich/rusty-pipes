use crate::atoms::tile::{Look, Tile};
use crate::molecules::number_display::NumberDisplay;
use crate::organisms::combination_menu::open_combination_menu;
use crate::shared::api::{CombinationButton, Combinations};
use crate::shared::combinations::{listen_to_keys, press};
use crate::shared::store::{store, t};
use leptos::prelude::*;
use lucide_leptos::{ChevronLeft, ChevronRight, Eraser, Pencil, Save};

fn shortcut(key: &'static str) -> impl IntoView {
    view! { <kbd class="absolute top-0.5 right-1.5 font-mono text-[10px] opacity-60 max-lg:hidden">{key}</kbd> }
}

/// A button of the panel. Pressing it for long opens its menu.
fn key(
    button: CombinationButton,
    look: Look,
    class: &'static str,
    label: String,
    active: Signal<bool>,
    content: impl IntoView + 'static,
) -> impl IntoView {
    let title = label.clone();
    let pressed = button.clone();
    let open_menu = move |_| open_combination_menu(button.clone(), title.clone(), None);
    view! {
        <Tile
            look=look
            class=class
            active=active
            title=label.clone()
            label=label
            on_tap=Callback::new(move |_| press(pressed.clone()))
            on_long=Some(Callback::new(open_menu))
        >
            {content.into_any()}
        </Tile>
    }
}

/// Calls and saves the numbered combinations. A side panel on wide screens, otherwise a row at
/// the bottom, which types with the number pad of the phone.
#[component]
pub fn CombinationPanel() -> impl IntoView {
    let s = store();
    let part = move |pick: fn(&Combinations) -> bool| {
        Signal::derive(move || s.combinations.with(|all| all.as_ref().is_some_and(pick)))
    };
    let is_setting = part(|all| all.is_setting);
    let is_changed = part(|all| all.is_changed);
    let typed = Signal::derive(move || {
        s.combinations
            .with(|all| all.as_ref().map(|all| all.typed.clone()))
            .unwrap_or_default()
    });
    let number = Signal::derive(move || {
        let current = s.combinations.with(|all| all.as_ref()?.current);
        current
            .map(|number| format!("{number:03}"))
            .unwrap_or_default()
    });
    let called = Memo::new(move |_| {
        s.combinations.with(|all| {
            let all = all.as_ref()?;
            all.find_saved(all.current?)
        })
    });
    listen_to_keys();

    let off = Signal::derive(|| false);
    let step = move |is_next: bool| {
        let (button, name, sign) = match is_next {
            true => (CombinationButton::Next, "combination_next", "+"),
            false => (CombinationButton::Previous, "combination_previous", "−"),
        };
        let icon = match is_next {
            true => view! { <ChevronRight size=24 /> }.into_any(),
            false => view! { <ChevronLeft size=24 /> }.into_any(),
        };
        let content = view! { {icon} {shortcut(sign)} };
        key(
            button,
            Look::Key,
            "h-12 min-w-0 flex-1",
            t(name),
            off,
            content,
        )
    };
    let named = move |is_set: bool| {
        let (button, name, sign, look, active) = match is_set {
            true => (
                CombinationButton::Set,
                "combination_set",
                "*",
                Look::RedKey,
                is_setting,
            ),
            false => (
                CombinationButton::Cancel,
                "combination_cancel",
                "Del",
                Look::Key,
                off,
            ),
        };
        let icon = match is_set {
            true => view! { <Save size=20 /> }.into_any(),
            false => view! { <Eraser size=20 /> }.into_any(),
        };
        let content = view! {
            {icon}
            <span class="max-w-full truncate px-0.5 text-xs">{t(name)}</span>
            {shortcut(sign)}
        };
        key(
            button,
            look,
            "h-12 min-w-0 flex-1 lg:h-14",
            t(name),
            active,
            content,
        )
    };
    let digit = move |digit: u8| {
        let button = CombinationButton::Digit { digit };
        let class = "h-14 text-xl font-semibold tabular-nums";
        key(button, Look::Key, class, digit.to_string(), off, digit)
    };
    let display = move || {
        view! { <NumberDisplay typed=typed number=number is_dimmed=is_changed /> }
    };
    let line = move || {
        if is_setting.get() {
            let hint = t("combination_set_hint");
            return view! { <span class="truncate text-destructive-text">{hint}</span> }.into_any();
        }
        let Some(saved) = called.get() else {
            return ().into_any();
        };
        let (number, name) = (saved.number, saved.name.clone());
        let button = CombinationButton::Number { number };
        let label = saved.label();
        let open =
            move |_| open_combination_menu(button.clone(), label.clone(), Some(saved.clone()));
        let shown = Some(name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| t("combination_name"));
        view! {
            <button
                type="button"
                title=t("combination_name")
                class="flex min-w-0 items-center gap-1.5 text-muted-foreground hover:text-foreground"
                on:click=open
            >
                <span class="truncate">{shown}</span>
                <span class="shrink-0">
                    <Pencil size=12 />
                </span>
            </button>
        }
        .into_any()
    };
    move || {
        if s.is_wide.get() {
            view! {
                <div data-combinations class="flex flex-col gap-2">
                    <div class="flex items-center gap-2">{step(false)} {display()} {step(true)}</div>
                    <div class="flex h-5 items-center justify-center text-xs">{line}</div>
                    <div class="grid grid-cols-3 gap-2">
                        {(1..=9).map(digit).collect_view()} {named(true)} {digit(0)} {named(false)}
                    </div>
                </div>
            }
            .into_any()
        } else {
            let has_line = Memo::new(move |_| is_setting.get() || called.with(Option::is_some));
            view! {
                <div data-combinations class="mx-auto flex w-full max-w-md flex-col gap-1.5">
                    <Show when=move || has_line.get()>
                        <div class="flex h-5 items-center justify-center text-xs">{line}</div>
                    </Show>
                    <div class="flex items-center gap-1.5">
                        {named(true)} {step(false)} {display()} {step(true)} {named(false)}
                    </div>
                </div>
            }
            .into_any()
        }
    }
}
