use crate::atoms::status_dot::StatusDot;
use crate::organisms::preferences::Preferences;
use crate::shared::store::store;
use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use web_sys::ResizeObserver;

/// The frame of a page: the bar with its title and tabs, and the section
/// of the chosen tab below. `tabs` are pairs of id and text.
#[component]
pub fn Shell(
    #[prop(into)] title: Signal<String>,
    #[prop(into)] tabs: Signal<Vec<(&'static str, String)>>,
    tab: RwSignal<String>,
    #[prop(optional)] actions: Option<AnyView>,
    /// Stays at the bottom on every tab.
    #[prop(into, optional)]
    footer: ViewFn,
    #[prop(into, optional)] has_footer: Signal<bool>,
    /// On the right, or at the bottom of narrow screens.
    #[prop(into, optional)]
    panel: ViewFn,
    #[prop(into, optional)] has_panel: Signal<bool>,
    /// Uses the whole width of the window. Text and forms are hard to read that way.
    #[prop(into, optional)]
    is_wide_tab: Signal<bool>,
    children: Children,
) -> impl IntoView {
    let node = NodeRef::<html::Footer>::new();
    let height = store().footer_height;
    let is_wide = store().is_wide;
    let has_side_panel = Memo::new(move |_| has_panel.get() && is_wide.get());
    let has_bottom_panel = Memo::new(move |_| has_panel.get() && !is_wide.get());
    let has_footer = Memo::new(move |_| has_footer.get() || has_bottom_panel.get());
    let side_panel = panel.clone();
    let observer = StoredValue::new_local(None::<(ResizeObserver, Closure<dyn FnMut()>)>);
    Effect::new(move |_| {
        let Some(footer) = node.get() else {
            height.set(0.0);
            return;
        };
        let on_resize = Closure::<dyn FnMut()>::new(move || {
            if let Some(footer) = node.get_untracked() {
                height.set(footer.offset_height() as f64);
            }
        });
        if let Ok(resizes) = ResizeObserver::new(on_resize.as_ref().unchecked_ref()) {
            resizes.observe(&footer);
            observer.set_value(Some((resizes, on_resize)));
        }
    });
    on_cleanup(move || height.set(0.0));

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
                {move || tabs.get()
                    .into_iter()
                    .map(|(id, text)| {
                        view! {
                            <button
                                type="button"
                                role="tab"
                                class="h-8.5 flex-none rounded-md px-3 font-medium whitespace-nowrap text-muted-foreground hover:text-strong aria-selected:bg-linking aria-selected:text-linking-foreground"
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
        <div
            class="mx-auto flex items-start gap-4 px-3 pt-3 pb-6 lg:px-4 lg:pt-4"
            class:max-w-7xl=move || !is_wide_tab.get()
        >
            <main class="min-w-0 flex-1">{children()}</main>
            <Show when=move || has_side_panel.get()>
                <aside class="sticky top-17 w-64 shrink-0 rounded-lg border bg-card p-3">{side_panel.run()}</aside>
            </Show>
        </div>
        // Room for the footer, which covers the end of the page
        <div style=move || format!("height:{}px", height.get())></div>
        <div class="h-[env(safe-area-inset-bottom)]" hidden=move || has_footer.get()></div>
        <Show when=move || has_footer.get()>
            <footer
                node_ref=node
                class="fixed inset-x-0 bottom-0 z-40 flex flex-col gap-2 border-t bg-card px-3 pt-2 pb-[max(0.5rem,env(safe-area-inset-bottom))] lg:px-4"
            >
                {
                    let panel = panel.clone();
                    view! { <Show when=move || has_bottom_panel.get()>{panel.run()}</Show> }
                }
                {footer.run()}
            </footer>
        </Show>
    }
}
