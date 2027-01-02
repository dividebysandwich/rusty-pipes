use crate::atoms::button::{Button, Variant};
use crate::organisms::audio::AudioSection;
use crate::organisms::combination_panel::CombinationPanel;
use crate::organisms::console::ConsoleSection;
use crate::organisms::organs::OrgansSection;
use crate::organisms::player_bar::PlayerBar;
use crate::organisms::recording::RecordingSection;
use crate::organisms::recording_bar::RecordingBar;
use crate::organisms::stops::StopsSection;
use crate::organisms::tremulants::TremulantsSection;
use crate::shared::api;
use crate::shared::learned_keys::listen_to_learned_keys;
use crate::shared::store::{attempt_spawn, store, t};
use crate::templates::shell::Shell;
use leptos::prelude::*;

#[component]
pub fn PlayPage() -> impl IntoView {
    let s = store();
    // Its channels do nothing in organ mode
    let has_stops = Memo::new(move |_| {
        s.console
            .with(|console| console.as_ref().is_some_and(|console| !console.organ_mode))
    });
    let tabs = Signal::derive(move || {
        let mut tabs = vec![
            ("console", t("console_tab")),
            ("stops", t("tab_stops")),
            ("tremulants", t("tab_tremulants")),
            ("audio", t("tab_audio")),
            ("recording", t("tab_recording")),
            ("organs", t("tab_organs")),
        ];
        tabs.retain(|(id, _)| *id != "stops" || has_stops.get());
        tabs
    });
    // The address may name a tab that doesn't exist.
    Effect::new(move |_| {
        let is_known =
            tabs.with(|tabs| tabs.iter().any(|(id, _)| s.play_tab.with(|tab| tab == id)));
        // Whether there are stops is only known with the console
        let is_early = s.console.with(Option::is_none) && s.play_tab.with(|tab| tab == "stops");
        if !is_known && !is_early {
            s.play_tab.set("console".to_string());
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
        <Button variant=Variant::Destructive on:click=panic>
            {t("topbar_panic")}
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
    let has_panel = Signal::derive(move || {
        let tab = s.play_tab.get();
        let is_about_sound = ["audio", "recording", "organs"].contains(&tab.as_str());
        !is_about_sound && s.combinations.with(Option::is_some)
    });
    let panel = || view! { <CombinationPanel /> };
    let has_footer = Signal::derive(move || has_file.get() || is_recording.get());

    view! {
        <Shell title=title tabs=tabs tab=s.play_tab actions=actions footer=footer has_footer=has_footer panel=panel has_panel=has_panel>
            {move || match s.play_tab.get().as_str() {
                "stops" => view! { <StopsSection /> }.into_any(),
                "tremulants" => view! { <TremulantsSection /> }.into_any(),
                "audio" => view! { <AudioSection /> }.into_any(),
                "recording" => view! { <RecordingSection /> }.into_any(),
                "organs" => view! { <OrgansSection /> }.into_any(),
                _ => view! { <ConsoleSection /> }.into_any(),
            }}
        </Shell>
    }
}
