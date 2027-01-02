use crate::atoms::button::{Button, Size, Variant};
use crate::organisms::audio::AudioSection;
use crate::organisms::blower_button::BlowerButton;
use crate::organisms::combination_panel::CombinationPanel;
use crate::organisms::console::ConsoleSection;
use crate::organisms::keyboards::KeyboardsSection;
use crate::organisms::organs::OrgansSection;
use crate::organisms::player_bar::PlayerBar;
use crate::organisms::recording::RecordingSection;
use crate::organisms::recording_bar::RecordingBar;
use crate::organisms::stops::StopsSection;
use crate::shared::api;
use crate::shared::learned_keys::listen_to_learned_keys;
use crate::shared::store::{attempt_spawn, store, t};
use crate::templates::shell::Shell;
use leptos::prelude::*;
use lucide_leptos::VolumeX;

#[component]
pub fn PlayPage() -> impl IntoView {
    let s = store();
    let tabs = Signal::derive(move || {
        vec![
            ("stops", t("tab_stops_couplers")),
            ("keyboards", t("keyboards_title")),
            ("console", t("console_tab")),
            ("audio", t("tab_audio")),
            ("recording", t("tab_recording")),
            ("organs", t("tab_organs")),
        ]
    });
    // The address may name a tab that doesn't exist.
    Effect::new(move |_| {
        let is_known =
            tabs.with(|tabs| tabs.iter().any(|(id, _)| s.play_tab.with(|tab| tab == id)));
        if !is_known {
            s.play_tab.set("stops".to_string());
        }
    });
    listen_to_learned_keys();
    let title = Signal::derive(move || {
        let name = s.organ_name.get();
        if name.is_empty() {
            "Rusty Pipes".to_string()
        } else {
            name
        }
    });
    let panic = move |_| {
        attempt_spawn(
            api::post_empty("/panic"),
            "err_panic_fmt",
            Some(t("toast_panic")),
        )
    };
    let actions = view! {
        <BlowerButton />
        <Button
            variant=Variant::Outline
            size=Size::Icon
            class="hover:enabled:bg-destructive hover:enabled:text-white focus-visible:bg-destructive focus-visible:text-white active:bg-destructive"
            attr:title=t("topbar_panic")
            attr:aria-label=t("topbar_panic")
            on:click=panic
        >
            <VolumeX size=18 />
        </Button>
    }
    .into_any();

    let has_file = Memo::new(move |_| s.midi_file.with(Option::is_some));
    let is_recording = Memo::new(move |_| {
        s.audio.with(|audio| {
            let audio = audio.as_ref();
            audio.is_some_and(|audio| audio.is_recording_midi || audio.is_recording_audio)
        })
    });
    let footer = move || {
        view! {
            <Show when=move || is_recording.get()>
                <RecordingBar />
            </Show>
            <Show when=move || has_file.get()>
                <PlayerBar />
            </Show>
        }
    };
    // Next to everything that a combination changes
    let is_console = Memo::new(move |_| {
        let tab = s.play_tab.get();
        !["audio", "recording", "organs"].contains(&tab.as_str())
    });
    let has_panel =
        Signal::derive(move || is_console.get() && s.combinations.with(Option::is_some));
    let panel = || view! { <CombinationPanel /> };
    let has_footer = Signal::derive(move || has_file.get() || is_recording.get());

    view! {
        <Shell title=title tabs=tabs tab=s.play_tab actions=actions footer=footer has_footer=has_footer panel=panel has_panel=has_panel is_wide_tab=is_console>
            {move || match s.play_tab.get().as_str() {
                "audio" => view! { <AudioSection /> }.into_any(),
                "recording" => view! { <RecordingSection /> }.into_any(),
                "organs" => view! { <OrgansSection /> }.into_any(),
                "console" => view! { <ConsoleSection /> }.into_any(),
                "keyboards" => view! { <KeyboardsSection /> }.into_any(),
                _ => view! { <StopsSection /> }.into_any(),
            }}
        </Shell>
    }
}
