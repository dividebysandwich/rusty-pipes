use crate::atoms::button::{Button, Size, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::close;
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::api;
use crate::shared::api::{Control, LearningState};
use crate::shared::connection::{Resource, cancel_learning, refresh, start_learning};
use crate::shared::learned_keys::capture_keys;
use crate::shared::store::{Action, ActionKind, attempt, close_dialog, store, t, tf};
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::X;
use serde_json::json;

/// Forgets the MIDI events of a control, its key, or both.
fn clear(control: &Control, part: Option<&str>) {
    let body = json!({ "control": control, "part": part });
    spawn_local(async move {
        attempt(api::delete_with("/controls", body), "err_clear_fmt", None).await;
        refresh(Resource::Controls);
    });
}

/// Shows what presses a control and learns something else for it.
#[component]
pub fn ControlDialog(
    control: Control,
    title: String,
    description: Option<String>,
    actions: Vec<Action>,
) -> impl IntoView {
    let s = store();
    let control = StoredValue::new(control);
    let learned = Memo::new(move |_| {
        s.controls.with(|all| {
            let mut all = all.iter();
            all.find(|learned| control.with_value(|control| learned.control == *control))
                .cloned()
        })
    });
    let events = Signal::derive(move || {
        let events = learned.with(|learned| Some(learned.as_ref()?.events.join(" / ")));
        events.filter(|events| !events.is_empty())
    });
    let key = Signal::derive(move || learned.with(|learned| learned.as_ref()?.key.clone()));
    let state = Memo::new(move |_| s.learning.with(|l| l.as_ref().map(|l| l.state)));
    let is_waiting = move || {
        let state = state.try_get_untracked().flatten();
        matches!(state, Some(LearningState::Waiting | LearningState::Refused))
    };
    capture_keys(is_waiting, |key| {
        if key == "Escape" {
            cancel_learning();
            return;
        }
        spawn_local(async move {
            let request = api::post("/controls/learn/key", json!({ "key": key }));
            attempt(request, "err_learn_fmt", None).await;
        });
    });
    on_cleanup(move || {
        cancel_learning();
        s.learning.set(None);
    });

    let line = move |label: String, value: Signal<Option<String>>, part: &'static str| {
        let clear_label = format!("{} {label}", t("btn_clear"));
        view! {
            <div class="flex h-11 items-center gap-3 pr-1 pl-3">
                <dt class="w-20 shrink-0 text-sm text-muted-foreground">{label}</dt>
                <dd class="min-w-0 flex-1 truncate font-medium" title=move || value.get()>
                    {move || value.get().unwrap_or_else(|| "–".to_string())}
                </dd>
                <Show when=move || value.with(Option::is_some)>
                    <Button
                        variant=Variant::Ghost
                        size=Size::Icon
                        class="text-muted-foreground"
                        attr:aria-label=clear_label.clone()
                        on:click=move |_| control.with_value(|control| clear(control, Some(part)))
                    >
                        <X size=18 />
                    </Button>
                </Show>
            </div>
        }
    };
    let status = move || {
        let learning = s.learning.get()?;
        let detail = learning.detail.unwrap_or_default();
        if learning.state == LearningState::Conflict {
            let text = tf(
                "learn_conflict_fmt",
                &[("input", &learning.input), ("name", &detail)],
            );
            return Some(view! { <p>{text}</p> }.into_any());
        }
        Some(
            view! {
                {(!detail.is_empty()).then(|| view! { <p class="mb-2 text-destructive-text">{detail}</p> })}
                <span class="flex items-center gap-3">
                    <span class="size-3 shrink-0 animate-ring rounded-full bg-primary"></span>
                    {t("learn_control_waiting")}
                </span>
            }
            .into_any(),
        )
    };
    let confirm = |_| {
        spawn_local(async {
            attempt(
                api::post_empty("/controls/learn/confirm"),
                "err_learn_fmt",
                None,
            )
            .await;
        })
    };
    let more = StoredValue::new(actions);
    let more_button = |action: Action| {
        let variant = match action.kind {
            ActionKind::Plain => Variant::Secondary,
            ActionKind::Destructive => Variant::Warning,
        };
        let run = move |_| {
            // It may open the next dialog
            close_dialog();
            action.run.run(());
        };
        view! {
            <Button variant=variant on:click=run>
                {action.label}
            </Button>
        }
    };
    let buttons = move || {
        let Some(state) = state.get() else {
            return view! {
                <Button
                    variant=Variant::Secondary
                    attr:disabled=move || learned.with(Option::is_none)
                    on:click=move |_| control.with_value(|control| clear(control, None))
                >
                    {t("btn_clear")}
                </Button>
                <Button variant=Variant::Primary on:click=move |_| start_learning(control.get_value())>
                    {t("btn_learn")}
                </Button>
            }
            .into_any();
        };
        view! {
            <Button variant=Variant::Secondary on:click=|_| cancel_learning()>
                {t("modal_btn_cancel")}
            </Button>
            {(state == LearningState::Conflict)
                .then(|| {
                    view! {
                        <Button variant=Variant::Primary on:click=confirm>
                            {t("learn_use_here")}
                        </Button>
                    }
                })}
        }
        .into_any()
    };
    view! {
        <Modal title=title on_close=close()>
            {description.map(|description| view! { <p class="text-muted-foreground">{description}</p> })}
            <dl class="divide-y rounded-md border">
                {line("MIDI".to_string(), events, "events")} {line(t("binding_key"), key, "key")}
            </dl>
            <output class="empty:hidden">{status}</output>
            <DialogActions>{buttons}</DialogActions>
            <Show when=move || state.get().is_none() && more.with_value(|more| !more.is_empty())>
                <div class="flex flex-wrap gap-2 border-t pt-3">
                    {more.get_value().into_iter().map(more_button).collect_view()}
                </div>
            </Show>
        </Modal>
    }
}
