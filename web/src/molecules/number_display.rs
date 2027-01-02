use crate::shared::api::CombinationButton;
use crate::shared::combinations::press;
use crate::shared::store::t;
use leptos::html;
use leptos::prelude::*;

const LENGTH: usize = 3;

/// The digits that are typed, or `number` while nothing is. Opens the number pad of a phone or
/// tablet.
#[component]
pub fn NumberDisplay(
    /// Notifies with every answer, also if it is the same as before
    typed: Signal<String>,
    number: Signal<String>,
    #[prop(into)] is_dimmed: Signal<bool>,
) -> impl IntoView {
    let node = NodeRef::<html::Input>::new();
    // Ahead of the server while somebody types fast
    let text = RwSignal::new(String::new());
    Effect::new(move |_| text.set(typed.get()));
    let change = move |_| {
        let Some(input) = node.get_untracked() else {
            return;
        };
        let next: String = input
            .value()
            .chars()
            .filter(char::is_ascii_digit)
            .take(LENGTH)
            .collect();
        let known = text.with_untracked(String::len);
        if next.len() < known {
            press(CombinationButton::Backspace);
        }
        for digit in next.bytes().skip(known) {
            press(CombinationButton::Digit {
                digit: digit - b'0',
            });
        }
        let is_complete = next.len() == LENGTH;
        text.set(if is_complete { String::new() } else { next });
        // Also if the text is the same as before
        input.set_value(&text.get_untracked());
        if is_complete {
            let _ = input.blur();
        }
    };
    // The next digit belongs to the end
    let select_end = move || {
        if let Some(input) = node.get_untracked() {
            let end = input.value().len() as u32;
            let _ = input.set_selection_range(end, end);
        }
    };
    let cell = move |place: usize| {
        let is_typing = move || text.with(|text| !text.is_empty());
        let is_next = move || text.with(String::len) == place;
        let digit = move || {
            let shown = if is_typing() {
                text.get()
            } else {
                number.get()
            };
            shown.get(place..=place).map(str::to_string)
        };
        view! {
            <span
                class="flex h-12 w-9 items-center justify-center rounded-md border bg-background font-mono text-2xl font-semibold tabular-nums lg:w-10"
                class=(["border-primary"], move || is_typing() && is_next())
                class=(["group-has-[input:focus]:border-primary"], is_next)
                class=(["text-muted-foreground"], move || digit().is_none() || is_dimmed.get() && !is_typing())
            >
                {move || digit().unwrap_or_else(|| "–".to_string())}
            </span>
        }
    };
    view! {
        <span class="group relative flex gap-1">
            <input
                node_ref=node
                data-keypad
                class="absolute inset-0 size-full cursor-pointer text-base opacity-0"
                inputmode="numeric"
                autocomplete="off"
                aria-label=t("combinations_title")
                prop:value=move || text.get()
                on:input=change
                on:select=move |_| select_end()
                on:focus=move |_| select_end()
            />
            {(0..LENGTH).map(cell).collect_view()}
        </span>
    }
}
