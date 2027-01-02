use crate::atoms::status_dot::StatusDot;
use crate::organisms::preferences::Preferences;
use leptos::prelude::*;

/// The frame of a page: the bar with its title and tabs, and the section
/// of the chosen tab below. `tabs` are pairs of id and text.
#[component]
pub fn Shell(
    #[prop(into)] title: Signal<String>,
    tabs: Vec<(&'static str, String)>,
    tab: RwSignal<String>,
    #[prop(optional)] actions: Option<AnyView>,
    children: Children,
) -> impl IntoView {
    view! {
        <header class="topbar">
            <div class="topbar-title">
                <StatusDot />
                <h1>{move || title.get()}</h1>
            </div>
            <div class="topbar-actions">
                <Preferences />
                {actions}
            </div>
            <nav class="tabs" role="tablist">
                {tabs
                    .into_iter()
                    .map(|(id, text)| {
                        view! {
                            <button
                                type="button"
                                role="tab"
                                class="tab"
                                aria-selected=move || (tab.get() == id).to_string()
                                on:click=move |_| {
                                    tab.set(id.to_string());
                                    window().scroll_to_with_x_and_y(0.0, 0.0);
                                }
                            >
                                {text}
                            </button>
                        }
                    })
                    .collect_view()}
            </nav>
        </header>
        <main class="content">{children()}</main>
    }
}
