use crate::atoms::button::{Button, Size, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::{cancel_button, close};
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::api;
use crate::shared::api::Folder;
use crate::shared::format::file_size;
use crate::shared::store::{close_dialog, t, tf, toast_error};
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::{ArrowUp, File, Folder as FolderIcon};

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
                <button type="button" class="flex w-full min-w-0 items-center gap-2.5 px-3 py-2 text-left hover:bg-secondary focus-visible:bg-secondary focus-visible:outline-none" on:click=choose>
                    {if is_dir { view! { <FolderIcon size=18 /> }.into_any() } else { view! { <File size=18 /> }.into_any() }}
                    <span class="min-w-0 flex-1 truncate" class:font-medium=is_dir>{name}</span>
                    {size.filter(|_| !is_dir).map(|size| view! { <span class="flex-none text-xs text-muted-foreground tabular-nums">{file_size(size)}</span> })}
                </button>
            </li>
        }
    };
    view! {
        <Modal title=title width="max-w-140" on_close=close()>
            <div class="flex min-w-0 items-center gap-2">
                <Button
                    variant=Variant::Outline size=Size::Icon
                    attr:title=t("file_browser_up_title")
                    attr:aria-label=t("file_browser_up_title")
                    disabled=move || parent().is_none()
                    on:click=move |_| open(parent())
                >
                    <ArrowUp size=18 />
                </Button>
                <span class="min-w-0 truncate font-mono text-sm text-muted-foreground">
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
            {move || error.get().map(|error| view! { <p class="text-sm break-all text-destructive-text" role="alert">{error}</p> })}
            {move || {
                folder
                    .get()
                    .map(|folder| {
                        if folder.entries.is_empty() {
                            view! { <p class="text-sm text-muted-foreground">{t("file_browser_empty")}</p> }.into_any()
                        } else {
                            view! { <ul class="max-h-[50vh] flex-none divide-y overflow-y-auto rounded-md border bg-sunken">{folder.entries.into_iter().map(row).collect_view()}</ul> }.into_any()
                        }
                    })
            }}
            <DialogActions>{cancel_button(t("modal_btn_cancel"))}</DialogActions>
        </Modal>
    }
}
