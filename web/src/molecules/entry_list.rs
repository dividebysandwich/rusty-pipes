use leptos::prelude::*;

/// A row of a list of organs.
pub struct Entry {
    pub name: String,
    pub detail: String,
    pub badge: Option<String>,
    pub on_select: Callback<()>,
    /// The text of the button that removes it, and what it does.
    pub removal: Option<(String, Callback<()>)>,
}

pub fn entry_list(entries: Vec<Entry>) -> impl IntoView {
    let row = |entry: Entry| {
        let Entry {
            name,
            detail,
            badge,
            on_select,
            removal,
        } = entry;
        let is_current = badge.is_some();
        view! {
            <li class="entry" class:current=is_current>
                <button type="button" class="entry-main" on:click=move |_| on_select.run(())>
                    <span class="entry-text">
                        <span class="name">{name}</span>
                        <span class="detail">{detail}</span>
                    </span>
                    {badge.map(|badge| view! { <span class="badge">{badge}</span> })}
                </button>
                {removal
                    .map(|(label, remove)| {
                        view! {
                            <button
                                type="button"
                                class="button ghost remove"
                                title=label.clone()
                                aria-label=label
                                on:click=move |_| remove.run(())
                            >
                                "×"
                            </button>
                        }
                    })}
            </li>
        }
    };
    view! { <ul class="entries">{entries.into_iter().map(row).collect_view()}</ul> }
}
