use leptos::ev;
use leptos::prelude::*;
use std::time::Duration;

/// How long a slider keeps showing what was chosen while the server takes it over.
const SLIDER_HOLD_MS: u64 = 600;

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
    /// What to show instead of the value
    #[prop(optional_no_strip)]
    describe: Option<Callback<f64, String>>,
    #[prop(into, optional)] disabled: Signal<bool>,
    /// Gets the values on the way there, too.
    #[prop(optional)]
    on_move: Option<Callback<f64>>,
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
        <div class="flex min-w-0 flex-1 items-center gap-4">
            <input
                type="range"
                class="h-8 min-w-0 flex-1 accent-primary"
                aria-label=label
                min=min
                // The saved value may be higher than the slider usually goes.
                max=move || max.max(value.get())
                step=step
                disabled=move || disabled.get()
                prop:value=shown
                on:input=move |event| {
                    clear_timer();
                    let chosen = parse(&event);
                    moved.set(chosen);
                    if let Some((on_move, chosen)) = on_move.zip(chosen) {
                        on_move.run(chosen);
                    }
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
            <output class="min-w-14 text-right whitespace-nowrap text-muted-foreground tabular-nums">{move || match describe {
                Some(describe) => describe.run(shown()),
                None => format!("{:.*}{unit}", decimals, shown()),
            }}</output>
        </div>
    }
}
