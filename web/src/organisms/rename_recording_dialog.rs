use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::close;
use crate::molecules::name_form::NameForm;
use crate::shared::api;
use crate::shared::api::Recording;
use crate::shared::connection::{Resource, refresh};
use crate::shared::format::{recording_details, recording_title};
use crate::shared::store::{attempt, close_dialog, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

/// Without a name, the recording has the one that it had before the first.
#[component]
pub fn RenameRecordingDialog(recording: Recording) -> impl IntoView {
    let details = recording_details(&recording);
    let name = recording.title.clone().unwrap_or_default();
    let untitled = Recording {
        title: None,
        ..recording
    };
    let placeholder = recording_title(&untitled, &t("recording_untitled"));
    let url = api::recording_url(&untitled.name);
    let save = Callback::new(move |title: String| {
        let url = url.clone();
        spawn_local(async move {
            let request = api::post(url, json!({ "title": title }));
            if attempt(request, "err_update_fmt", None).await.is_some() {
                close_dialog();
                refresh(Resource::Recordings);
            }
        });
    });
    view! {
        <Modal title=t("recording_rename") on_close=close()>
            <p class="text-sm text-muted-foreground">{details}</p>
            <NameForm
                name=name
                label=t("recording_rename")
                placeholder=placeholder
                max_length=100
                can_be_empty=true
                on_save=save
            />
        </Modal>
    }
}
