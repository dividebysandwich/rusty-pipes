use crate::atoms::button::{Button, Variant};
use crate::atoms::card::Card;
use crate::atoms::select_box::SelectBox;
use crate::shared::api;
use crate::shared::api::MidiFileChannel;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{Dialog, attempt, open_dialog, store, t, tf};
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::FolderOpen;
use serde_json::json;

const MIDI_EXTENSIONS: &str = "mid,midi";

fn browse() {
    let open = Callback::new(|path: String| {
        spawn_local(async move {
            let request = api::post("/midi-file", json!({ "path": path }));
            attempt(request, "err_update_fmt", None).await;
            refresh(Resource::MidiFile);
        });
    });
    open_dialog(Dialog::Files {
        title: t("file_choose"),
        extensions: MIDI_EXTENSIONS,
        on_pick: open,
    });
}

fn choose_manual(channel: u8, manual: Option<usize>) {
    spawn_local(async move {
        let url = format!("/midi-file/channels/{channel}");
        attempt(
            api::post(url, json!({ "manual": manual })),
            "err_update_fmt",
            None,
        )
        .await;
        refresh(Resource::MidiFile);
    });
}

fn label_of(channel: &MidiFileChannel) -> String {
    if !channel.name.is_empty() {
        return channel.name.clone();
    }
    let number = channel.channel + 1;
    let values: [(&str, &dyn std::fmt::Display); 2] =
        [("num", &number), ("count", &channel.note_count)];
    tf("file_channel_fmt", &values)
}

/// Chooses the MIDI file to play, and the manuals that play its channels.
#[component]
pub fn MidiFileCard() -> impl IntoView {
    let s = store();
    let title = Memo::new(move |_| s.midi_file_title());
    let channels = Memo::new(move |_| {
        s.midi_file.with(|file| {
            let file = file.as_ref();
            file.map(|file| file.channels.clone()).unwrap_or_default()
        })
    });
    let choices = Memo::new(move |_| {
        let manuals: Vec<_> = s.console.with(|console| {
            let manuals = console.iter().flat_map(|console| &console.manuals);
            manuals
                .map(|manual| (manual.index.to_string(), manual.name.clone()))
                .collect()
        });
        let off = (String::new(), t("file_off"));
        manuals.into_iter().chain([off]).collect::<Vec<_>>()
    });
    view! {
        <Card title=t("player_title")>
            <div class="flex items-center gap-3">
                <Button variant=Variant::Secondary class="gap-2" on:click=move |_| browse()>
                    <FolderOpen size=18 />
                    {t("file_choose")}
                </Button>
                <span class="min-w-0 truncate text-sm text-muted-foreground">
                    {move || title.get().unwrap_or_else(|| t("player_no_file"))}
                </span>
            </div>
            <Show when=move || channels.with(|channels| !channels.is_empty())>
                <p class="mt-4 mb-3 text-sm text-muted-foreground">{t("file_hint")}</p>
                <ul class="flex flex-col gap-2">
                    {move || {
                        channels
                            .get()
                            .into_iter()
                            .map(|channel| {
                                let label = label_of(&channel);
                                let number = channel.channel;
                                let manual = channel.manual.map(|m| m.to_string()).unwrap_or_default();
                                view! {
                                    <li class="flex items-center justify-between gap-3">
                                        <span class="min-w-0 wrap-anywhere">{label.clone()}</span>
                                        <SelectBox
                                            label=label
                                            class="w-44 flex-none"
                                            value=Signal::stored(manual)
                                            choices=choices
                                            on_select=Callback::new(move |manual: String| choose_manual(number, manual.parse().ok()))
                                        />
                                    </li>
                                }
                            })
                            .collect_view()
                    }}
                </ul>
            </Show>
        </Card>
    }
}
