use crate::organisms::advanced::AdvancedSection;
use crate::organisms::audio_config::AudioConfigSection;
use crate::organisms::midi::MidiSection;
use crate::organisms::select_organ::SelectOrganSection;
use crate::shared::store::{store, t};
use crate::templates::shell::Shell;
use leptos::prelude::*;

#[component]
pub fn ConfigPage() -> impl IntoView {
    let s = store();
    let tabs = vec![
        ("organ", t("config_tab_organ")),
        ("audio", t("config_tab_audio")),
        ("midi", t("config_tab_midi")),
        ("advanced", t("config_tab_advanced")),
    ];
    let is_known = Memo::new(move |_| s.config.with(Option::is_some));

    view! {
        <Shell title=t("topbar_config") tabs=tabs tab=s.config_tab>
            {move || match (s.config_tab.get().as_str(), is_known.get()) {
                ("audio", true) => view! { <AudioConfigSection /> }.into_any(),
                ("midi", true) => view! { <MidiSection /> }.into_any(),
                ("advanced", true) => view! { <AdvancedSection /> }.into_any(),
                (_, true) => view! { <SelectOrganSection /> }.into_any(),
                (_, false) => ().into_any(),
            }}
        </Shell>
    }
}
