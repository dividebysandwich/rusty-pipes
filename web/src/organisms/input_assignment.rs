use crate::atoms::button::{Button, Size, Variant};
use crate::shared::connection::operate;
use crate::shared::store::{store, t};
use leptos::prelude::*;
use lucide_leptos::X;
use serde_json::json;

/// What a real keyboard or pedal can be assigned to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Assignable {
    Manual,
    Enclosure,
}

impl Assignable {
    fn id(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Enclosure => "enclosure",
        }
    }

    fn texts(self) -> (String, String) {
        match self {
            Self::Manual => (t("console_keyboard_assign"), t("console_keyboard_hint")),
            Self::Enclosure => (t("console_pedal_assign"), t("console_pedal_hint")),
        }
    }
}

/// The real keyboard of a manual or the real pedal of a swell box. It is
/// assigned by using it while the button waits.
#[component]
pub fn InputAssignment(
    target: Assignable,
    /// Nothing while the console is being fetched again.
    #[prop(into)]
    index: Signal<Option<usize>>,
    #[prop(into)] assigned: Signal<Option<String>>,
) -> impl IntoView {
    let console = store().console;
    let is_waiting = Memo::new(move |_| {
        console.with(|console| {
            let learning = console.as_ref().and_then(|c| c.learning.as_ref());
            learning.is_some_and(|l| l.target == target.id() && Some(l.index) == index.get())
        })
    });
    let learn = move |_| {
        let Some(index) = index.get_untracked() else {
            return;
        };
        operate(vec![if is_waiting.get_untracked() {
            json!({ "action": "cancel_learn" })
        } else {
            json!({ "action": "learn", "target": target.id(), "index": index, "enable": true })
        }]);
    };
    let clear = move |_| {
        if let Some(index) = index.get_untracked() {
            operate(vec![
                json!({ "action": "clear_binding", "target": target.id(), "index": index }),
            ]);
        }
    };
    let (text, hint) = target.texts();
    view! {
        <div class="flex min-w-0 gap-1">
            <Button
                variant=Variant::Outline
                size=Size::Wrapping
                class="aria-pressed:animate-ring aria-pressed:border-primary"
                attr:title=hint
                attr:aria-pressed=move || is_waiting.get().to_string()
                on:click=learn
            >
                {move || assigned.get().unwrap_or_else(|| text.clone())}
            </Button>
            <Show when=move || assigned.with(Option::is_some)>
                <Button
                    variant=Variant::Ghost
                    size=Size::Icon
                    class="text-muted-foreground"
                    attr:title=t("console_learn_clear")
                    attr:aria-label=t("console_learn_clear")
                    on:click=clear
                >
                    <X size=18 />
                </Button>
            </Show>
        </div>
    }
}
