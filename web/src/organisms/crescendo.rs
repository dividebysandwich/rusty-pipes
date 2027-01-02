//! Crescendo pedals: what plays in each of their steps, and adding new ones.

use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::atoms::select_box::SelectBox;
use crate::atoms::slider::Slider;
use crate::molecules::cancel_button::{cancel_button, close};
use crate::molecules::dialog_actions::DialogActions;
use crate::organisms::console_tiles::part;
use crate::organisms::edit_added::{EditAdded, edit_added_button, edit_button};
use crate::shared::api;
use crate::shared::api::{Added, Console, Crescendo, Enclosure, Manual};
use crate::shared::columns::to_columns;
use crate::shared::connection::{Resource, refresh};
use crate::shared::pedal::{PedalScale, create_pedal_mover};
use crate::shared::store::{Dialog, Run, attempt, open_dialog, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::{ChevronDown, ChevronUp, Plus, RotateCcw, Save, WandSparkles};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

const MAX_STEPS: u8 = 60;

fn path_of(id: &str) -> String {
    format!("/console/pedals/{id}")
}

fn open_steps(id: String) {
    open_dialog(Dialog::Crescendo(id));
}

pub fn add_pedal_button() -> impl IntoView {
    let save: Run<String> = Arc::new(|name: String| {
        spawn_local(async move {
            let request = api::post_for::<Added>("/console/pedals", json!({ "name": name }));
            if let Some(added) = attempt(request, "err_save_fmt", None).await {
                open_steps(added.id);
                refresh(Resource::Console);
            }
        });
    });
    let add = move |_| {
        open_dialog(Dialog::Name {
            title: t("pedal_add"),
            description: t("pedal_add_hint"),
            name: t("crescendo"),
            label: None,
            max_number: None,
            on_save: save.clone(),
        })
    };
    view! {
        <Button variant=Variant::Ghost class="gap-1.5 text-sm text-muted-foreground" on:click=add>
            <Plus size=16 />
            {t("pedal_add")}
        </Button>
    }
}

/// The pencil of a crescendo pedal. Those of the organ can't be renamed or removed.
pub fn edit_pedal_button(id: String, is_added: bool, name: Signal<String>) -> AnyView {
    if !is_added {
        return edit_button(t("steps_edit"), move || open_steps(id.clone())).into_any();
    }
    let added = EditAdded {
        path: path_of(&id),
        edit: t("pedal_edit"),
        choose: t("steps_edit"),
        on_choose: Arc::new(move |()| open_steps(id.clone())),
        remove: t("pedal_remove"),
        remove_hint: t("pedal_remove_hint"),
    };
    edit_added_button(added, name).into_any()
}

fn pick<T: Clone + PartialEq + Send + Sync + 'static>(
    id: String,
    pick: impl Fn(&Enclosure, &Crescendo) -> T + Send + Sync + 'static,
) -> Memo<Option<T>> {
    part(move |console| {
        let enclosure = console.enclosures.iter().find(|e| e.id == id)?;
        Some(pick(enclosure, enclosure.crescendo.as_ref()?))
    })
}

/// Moves a pedal, and tells how many steps it has if it is a crescendo.
pub fn pedal_slider(id: String) -> impl IntoView {
    let find = {
        let id = id.clone();
        move |console: &Console| console.enclosures.iter().find(|e| e.id == id).cloned()
    };
    let enclosure = part(find);
    let scale = Memo::new(move |_| {
        PedalScale(enclosure.with(|e| Some(e.as_ref()?.crescendo.as_ref()?.scale.clone())))
    });
    let value = Memo::new(move |_| {
        let position = enclosure.with(|e| e.as_ref().map_or(0.0, |e| e.position));
        scale.with(|scale| scale.to_value(position))
    });
    let move_pedal = create_pedal_mover();
    let set = Callback::new(move |value: f64| {
        if let Some(index) = enclosure.with_untracked(|e| e.as_ref().map(|e| e.index)) {
            move_pedal(index, value / scale.with_untracked(PedalScale::open));
        }
    });
    let label = enclosure.with_untracked(|e| e.as_ref().map(|e| e.label.clone()));
    let describe = Callback::new(move |value| scale.with(|scale| scale.describe(value)));
    view! {
        <Slider
            label=label.unwrap_or_default()
            value=value
            min=0.0
            max=scale.with_untracked(PedalScale::open)
            step=1.0
            describe=Some(describe)
            on_move=set
            on_commit=set
        />
    }
}

/// On the tab with the stops, so that they can be drawn and taken into a step.
#[component]
pub fn CrescendoCard(id: String) -> impl IntoView {
    let is_empty = pick(id.clone(), |_, c| {
        c.stops.is_empty() && c.couplers.is_empty()
    });
    let is_open = RwSignal::new(is_empty.get_untracked() == Some(true));
    let table = id.clone();
    view! {
        <div class="flex flex-col gap-3">
            <div class="flex flex-wrap items-center justify-between gap-x-4">
                <div class="flex max-w-lg min-w-60 flex-1 text-sm">{pedal_slider(id)}</div>
                <Button
                    variant=Variant::Ghost
                    class="gap-1.5 text-sm text-muted-foreground"
                    attr:aria-expanded=move || is_open.get().to_string()
                    on:click=move |_| is_open.update(|is_open| *is_open = !*is_open)
                >
                    {t("steps_edit")}
                    {move || if is_open.get() { view! { <ChevronUp size=16 /> }.into_any() } else { view! { <ChevronDown size=16 /> }.into_any() }}
                </Button>
            </div>
            <Show when=move || is_open.get()>
                <CrescendoTable id=table.clone() />
            </Show>
        </div>
    }
}

#[component]
pub fn CrescendoDialog(id: String) -> impl IntoView {
    // It may take a moment until the page knows a pedal that was just added
    let name = pick(id.clone(), |enclosure, _| enclosure.label.clone());
    move || {
        let id = id.clone();
        name.get().map(|name| {
            view! {
                <Modal title=name width="max-w-[min(95vw,80rem)] sm:w-fit!" on_close=close()>
                    <div class="flex text-sm">{pedal_slider(id.clone())}</div>
                    <CrescendoTable id=id.clone() />
                    <DialogActions>{cancel_button(t("modal_btn_close"))}</DialogActions>
                </Modal>
            }
        })
    }
}

#[derive(Clone, PartialEq)]
struct Group {
    /// ID of the manual
    id: String,
    name: String,
    rows: Vec<Row>,
}

#[derive(Clone, PartialEq)]
struct Row {
    /// What the server calls it: "stop" or "coupler"
    kind: &'static str,
    id: String,
    name: String,
    /// Of a column or of the couplers, which gets some space above
    is_first: bool,
}

fn to_group(manual: &Manual) -> Group {
    let stops = 0..manual.stops.len();
    let stops = stops.filter(|&at| !manual.stops[at].is_key_noise).collect();
    let columns = to_columns(manual, stops).into_iter().enumerate();
    let stops = columns.flat_map(|(column, stops)| {
        let to_row = move |(i, at): (usize, usize)| {
            let stop = &manual.stops[at];
            Row {
                kind: "stop",
                id: stop.id.clone(),
                name: stop.short_name.clone().unwrap_or_else(|| stop.name.clone()),
                is_first: column > 0 && i == 0,
            }
        };
        stops.into_iter().enumerate().map(to_row)
    });
    let couplers = manual.couplers.iter().enumerate().map(|(i, coupler)| Row {
        kind: "coupler",
        id: coupler.id.clone(),
        name: coupler
            .short_name
            .clone()
            .unwrap_or_else(|| coupler.name.clone()),
        is_first: i == 0,
    });
    Group {
        id: manual.id.clone(),
        name: manual.short_name.clone(),
        rows: stops.chain(couplers).collect(),
    }
}

/// Sends a change of a pedal to the server.
fn save(request: impl Future<Output = Result<(), String>> + 'static) {
    spawn_local(async move {
        attempt(request, "err_save_fmt", None).await;
        refresh(Resource::Console);
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Question {
    Fill,
    Reset,
}

const NAME: &str =
    "sticky left-0 z-10 max-w-28 min-w-28 truncate bg-card pr-3 text-left font-normal sm:max-w-44";

/// The steps are the columns, the stops and couplers the rows.
#[component]
fn CrescendoTable(id: String) -> impl IntoView {
    let scale = pick(id.clone(), |_, crescendo| crescendo.scale.clone());
    let count = Memo::new(move |_| scale.with(|s| s.as_ref().map_or(0, |s| s.step_count)));
    let current = pick(id.clone(), |enclosure, crescendo| {
        crescendo.scale.find_step(enclosure.position)
    });
    let current = Memo::new(move |_| current.get().unwrap_or(0));
    let is_empty = pick(id.clone(), |_, c| {
        c.stops.is_empty() && c.couplers.is_empty()
    });
    let is_default = pick(id.clone(), |_, crescendo| crescendo.is_default);
    let is_default = move || is_default.get().flatten();
    let index = pick(id.clone(), |enclosure, _| enclosure.index);
    let groups = part(|console| {
        let mut manuals: Vec<&Manual> = console.manuals.iter().collect();
        manuals.sort_by_key(|manual| !manual.is_pedal);
        let groups = manuals.into_iter().map(to_group);
        Some(
            groups
                .filter(|group| !group.rows.is_empty())
                .collect::<Vec<_>>(),
        )
    });
    let is_filling = RwSignal::new(false);
    let asking = RwSignal::new(None::<Question>);
    let path = StoredValue::new(path_of(&id));
    let request_to = move |action: &str| format!("{}/{action}", path.get_value());

    let run = move |question: Question| match question {
        Question::Fill => {
            is_filling.set(true);
            let request = api::post_empty(request_to("fill"));
            spawn_local(async move {
                attempt(request, "err_save_fmt", None).await;
                is_filling.try_set(false);
                refresh(Resource::Console);
            });
        }
        Question::Reset => save(api::post_empty(request_to("reset"))),
    };
    let ask = move |question: Question| match is_empty.get_untracked() {
        Some(true) => run(question),
        _ => asking.set(Some(question)),
    };
    let set_count = Callback::new(move |count: String| {
        if let Ok(count) = count.parse::<u8>() {
            save(api::patch(path.get_value(), json!({ "step_count": count })));
        }
    });
    let take = move |_| {
        let step = current.get_untracked();
        save(api::post_empty(request_to(&format!("steps/{step}/take"))));
    };
    let move_pedal = create_pedal_mover();
    let move_to = move |step: u8| {
        let Some(index) = index.get_untracked() else {
            return;
        };
        let step = if step == current.get_untracked() {
            0
        } else {
            step
        };
        let position = scale.with_untracked(|s| s.as_ref().map(|s| s.find_position(step)));
        move_pedal(index, position.unwrap_or(0.0));
    };
    let counts: Vec<(String, String)> = (1..=MAX_STEPS)
        .map(|count| (count.to_string(), count.to_string()))
        .collect();

    let question_dialog = move |question: Question| {
        let (title, details, confirm) = match question {
            Question::Fill => ("steps_fill_ask", "steps_fill_hint", "steps_fill"),
            Question::Reset => ("steps_reset_ask", "steps_reset_hint", "steps_reset"),
        };
        let confirmed = move |_| {
            asking.set(None);
            run(question);
        };
        view! {
            <Modal title=t(title) on_close=Callback::new(move |()| asking.set(None))>
                <p class="text-sm text-muted-foreground">{t(details)}</p>
                <DialogActions>
                    <Button variant=Variant::Ghost on:click=move |_| asking.set(None)>
                        {t("modal_btn_cancel")}
                    </Button>
                    <Button variant=Variant::Primary on:click=confirmed>
                        {t(confirm)}
                    </Button>
                </DialogActions>
            </Modal>
        }
    };
    let table_id = id.clone();
    view! {
        <div class="flex min-h-0 flex-col gap-3 text-sm">
            <div class="flex flex-wrap items-center gap-x-4 gap-y-2">
                <span class="flex items-center gap-2 text-muted-foreground">
                    {t("steps_count")}
                    <SelectBox
                        label=t("steps_count")
                        value=Signal::derive(move || count.get().to_string())
                        choices=Signal::stored(counts)
                        on_select=set_count
                    />
                </span>
                <Button variant=Variant::Outline class="gap-1.5" disabled=Signal::derive(move || current.get() == 0) on:click=take>
                    <Save size=16 />
                    {t("step_take")}
                    {move || Some(current.get()).filter(|step| *step > 0).map(|step| format!(" → {step}"))}
                </Button>
                <Button variant=Variant::Outline class="gap-1.5" disabled=is_filling on:click=move |_| ask(Question::Fill)>
                    <span class="flex" class=(["animate-pulse"], move || is_filling.get())>
                        <WandSparkles size=16 />
                    </span>
                    {t("steps_fill")}
                </Button>
                <Show when=move || is_default().is_some()>
                    <Button variant=Variant::Outline class="gap-1.5" disabled=Signal::derive(move || is_default() == Some(true)) on:click=move |_| ask(Question::Reset)>
                        <RotateCcw size=16 />
                        {t("steps_reset")}
                    </Button>
                </Show>
                <p class="basis-full text-muted-foreground">{t("steps_hint")}</p>
            </div>
            <div class="max-h-[60dvh] min-h-0 overflow-auto">
                {move || {
                    groups.get().map(|groups| steps_table(table_id.clone(), count.get(), groups, current, move_to))
                }}
            </div>
            {move || asking.get().map(question_dialog)}
        </div>
    }
}

fn steps_table(
    id: String,
    count: u8,
    groups: Vec<Group>,
    current: Memo<u8>,
    move_to: impl Fn(u8) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    // One for each column, so that a movement only changes two of them
    let columns: Vec<(u8, Memo<bool>)> = (1..=count)
        .map(|step| (step, Memo::new(move |_| current.get() == step)))
        .collect();
    let number = move |(step, is_current): (u8, Memo<bool>)| {
        view! {
            <th class="sticky top-0 z-10 bg-card p-0">
                <button
                    type="button"
                    aria-pressed=move || is_current.get().to_string()
                    class="h-8 w-9 cursor-pointer rounded-sm font-semibold text-muted-foreground tabular-nums hover:bg-secondary aria-pressed:bg-foreground! aria-pressed:text-background"
                    on:click=move |_| move_to(step)
                >
                    {step}
                </button>
            </th>
        }
    };
    let numbers = columns.iter().copied().map(number).collect_view();
    let row = move |row: Row| step_row(id.clone(), row, &columns);
    let group = move |group: Group| {
        view! {
            <tbody>
                <tr>
                    <th class=format!("{NAME} pt-3 pb-1 font-bold! text-primary-text")>{group.name}</th>
                </tr>
                {group.rows.into_iter().map(row.clone()).collect_view()}
            </tbody>
        }
    };
    view! {
        <table data-crescendo class="border-separate border-spacing-px">
            <thead>
                <tr>
                    <th class=format!("{NAME} top-0 z-20! text-muted-foreground")>{t("steps_count")}</th>
                    {numbers}
                </tr>
            </thead>
            {groups.into_iter().map(group).collect_view()}
        </table>
    }
}

fn step_row(pedal: String, row: Row, columns: &[(u8, Memo<bool>)]) -> impl IntoView + use<> {
    let Row {
        kind,
        id,
        name,
        is_first,
    } = row;
    let wanted = id.clone();
    let steps = pick(pedal.clone(), move |_, crescendo| {
        let rows = match kind {
            "stop" => &crescendo.stops,
            _ => &crescendo.couplers,
        };
        let row = rows.iter().find(|row| row.id == wanted);
        row.map(|row| row.steps.clone()).unwrap_or_default()
    });
    let is_active = move |step: u8| {
        let has_step =
            |steps: &Option<BTreeSet<u8>>| steps.as_ref().is_some_and(|s| s.contains(&step));
        steps.with(has_step)
    };
    let path = StoredValue::new(path_of(&pedal));
    let target = StoredValue::new(id);
    let set = move |step: u8, active: bool| {
        let mut body = json!({ "active": active });
        body[kind] = Value::String(target.get_value());
        save(api::put(format!("{}/steps/{step}", path.get_value()), body));
    };
    let label = name.clone();
    let cell = move |&(step, is_current): &(u8, Memo<bool>)| {
        view! {
            <td class="p-0">
                <button
                    type="button"
                    aria-label=format!("{label}, {step}")
                    aria-pressed=move || is_active(step).to_string()
                    data-current=move || is_current.get().then_some("")
                    class="block h-7 w-9 cursor-pointer rounded-sm bg-secondary outline-none hover:bg-input focus-visible:ring-2 focus-visible:ring-primary data-current:bg-input aria-pressed:bg-primary/75 aria-pressed:hover:bg-primary/60 aria-pressed:data-current:bg-primary"
                    on:click=move |_| set(step, !untrack(|| is_active(step)))
                ></button>
            </td>
        }
    };
    let cells = columns.iter().map(cell).collect_view();
    let title = name.clone();
    view! {
        <tr class=if is_first { "*:pt-3" } else { "" }>
            <th title=title class=NAME>
                {name}
            </th>
            {cells}
        </tr>
    }
}
