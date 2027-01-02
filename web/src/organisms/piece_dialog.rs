use crate::atoms::FIELD;
use crate::atoms::button::{Button, Size, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::{cancel_button, close};
use crate::molecules::dialog_actions::DialogActions;
use crate::molecules::drag_handle::{DragHandle, move_entry};
use crate::shared::api;
use crate::shared::api::{AddedConcertPart, Piece, PieceSection};
use crate::shared::concerts::{add_to_program, format_number, name_sections, parse_numbers};
use crate::shared::connection::{Resource, epoch, refresh};
use crate::shared::store::{attempt, close_dialog, store, t};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::X;
use serde_json::json;

/// A section as it is typed.
#[derive(Clone)]
struct Edited {
    /// Also differs between new ones.
    key: u32,
    id: u32,
    name: ArcRwSignal<String>,
    number: ArcRwSignal<String>,
}

impl Edited {
    fn number(&self) -> Option<u16> {
        self.number.get().parse().ok()
    }

    fn to_section(&self) -> Option<PieceSection> {
        Some(PieceSection {
            id: self.id,
            name: self.name.get_untracked(),
            number: self.number.get_untracked().parse().ok()?,
        })
    }
}

/// Changes a piece, or adds a new one, which then also goes to the end of a concert if there is
/// one.
#[component]
pub fn PieceDialog(piece: Option<Piece>, concert: Option<u32>) -> impl IntoView {
    let last_key = StoredValue::new(0);
    let edited = move |section: PieceSection| {
        last_key.update_value(|key| *key += 1);
        Edited {
            key: last_key.get_value(),
            id: section.id,
            name: ArcRwSignal::new(section.name),
            number: ArcRwSignal::new(format_number(section.number)),
        }
    };
    let id = piece.as_ref().map(|piece| piece.id);
    let title = piece.as_ref().map(|piece| piece.name.clone());
    let (old_name, old_sections) = piece
        .map(|piece| (piece.name, piece.sections))
        .unwrap_or_default();
    let name = RwSignal::new(old_name);
    let sections: RwSignal<Vec<Edited>> =
        RwSignal::new(old_sections.into_iter().map(edited).collect());
    let typed = RwSignal::new(String::new());
    let numbers = Memo::new(move |_| typed.with(|typed| parse_numbers(typed)));
    let has_typed = move || typed.with(|typed| !typed.trim().is_empty());
    let is_valid = Memo::new(move |_| {
        let has_name = name.with(|name| !name.trim().is_empty());
        let has_numbers = sections.with(|all| all.iter().all(|s| s.number().is_some()));
        has_name && has_numbers && (!has_typed() || numbers.with(Option::is_some))
    });
    let add = move || {
        let Some(numbers) = numbers.get_untracked() else {
            return;
        };
        sections.update(|all| {
            // One without a number yet is not the same as any other
            let known = all.iter().filter_map(Edited::to_section);
            let known = known.map(|section| (section.name, section.number));
            let added = name_sections(known.collect(), &numbers);
            let added = added.into_iter().map(|(name, number)| PieceSection {
                id: 0,
                name,
                number,
            });
            all.extend(added.map(edited));
        });
        typed.set(String::new());
    };
    // Another tap would add the piece twice
    let is_saving = RwSignal::new(false);
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if !is_valid.get_untracked() || is_saving.get_untracked() {
            return;
        }
        is_saving.set(true);
        let asked_in = epoch();
        // Typed but not added yet counts as well
        add();
        let sections: Vec<_> =
            sections.with_untracked(|all| all.iter().filter_map(Edited::to_section).collect());
        let body = json!({ "name": name.get_untracked().trim(), "sections": sections });
        spawn_local(async move {
            let request = async {
                match id {
                    Some(id) => api::put(format!("/pieces/{id}"), body).await.map(|_| None),
                    None => {
                        let added = api::post_for::<AddedConcertPart>("/pieces", body).await;
                        added.map(|added| Some(added.id))
                    }
                }
            };
            let added = attempt(request, "err_save_fmt", None).await;
            // The dialog may be gone
            let _ = is_saving.try_set(false);
            let Some(added) = added.filter(|_| epoch() == asked_in) else {
                return;
            };
            if let (Some(concert), Some(piece)) = (concert, added) {
                add_to_program(concert, piece);
            }
            close_dialog();
            refresh(Resource::Concerts);
        });
    };
    let input = NodeRef::<html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = input.get() {
            let _ = input.focus();
        }
    });
    let move_section = Callback::new(move |(from, to)| {
        sections.update(|all| *all = move_entry(std::mem::take(all), from, to));
    });
    let remove = Callback::new(move |key: u32| {
        sections.update(|all| all.retain(|section| section.key != key));
    });
    let title = title.unwrap_or_else(|| t("piece_new"));
    view! {
        <Modal title=title width="max-w-md" on_close=close()>
            <p class="text-sm text-muted-foreground">{t("pieces_hint")}</p>
            <form class="contents" on:submit=save>
                <input
                    class=format!("{FIELD} w-full")
                    node_ref=input
                    maxlength=100
                    placeholder=t("piece_name")
                    aria-label=t("piece_name")
                    prop:value=move || name.get()
                    on:input=move |event| name.set(event_target_value(&event))
                />
                <h4 class="font-semibold">{t("sections")}</h4>
                <ul class="flex flex-col gap-1.5 empty:hidden">
                    <For each=move || sections.get() key=|section| section.key let:section>
                        <SectionRow section=section on_move=move_section on_remove=remove />
                    </For>
                </ul>
                <div>
                    <div class="flex gap-1.5">
                        <input
                            class=format!("{FIELD} w-full aria-invalid:border-destructive")
                            placeholder="100-107"
                            aria-label=t("sections_add")
                            aria-invalid=move || (has_typed() && numbers.with(Option::is_none)).to_string()
                            prop:value=move || typed.get()
                            on:input=move |event| typed.set(event_target_value(&event))
                            on:keydown=move |event| {
                                if event.key() == "Enter" && has_typed() {
                                    event.prevent_default();
                                    add();
                                }
                            }
                        />
                        <Button
                            variant=Variant::Secondary
                            disabled=Signal::derive(move || numbers.with(Option::is_none))
                            on:click=move |_| add()
                        >
                            {t("sections_add")}
                        </Button>
                    </div>
                    <p class="mt-1.5 text-sm text-muted-foreground">{t("sections_hint")}</p>
                </div>
                <DialogActions>
                    {cancel_button(t("modal_btn_cancel"))}
                    <Button variant=Variant::Primary submit=true disabled=Signal::derive(move || !is_valid.get() || is_saving.get())>
                        {t("modal_btn_save")}
                    </Button>
                </DialogActions>
            </form>
        </Modal>
    }
}

#[component]
fn SectionRow(
    section: Edited,
    on_move: Callback<(usize, usize)>,
    on_remove: Callback<u32>,
) -> impl IntoView {
    let key = section.key;
    let checked = section.clone();
    let is_missing = Memo::new(move |_| {
        let number = checked.number();
        store().combinations.with(|all| {
            let Some(all) = all else {
                return false;
            };
            number.is_none_or(|number| all.find_saved(number).is_none())
        })
    });
    let Edited { name, number, .. } = section;
    let (shown_name, typed_name, moved_name) = (name.clone(), name.clone(), name);
    let (shown_number, typed_number) = (number.clone(), number);
    let type_number = move |event: leptos::ev::Event| {
        let typed = event_target_value(&event);
        let digits: String = typed.chars().filter(char::is_ascii_digit).collect();
        if digits != typed {
            event_target::<web_sys::HtmlInputElement>(&event).set_value(&digits);
        }
        typed_number.set(digits);
    };
    view! {
        <li data-section class="flex items-center gap-1.5 rounded-md bg-card data-dragged:relative data-dragged:z-10 data-dragged:shadow-xl data-dragged:ring-1">
            <input
                class=format!("{FIELD} flex-1")
                maxlength=60
                aria-label=t("section_name")
                prop:value=move || shown_name.get()
                on:input=move |event| typed_name.set(event_target_value(&event))
            />
            <input
                class=format!("{FIELD} w-16 flex-none text-center tabular-nums")
                class=(["border-dashed", "border-destructive!"], move || is_missing.get())
                inputmode="numeric"
                maxlength=3
                aria-label=t("section_number")
                title=move || is_missing.get().then(|| t("section_empty"))
                prop:value=move || shown_number.get()
                on:input=type_number
            />
            <Button
                variant=Variant::Ghost
                size=Size::Icon
                attr:title=t("section_remove")
                attr:aria-label=t("section_remove")
                on:click=move |_| on_remove.run(key)
            >
                <X size=18 />
            </Button>
            <DragHandle
                id=format!("move-section-{key}")
                label=t("manual_move")
                name=Signal::derive(move || moved_name.get())
                on_move=on_move
            />
        </li>
    }
}
