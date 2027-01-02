use crate::atoms::card::Card;
use crate::atoms::select_box::SelectBox;
use crate::atoms::slider::Slider;
use crate::shared::api;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{attempt, store, t};
use leptos::task::spawn_local;
use leptos::{ev, prelude::*};
use serde_json::json;
use std::time::Duration;

/// The reverb and how much of it is heard, or where its files belong if there are none.
#[component]
pub fn ReverbCard(mix: Signal<f64>, set_mix: Callback<f64>) -> impl IntoView {
    let s = store();
    // Nothing reports files that were added to the folder.
    refresh(Resource::Reverbs);
    let listener = window_event_listener(ev::focus, |_| refresh(Resource::Reverbs));
    on_cleanup(move || listener.remove());
    let poll = set_interval_with_handle(
        move || {
            if s.reverbs
                .with_untracked(|r| r.as_ref().is_some_and(Vec::is_empty))
            {
                refresh(Resource::Reverbs);
            }
        },
        Duration::from_secs(3),
    );
    on_cleanup(move || {
        if let Ok(poll) = poll {
            poll.clear();
        }
    });

    let is_empty = Memo::new(move |_| {
        s.reverbs
            .with(|reverbs| reverbs.as_ref().is_some_and(Vec::is_empty))
    });
    let folder = move || {
        s.audio
            .with(|audio| audio.as_ref().map(|audio| audio.reverb_dir.clone()))
    };
    let reverb_choices = Signal::derive(move || {
        let mut choices = vec![("-1".to_string(), t("reverb_disabled"))];
        s.reverbs.with(|reverbs| {
            let reverbs = reverbs.iter().flatten();
            choices.extend(reverbs.map(|r| (r.index.to_string(), r.name.clone())))
        });
        choices
    });
    let reverb = Signal::derive(move || {
        let index = s
            .audio
            .with(|audio| audio.as_ref().and_then(|audio| audio.active_reverb_index));
        index.map_or("-1".to_string(), |index| index.to_string())
    });
    let select_reverb = Callback::new(move |chosen: String| {
        let index: i64 = chosen.parse().unwrap_or(-1);
        let name = s.reverbs.with_untracked(|reverbs| {
            let mut reverbs = reverbs.iter().flatten();
            reverbs
                .find(|r| r.index.to_string() == chosen)
                .map(|r| r.name.clone())
        });
        s.audio.update(|audio| {
            if let Some(audio) = audio {
                audio.active_reverb_index = usize::try_from(index).ok();
            }
        });
        spawn_local(async move {
            let request = api::post(
                "/audio/reverbs/select",
                json!({ "index": index, "name": name }),
            );
            if attempt(request, "err_reverb_fmt", None).await.is_none() {
                refresh(Resource::Audio);
            }
        });
    });

    let hint = move || {
        view! {
            <p class="text-sm text-muted-foreground">
                {t("reverb_empty")} " " <code class="break-all text-foreground select-all">{folder}</code>
            </p>
        }
    };
    let controls = move || {
        view! {
            <label class="flex items-center gap-3">
                <span>{t("audio_ir_label")}</span>
                <SelectBox
                    label=t("audio_ir_label")
                    class="flex-1"
                    value=reverb
                    choices=reverb_choices
                    on_select=select_reverb
                />
            </label>
            <div class="mt-3 flex items-center gap-3">
                <span>{t("audio_mix_label")}</span>
                <Slider label=t("audio_mix_label") value=mix min=0.0 max=1.0 step=0.01 decimals=2 on_commit=set_mix />
            </div>
        }
    };
    view! {
        <Card title=t("audio_reverb_heading")>
            {move || {
                if is_empty.get() { hint().into_any() } else { controls().into_any() }
            }}
        </Card>
    }
}
