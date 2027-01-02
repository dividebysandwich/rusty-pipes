//! What opens above the page.

use crate::api::{self, Folder, Preset};
use crate::connection::{Resource, cancel_learning, refresh};
use crate::format::file_size;
use crate::store::{
    Action, ActionKind, Dialog, LearnPhase, attempt, channel_choices, close_dialog, store, t, tf,
    toast_error,
};
use crate::ui::{Modal, SelectBox};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

fn close() -> Callback<()> {
    Callback::new(|_| close_dialog())
}

fn cancel_button(text: String) -> impl IntoView {
    view! {
        <button type="button" class="button ghost" on:click=|_| close_dialog()>
            {text}
        </button>
    }
}

fn action_dialog(
    title: String,
    description: Option<String>,
    actions: Vec<Action>,
) -> impl IntoView {
    let button = |action: Action| {
        let class = match action.kind {
            ActionKind::Primary => "button primary",
            ActionKind::Plain => "button secondary",
            ActionKind::Destructive => "button warn",
        };
        let run = move |_| {
            // It may open the next dialog.
            close_dialog();
            action.run.run(());
        };
        view! {
            <button type="button" class=class disabled=action.disabled on:click=run>
                {action.label}
            </button>
        }
    };
    view! {
        <Modal on_close=close()>
            <h3>{title}</h3>
            {description.map(|description| view! { <p class="muted">{description}</p> })}
            <div class="modal-actions stack">
                {actions.into_iter().map(button).collect_view()} {cancel_button(t("modal_btn_cancel"))}
            </div>
        </Modal>
    }
}

fn confirm_dialog(question: String, confirm: String, on_confirm: Callback<()>) -> impl IntoView {
    let confirmed = move |_| {
        close_dialog();
        on_confirm.run(());
    };
    view! {
        <Modal on_close=close()>
            <h3>{question}</h3>
            <div class="modal-actions">
                {cancel_button(t("modal_btn_cancel"))}
                <button type="button" class="button primary" on:click=confirmed>
                    {confirm}
                </button>
            </div>
        </Modal>
    }
}

#[component]
fn SavePresetDialog(preset: Preset) -> impl IntoView {
    let slot = preset.slot;
    let name = RwSignal::new(preset.name.unwrap_or_default());
    let input = NodeRef::<html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = input.get() {
            let _ = input.focus();
        }
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let name = name.get_untracked().trim().to_string();
        if name.is_empty() {
            return;
        }
        spawn_local(async move {
            let saved = tf("toast_saved_fmt", &[("name", &name)]);
            let request = api::post(format!("/presets/{slot}/save"), json!({ "name": name }));
            if attempt(request, "err_save_fmt", Some(saved))
                .await
                .is_some()
            {
                close_dialog();
                refresh(Resource::Presets);
            }
        });
    };
    view! {
        <Modal on_close=close()>
            <h3>{t("modal_save_preset_title")}</h3>
            <p class="muted">{format!("{} F{slot}", t("modal_save_preset_slot_label"))}</p>
            <form on:submit=save>
                <input
                    type="text"
                    node_ref=input
                    maxlength="60"
                    placeholder=t("modal_save_preset_placeholder")
                    aria-label=t("modal_save_preset_placeholder")
                    prop:value=move || name.get()
                    on:input=move |event| name.set(event_target_value(&event))
                />
                <div class="modal-actions">
                    {cancel_button(t("modal_btn_cancel"))}
                    <button type="submit" class="button primary" disabled=move || name.with(|name| name.trim().is_empty())>
                        {t("modal_btn_save")}
                    </button>
                </div>
            </form>
        </Modal>
    }
}

/// Lets the user pick a file of the computer that Rusty Pipes runs on.
#[component]
fn FileBrowser(
    title: String,
    extensions: &'static str,
    on_pick: Callback<String>,
) -> impl IntoView {
    let folder = RwSignal::new(None::<Folder>);
    let error = RwSignal::new(None::<String>);
    // Stays in the last folder if the next one can't be read.
    let open = move |path: Option<String>| {
        spawn_local(async move {
            match api::browse(path, extensions).await {
                Ok(next) => {
                    error.try_set(None);
                    folder.try_set(Some(next));
                }
                Err(err) => {
                    let text = tf("err_browse_fmt", &[("err", &err)]);
                    if folder.try_with_untracked(Option::is_some) == Some(true) {
                        toast_error(text);
                    } else {
                        error.try_set(Some(text));
                    }
                }
            }
        });
    };
    open(None);
    let parent = move || {
        folder.with(|folder| {
            folder
                .as_ref()
                .and_then(|folder| folder.parent_path.clone())
        })
    };
    let row = move |entry: api::FileEntry| {
        let api::FileEntry {
            name,
            path,
            is_dir,
            size,
        } = entry;
        let choose = move |_| {
            if is_dir {
                open(Some(path.clone()));
            } else {
                close_dialog();
                on_pick.run(path.clone());
            }
        };
        view! {
            <li>
                <button type="button" class="file" class:dir=is_dir on:click=choose>
                    <span class="icon">{if is_dir { "📁" } else { "📄" }}</span>
                    <span class="name">{name}</span>
                    {size.filter(|_| !is_dir).map(|size| view! { <span class="size">{file_size(size)}</span> })}
                </button>
            </li>
        }
    };
    view! {
        <Modal wide=true on_close=close()>
            <h3>{title}</h3>
            <div class="file-toolbar">
                <button
                    type="button"
                    class="button outline"
                    title=t("file_browser_up_title")
                    aria-label=t("file_browser_up_title")
                    disabled=move || parent().is_none()
                    on:click=move |_| open(parent())
                >
                    "↑"
                </button>
                <span class="path">
                    {move || {
                        folder
                            .with(|folder| {
                                folder
                                    .as_ref()
                                    .map(|folder| {
                                        // The list of drives of Windows has no path.
                                        if folder.is_drives_view {
                                            t("file_browser_drives_label")
                                        } else {
                                            folder.current_path.clone()
                                        }
                                    })
                            })
                    }}
                </span>
            </div>
            {move || error.get().map(|error| view! { <p class="error" role="alert">{error}</p> })}
            {move || {
                folder
                    .get()
                    .map(|folder| {
                        if folder.entries.is_empty() {
                            view! { <p class="muted small">{t("file_browser_empty")}</p> }.into_any()
                        } else {
                            view! { <ul class="files">{folder.entries.into_iter().map(row).collect_view()}</ul> }.into_any()
                        }
                    })
            }}
            <div class="modal-actions">{cancel_button(t("modal_btn_cancel"))}</div>
        </Modal>
    }
}

/// How the channels of a MIDI device are mapped.
#[component]
fn MappingDialog(name: String) -> impl IntoView {
    let config = store().config;
    let device = {
        let name = name.clone();
        Memo::new(move |_| {
            config.with(|config| {
                config.as_ref().and_then(|c| {
                    c.settings
                        .midi_devices
                        .iter()
                        .find(|d| d.name == name)
                        .cloned()
                })
            })
        })
    };
    let update = {
        let name = name.clone();
        move |field: &'static str, value: serde_json::Value| {
            let request = api::update_midi_device(json!({ "name": name, field: value }));
            spawn_local(async move {
                attempt(request, "err_update_fmt", None).await;
            });
        }
    };
    let is_simple =
        Memo::new(move |_| device.with(|d| d.as_ref().is_none_or(|d| d.mapping_mode == "Simple")));
    let mode = {
        let update = update.clone();
        move |value: &'static str, text: String| {
            let update = update.clone();
            view! {
                <label class="check">
                    <input
                        type="radio"
                        name="midi-mapping-mode"
                        prop:checked=move || is_simple.get() == (value == "Simple")
                        on:change=move |_| update("mapping_mode", json!(value))
                    />
                    <span>{text}</span>
                </label>
            }
        }
    };
    let simple = {
        let update = update.clone();
        move || {
            let update = update.clone();
            view! {
                <label class="field">
                    <span>{t("midi_modal_target_label")}</span>
                    <SelectBox
                        label=t("midi_modal_target_label")
                        value=Signal::derive(move || {
                            device.with(|d| d.as_ref().map(|d| d.simple_target_channel.to_string())).unwrap_or_default()
                        })
                        choices=channel_choices()
                        on_select=Callback::new(move |channel: String| {
                            update("simple_target_channel", json!(channel.parse::<u8>().unwrap_or(0)))
                        })
                    />
                </label>
            }
        }
    };
    let complex = move || {
        let numbers: Vec<(String, String)> = (0..16)
            .map(|channel| (channel.to_string(), (channel + 1).to_string()))
            .collect();
        let row = |input: usize| {
            let label = tf("midi_modal_input_fmt", &[("num", &(input + 1))]);
            let update = update.clone();
            let select = Callback::new(move |channel: String| {
                let Some(mut mapping) =
                    device.with_untracked(|d| d.as_ref().map(|d| d.complex_mapping.clone()))
                else {
                    return;
                };
                if let Some(target) = mapping.get_mut(input) {
                    *target = channel.parse().unwrap_or(0);
                    update("complex_mapping", json!(mapping));
                }
            });
            view! {
                <div class="mapping-row">
                    <span class="muted">{label.clone()}</span>
                    <SelectBox
                        label=label
                        value=Signal::derive(move || {
                            device
                                .with(|d| d.as_ref().and_then(|d| d.complex_mapping.get(input).map(u8::to_string)))
                                .unwrap_or_default()
                        })
                        choices=numbers.clone()
                        on_select=select
                    />
                </div>
            }
        };
        view! {
            <p class="muted small">{t("midi_modal_complex_hint")}</p>
            <div class="mapping">{(0..16).map(row).collect_view()}</div>
        }
    };
    view! {
        <Modal wide=true on_close=close()>
            <h3>{tf("midi_modal_title_fmt", &[("name", &name)])}</h3>
            <div class="row">
                {mode("Simple", t("midi_modal_mode_simple"))} {mode("Complex", t("midi_modal_mode_complex"))}
            </div>
            {move || if is_simple.get() { simple().into_any() } else { complex().into_any() }}
            <div class="modal-actions">
                <button type="button" class="button primary" on:click=|_| close_dialog()>
                    {t("midi_modal_done")}
                </button>
            </div>
        </Modal>
    }
}

/// The dialog that the user has opened, if any.
#[component]
pub fn Dialogs() -> impl IntoView {
    let dialog = store().dialog;
    move || {
        dialog.get().map(|dialog| match dialog {
            Dialog::Actions {
                title,
                description,
                actions,
            } => action_dialog(title, description, actions).into_any(),
            Dialog::Confirm {
                question,
                confirm,
                on_confirm,
            } => confirm_dialog(question, confirm, on_confirm).into_any(),
            Dialog::SavePreset(preset) => view! { <SavePresetDialog preset=preset /> }.into_any(),
            Dialog::Files {
                title,
                extensions,
                on_pick,
            } => view! { <FileBrowser title=title extensions=extensions on_pick=on_pick /> }
                .into_any(),
            Dialog::Mapping(name) => view! { <MappingDialog name=name /> }.into_any(),
        })
    }
}

/// Shown while the server waits for a MIDI event for something of this page.
#[component]
pub fn LearnDialog() -> impl IntoView {
    let learning = store().learning;
    move || {
        learning.get().map(|learn| {
            let (class, status) = match learn.phase {
                LearnPhase::Waiting => ("pulse waiting", t("learn_waiting")),
                LearnPhase::Captured => ("pulse captured", t("learn_done")),
                LearnPhase::TimedOut => ("pulse timed-out", t("learn_timed_out")),
            };
            view! {
                <Modal on_close=Callback::new(|_| cancel_learning())>
                    <h3>{t("modal_learn_title")}</h3>
                    <p class="muted">{learn.target}</p>
                    <output class="learn-indicator">
                        <span class=class></span>
                        {status}
                    </output>
                    {(!learn.event.is_empty()).then(|| view! { <p class="muted small">{learn.event}</p> })}
                    <div class="modal-actions">
                        <button type="button" class="button ghost" on:click=|_| cancel_learning()>
                            {t("modal_btn_cancel")}
                        </button>
                    </div>
                </Modal>
            }
        })
    }
}

/// Shown while an organ loads.
#[component]
pub fn LoadingDialog() -> impl IntoView {
    let loading = store().loading;
    let is_loading = Memo::new(move |_| loading.with(Option::is_some));
    let percent =
        move || loading.with(|loading| loading.as_ref().map_or(0.0, |(percent, _)| *percent));
    let message = move || {
        loading
            .with(|loading| {
                loading
                    .as_ref()
                    .map(|(_, message)| message.clone())
                    .filter(|m| !m.is_empty())
            })
            .unwrap_or("…".into())
    };
    view! {
        <Show when=move || is_loading.get()>
            <Modal>
                <h3>{t("toast_loading_organ")}</h3>
                <progress class="loading-bar" max="1" prop:value=percent></progress>
                <p class="muted small loading-message">{message}</p>
            </Modal>
        </Show>
    }
}

#[component]
pub fn Toaster() -> impl IntoView {
    let toasts = store().toasts;
    view! {
        <div class="toasts" aria-live="polite">
            <For each=move || toasts.get() key=|toast| toast.id let:toast>
                <div class="toast" class:error=toast.error>
                    {toast.text}
                </div>
            </For>
        </div>
    }
}
