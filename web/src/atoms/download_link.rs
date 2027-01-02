use leptos::prelude::*;
use lucide_leptos::Download;

/// Looks like a button with an icon. The browser saves the file under `file_name`.
#[component]
pub fn DownloadLink(
    #[prop(into)] href: String,
    #[prop(into)] file_name: Signal<String>,
    #[prop(into)] label: String,
) -> impl IntoView {
    view! {
        <a
            class="inline-flex size-9 flex-none items-center justify-center rounded-md transition duration-75 hover:bg-secondary"
            href=href
            download=move || file_name.get()
            title=label.clone()
            aria-label=label
        >
            <Download size=18 />
        </a>
    }
}
