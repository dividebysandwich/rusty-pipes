use crate::molecules::icon_select::IconSelect;
use crate::shared::connection::change_language;
use crate::shared::store::{store, t};
use crate::shared::theme::{Theme, change_theme, is_dark};
use leptos::prelude::*;

const SYSTEM_LANGUAGE: &str = "";

/// The language of the program and the theme of the page.
#[component]
pub fn Preferences() -> impl IntoView {
    let s = store();
    let (language, languages) = s
        .i18n
        .with_untracked(|i18n| {
            i18n.as_ref().map(|i18n| {
                let languages = i18n.languages.iter();
                (
                    i18n.language.clone(),
                    languages
                        .map(|l| (l.code.clone(), format!("{} {}", l.flag, l.native_name)))
                        .collect(),
                )
            })
        })
        .unwrap_or_else(|| (None, Vec::new()));
    let mut choices = vec![(SYSTEM_LANGUAGE.to_string(), t("language_system"))];
    choices.extend(languages);
    let themes = Theme::ALL
        .map(|theme| (theme.id().to_string(), t(&format!("theme_{}", theme.id()))))
        .to_vec();
    view! {
        <IconSelect
            label=t("language_title")
            value=language.unwrap_or_else(|| SYSTEM_LANGUAGE.to_string())
            choices=choices
            on_select=Callback::new(|code: String| {
                change_language(Some(code).filter(|code| code != SYSTEM_LANGUAGE))
            })
        >
            <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M4 6h10M9 3v3M12 6c-1 5-4 8-8 10M6 9c1 3 4 5 7 6M12 21l4.5-10L21 21M13.6 17.5h5.8" />
            </svg>
        </IconSelect>
        <IconSelect
            label=t("theme_title")
            value=Signal::derive(move || s.theme.get().id().to_string())
            choices=themes
            on_select=Callback::new(|id: String| change_theme(Theme::from_id(&id)))
        >
            <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d=move || if is_dark() { MOON } else { SUN } />
            </svg>
        </IconSelect>
    }
}

const MOON: &str = "M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5z";

const SUN: &str = "M12 8a4 4 0 1 0 0 8a4 4 0 1 0 0-8M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4";
