//! Organ mode: as lists of controls, or as the organ draws its console.

use crate::atoms::segment::segment;
use crate::molecules::section_head::SectionHead;
use crate::organisms::console_controls::{Shape, controls};
use crate::organisms::console_panel::ConsolePanel;
use crate::shared::api::Console;
use crate::shared::connection::{operate, set_organ_mode};
use crate::shared::store::{save_console_view, store, t, tf};
use leptos::prelude::*;
use serde_json::json;

#[component]
pub fn ConsoleSection() -> impl IntoView {
    let s = store();
    let flag = move |pick: fn(&Console) -> bool| {
        Memo::new(move |_| s.console.with(|c| c.as_ref().is_some_and(pick)))
    };
    let is_known = Memo::new(move |_| s.console.with(Option::is_some));
    let is_available = flag(|c| c.available);
    let is_organ_mode = flag(|c| c.organ_mode);
    let shape = Memo::new(move |_| s.console.with(|c| c.as_ref().map(Shape::of)));
    let learning = Memo::new(move |_| {
        s.console.with(|c| {
            c.as_ref()
                .and_then(|c| c.learning.as_ref().map(|l| l.name.clone()))
        })
    });
    // The graphical console, if the organ draws one.
    let has_panels = Memo::new(move |_| {
        is_available.get()
            && is_organ_mode.get()
            && s.panels.with(|p| {
                p.as_ref()
                    .is_some_and(|p| p.available && !p.panels.is_empty())
            })
    });
    let panel_names = Memo::new(move |_| {
        s.panels
            .with(|p| {
                p.as_ref().map(|p| {
                    p.panels
                        .iter()
                        .map(|panel| panel.name.clone())
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_default()
    });
    let shown_panel = Memo::new(move |_| {
        if !(has_panels.get() && s.graphical.get()) {
            return None;
        }
        s.panels.with(|p| {
            let panels = p.as_ref()?;
            Some(
                s.panel_index
                    .get()
                    .unwrap_or(panels.default_panel)
                    .min(panels.panels.len() - 1),
            )
        })
    });
    let choose_view = move |graphical: bool| {
        s.graphical.set(graphical);
        save_console_view(graphical);
    };

    view! {
        <SectionHead title=t("console_tab") hint=t("console_mode_hint") />
        <Show when=move || is_known.get()>
            <div class="toolbar">
                <fieldset class="segments">
                    <legend>{t("console_mode_label")}</legend>
                    {segment(
                        t("console_mode_organ"),
                        is_organ_mode.into(),
                        Signal::derive(move || !is_available.get()),
                        || set_organ_mode(true),
                    )}
                    {segment(
                        t("console_mode_direct"),
                        Signal::derive(move || !is_organ_mode.get()),
                        false.into(),
                        || set_organ_mode(false),
                    )}
                </fieldset>
                <Show when=move || has_panels.get()>
                    <fieldset class="segments">
                        <legend>{t("console_view_label")}</legend>
                        {segment(
                            t("console_view_controls"),
                            Signal::derive(move || !s.graphical.get()),
                            false.into(),
                            move || choose_view(false),
                        )}
                        {segment(t("console_view_console"), s.graphical.into(), false.into(), move || choose_view(true))}
                    </fieldset>
                </Show>
                <Show when=move || shown_panel.get().is_some() && panel_names.with(|names| names.len() > 1)>
                    <fieldset class="segments">
                        {move || {
                            panel_names
                                .get()
                                .into_iter()
                                .enumerate()
                                .map(|(index, name)| {
                                    segment(
                                        name,
                                        Signal::derive(move || shown_panel.get() == Some(index)),
                                        false.into(),
                                        move || s.panel_index.set(Some(index)),
                                    )
                                })
                                .collect_view()
                        }}
                    </fieldset>
                </Show>
            </div>
            {move || {
                learning
                    .get()
                    .map(|name| {
                        view! {
                            <output class="learning">
                                <span>{tf("console_learn_waiting", &[("name", &name)])}</span>
                                <button
                                    type="button"
                                    class="button secondary"
                                    on:click=|_| operate(vec![json!({ "action": "cancel_learn" })])
                                >
                                    {t("console_learn_cancel")}
                                </button>
                            </output>
                        }
                    })
            }}
            {move || {
                if !is_available.get() {
                    return view! { <p class="muted">{t("console_unavailable")}</p> }.into_any();
                }
                if let Some(index) = shown_panel.get()
                    && let Some(panels) = s.panels.get()
                {
                    return view! { <ConsolePanel panels=panels index=index /> }.into_any();
                }
                shape.get().map(controls).into_any()
            }}
        </Show>
    }
}
