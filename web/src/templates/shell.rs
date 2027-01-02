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
        <header class="sticky top-0 z-40 grid grid-cols-[1fr_auto] items-center gap-2 border-b bg-card px-3 pt-[max(0.5rem,env(safe-area-inset-top))] pb-2 lg:grid-cols-[1fr_auto_1fr] lg:px-4">
            <div class="flex min-w-0 items-center gap-2.5">
                <StatusDot />
                <h1 class="truncate text-base font-semibold">{move || title.get()}</h1>
            </div>
            <div class="flex justify-end gap-2 lg:order-last">
                <Preferences />
                {actions}
            </div>
            <nav class="col-span-full flex gap-1 overflow-x-auto [scrollbar-width:none] lg:col-span-1" role="tablist">
                {tabs
                    .into_iter()
                    .map(|(id, text)| {
                        view! {
                            <button
                                type="button"
                                role="tab"
                                class="h-8.5 flex-none rounded-md px-3 font-medium whitespace-nowrap text-muted-foreground hover:text-foreground aria-selected:bg-secondary aria-selected:text-primary"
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
        <main class="mx-auto max-w-7xl px-3 pt-3 pb-[calc(24px+env(safe-area-inset-bottom))] lg:px-4 lg:pt-4">{children()}</main>
    }
}
