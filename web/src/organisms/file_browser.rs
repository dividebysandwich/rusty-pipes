use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::{cancel_button, close};
use crate::shared::api;
use crate::shared::api::Folder;
use crate::shared::format::file_size;
use crate::shared::store::{close_dialog, t, tf, toast_error};
use leptos::prelude::*;
use leptos::task::spawn_local;

/// Lets the user pick a file of the computer that Rusty Pipes runs on.
#[component]
pub fn FileBrowser(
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
