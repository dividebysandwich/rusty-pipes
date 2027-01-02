use crate::molecules::icon_select::IconSelect;
use crate::shared::connection::change_language;
use crate::shared::store::{store, t};
use crate::shared::theme::{Theme, change_theme, is_dark};
use leptos::prelude::*;
use lucide_leptos::{Languages, Moon, Sun};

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
            <Languages size=18 />
        </IconSelect>
        <IconSelect
            label=t("theme_title")
            value=Signal::derive(move || s.theme.get().id().to_string())
            choices=themes
            on_select=Callback::new(|id: String| change_theme(Theme::from_id(&id)))
        >
            {move || if is_dark() { view! { <Moon size=18 /> }.into_any() } else { view! { <Sun size=18 /> }.into_any() }}
        </IconSelect>
    }
}
