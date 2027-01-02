use crate::atoms::button::{Button, Size, Variant};
use crate::shared::connection::operate;
use crate::shared::store::store;
use leptos::prelude::*;
use lucide_leptos::Fan;
use serde_json::json;

/// Turns the wind on and off, if the organ has a switch for it. Red while it is off, because
/// no stop sounds then.
#[component]
pub fn BlowerButton() -> impl IntoView {
    let blower = Memo::new(move |_| {
        store().console.with(|console| {
            let console = console.as_ref()?;
            let index = console.blower?;
            let switch = console.switches.iter().find(|s| s.index == index)?;
            Some((index, switch.name.clone(), switch.active))
        })
    });
    let name = Memo::new(move |_| blower.with(|b| b.as_ref().map(|(_, name, _)| name.clone())));
    let is_on = Memo::new(move |_| blower.with(|b| b.as_ref().is_some_and(|(_, _, on)| *on)));
    let toggle = move |_| {
        if let Some((index, _, is_on)) = blower.get_untracked() {
            operate(vec![
                json!({ "action": "set_switch", "index": index, "on": !is_on }),
            ]);
        }
    };
    move || {
        name.get().map(|name| {
            view! {
                <Button
                    variant=Variant::Outline
                    size=Size::Icon
                    attr:title=name.clone()
                    attr:aria-label=name
                    attr:aria-pressed=move || is_on.get().to_string()
                    on:click=toggle
                >
                    <span class=move || if is_on.get() { "text-primary" } else { "text-destructive" }>
                        <Fan size=18 />
                    </span>
                </Button>
            }
        })
    }
}
