use crate::atoms::button::{Button, Size, Variant};
use crate::shared::api;
use crate::shared::format::duration;
use crate::shared::store::{attempt_spawn, store, t};
use leptos::ev;
use leptos::prelude::*;
use lucide_leptos::{FastForward, Play, Rewind, Square, X};
use serde_json::json;
use std::time::Duration;

const SKIP_SECONDS: i32 = 15;
const LET_GO_MS: u64 = 50;

/// The server adds up quick taps, even those of several tablets.
fn skip(seconds: i32) {
    let request = api::post("/midi-file/skip", json!({ "seconds": seconds }));
    attempt_spawn(request, "err_update_fmt", None);
}

/// Where the MIDI file is played. It can be dragged while it plays.
#[component]
fn Position() -> impl IntoView {
    let midi_file = store().midi_file;
    let times = Memo::new(move |_| {
        midi_file.with(|file| {
            let file = file.as_ref();
            file.map_or((false, 0, 0), |f| (f.is_playing, f.position, f.duration))
        })
    });
    let dragged = RwSignal::new(None::<u32>);
    let is_playing = move || times.get().0;
    let length = move || times.get().2;
    let shown = move || {
        dragged
            .get()
            .filter(|_| is_playing())
            .unwrap_or(times.get().1)
    };
    let parse = |event: &ev::Event| event_target_value(event).parse::<u32>().ok();
    // Nothing changes if it is let go where it was. Otherwise the change is only reported after
    // this, and the slider must not have moved back by then.
    let let_go = move || {
        set_timeout(
            move || {
                dragged.try_set(None);
            },
            Duration::from_millis(LET_GO_MS),
        )
    };
    let jump = move |event: ev::Event| {
        dragged.set(None);
        let Some(target) = parse(&event) else {
            return;
        };
        midi_file.update(|file| {
            if let Some(file) = file {
                file.position = target;
            }
        });
        let request = api::post("/midi-file/seek", json!({ "position": target }));
        attempt_spawn(request, "err_update_fmt", None);
    };
    view! {
        <div class="order-last flex w-full items-center gap-3 sm:order-none sm:w-auto sm:flex-1">
            <input
                type="range"
                class="h-8 min-w-0 flex-1 accent-primary"
                aria-label=t("player_title")
                aria-valuetext=move || duration(shown())
                min="0"
                max=move || length().max(1)
                step="1"
                disabled=move || !is_playing()
                prop:value=shown
                on:input=move |event| dragged.set(parse(&event))
                on:change=jump
                on:pointerup=move |_| let_go()
                on:pointercancel=move |_| let_go()
                on:blur=move |_| let_go()
            />
            <output class="text-sm whitespace-nowrap text-muted-foreground tabular-nums">
                {move || format!("{} / {}", duration(shown()), duration(length()))}
            </output>
        </div>
    }
}

/// Plays the open MIDI file.
#[component]
pub fn PlayerBar() -> impl IntoView {
    let s = store();
    let is_playing = Memo::new(move |_| {
        s.midi_file
            .with(|file| file.as_ref().is_some_and(|file| file.is_playing))
    });
    let title = Memo::new(move |_| s.midi_file_title());
    let play_label = move || {
        t(if is_playing.get() {
            "player_stop"
        } else {
            "player_play"
        })
    };
    let run = |action: &str| {
        let request = api::post_empty(format!("/midi-file/{action}"));
        attempt_spawn(request, "err_update_fmt", None);
    };
    let is_stopped = Signal::derive(move || !is_playing.get());
    view! {
        <div class="mx-auto flex w-full max-w-7xl flex-wrap items-center gap-x-4 gap-y-1">
            <div class="flex items-center gap-1">
                <Button
                    variant=Variant::Ghost
                    size=Size::Icon
                    disabled=is_stopped
                    attr:aria-label=t("player_back")
                    attr:title=t("player_back")
                    on:click=move |_| skip(-SKIP_SECONDS)
                >
                    <Rewind size=18 />
                </Button>
                <Button
                    variant=Variant::Primary
                    size=Size::Icon
                    attr:aria-label=play_label
                    attr:title=play_label
                    on:click=move |_| run(if is_playing.get_untracked() { "stop" } else { "play" })
                >
                    {move || if is_playing.get() { view! { <Square size=18 /> }.into_any() } else { view! { <Play size=18 /> }.into_any() }}
                </Button>
                <Button
                    variant=Variant::Ghost
                    size=Size::Icon
                    disabled=is_stopped
                    attr:aria-label=t("player_forward")
                    attr:title=t("player_forward")
                    on:click=move |_| skip(SKIP_SECONDS)
                >
                    <FastForward size=18 />
                </Button>
            </div>
            <span class="min-w-0 flex-1 truncate text-sm sm:max-w-72 sm:flex-none">{move || title.get()}</span>
            <Position />
            <Button
                variant=Variant::Ghost
                size=Size::Icon
                attr:aria-label=t("modal_btn_close")
                attr:title=t("modal_btn_close")
                on:click=move |_| run("close")
            >
                <X size=18 />
            </Button>
        </div>
    }
}
