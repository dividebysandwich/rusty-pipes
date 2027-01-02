use crate::shared::pedal::PedalScale;
use leptos::ev;
use leptos::prelude::*;
use std::time::Duration;

const CLOSED_ANGLE: f64 = -32.0;
const OPEN_ANGLE: f64 = 8.0;
/// How long it keeps showing where it was moved to while the server takes that over.
const HOLD_MS: u64 = 600;

/// A pedal from the side: the toe is up while it is closed.
#[component]
pub fn PedalPicture(
    #[prop(into)] label: Signal<String>,
    /// From 0 (closed) to 1.
    #[prop(into)]
    position: Signal<f64>,
    #[prop(into)] scale: Signal<PedalScale>,
    on_move: Callback<f64>,
    color: &'static str,
) -> impl IntoView {
    let moved = RwSignal::new(None::<f64>);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let clear_timer = move || {
        if let Some(timer) = timer.try_get_value().flatten() {
            timer.clear();
        }
    };
    on_cleanup(clear_timer);
    let open = move || scale.with(PedalScale::open);
    let shown = move || {
        let value = || scale.with(|scale| scale.to_value(position.get()));
        moved.get().unwrap_or_else(value)
    };
    let on_input = move |event: ev::Event| {
        let Ok(value) = event_target_value(&event).parse::<f64>() else {
            return;
        };
        clear_timer();
        moved.set(Some(value));
        let release = move || {
            moved.try_set(None);
        };
        timer.set_value(set_timeout_with_handle(release, Duration::from_millis(HOLD_MS)).ok());
        on_move.run(value / scale.with_untracked(PedalScale::open));
    };
    let angle = move || CLOSED_ANGLE + shown() / open() * (OPEN_ANGLE - CLOSED_ANGLE);
    view! {
        <span class="relative flex flex-col items-center gap-1 rounded-md px-4 has-focus-visible:ring-1 has-focus-visible:ring-primary">
            <input
                type="range"
                aria-label=move || label.get()
                min="0"
                max=open
                prop:value=shown
                class="absolute inset-0 size-full cursor-ns-resize touch-none opacity-0 [writing-mode:vertical-lr]"
                on:input=on_input
            />
            <svg aria-hidden="true" viewBox="0 0 64 44" class="h-20 w-28">
                <path d="M6 42H58" stroke="var(--input)" stroke-width="3" stroke-linecap="round"></path>
                <path d="M30 41V30" stroke="var(--input)" stroke-width="5"></path>
                <g transform=move || format!("rotate({} 30 29)", angle())>
                    <rect x="6" y="25" width="50" height="6" rx="3" fill=color></rect>
                    <path d="M14 25V31M20 25V31M40 25V31M46 25V31" stroke="var(--primary-foreground)" stroke-width="1.5"></path>
                </g>
            </svg>
            <span class="text-sm text-muted-foreground tabular-nums">{move || scale.with(|scale| scale.describe(shown()))}</span>
        </span>
    }
}
