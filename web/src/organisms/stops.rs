use crate::atoms::select_box::SelectBox;
use crate::atoms::tile::{Look, Tile};
use crate::molecules::section_head::SectionHead;
use crate::shared::api;
use crate::shared::api::Stop;
use crate::shared::connection::{Resource, refresh, start_learning};
use crate::shared::format::{division_name, group_stops, stop_name};
use crate::shared::store::{
    Action, ActionKind, Dialog, attempt, attempt_spawn, channel_choices, open_dialog, store, t, tf,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

fn set_stop(index: usize, channel: u8, active: bool) {
    store().stops.update(|stops| {
        if let Some(stop) = stops.iter_mut().find(|stop| stop.index == index) {
            stop.active_channels.retain(|other| *other != channel);
            if active {
                stop.active_channels.push(channel);
            }
        }
    });
    spawn_local(async move {
        let request = api::post(
            format!("/stops/{index}/channels/{channel}"),
            json!({ "active": active }),
        );
        if attempt(request, "err_stop_toggle_fmt", None)
            .await
            .is_none()
        {
            refresh(Resource::Stops);
        }
    });
}

fn open_stop_actions(stop: Stop, channel: u8) {
    let index = stop.index;
    let number = channel + 1;
    let learn = move |is_enable: bool| {
        start_learning(
            json!({ "target": "stop", "stop_index": index, "channel": channel, "is_enable": is_enable }),
        )
    };
    let cleared = tf(
        "toast_cleared_stop_fmt",
        &[("name", &stop.name), ("num", &number)],
    );
    let actions = vec![
        Action::new(t("stop_action_learn_enable"), move || learn(true)),
        Action::new(t("stop_action_learn_disable"), move || learn(false)),
        Action::new(t("stop_action_clear"), move || {
            attempt_spawn(
                api::delete(format!("/midi-bindings/stop/{index}/{channel}")),
                "err_clear_fmt",
                Some(cleared.clone()),
            )
        })
        .kind(ActionKind::Destructive),
    ];
    open_dialog(Dialog::Actions {
        title: stop.name,
        description: Some(tf("stop_actions_channel_fmt", &[("num", &number)])),
        actions,
    });
}

#[component]
pub fn StopsSection() -> impl IntoView {
    let s = store();
    // Only the names: switching a stop doesn't build the tiles again.
    let divisions = Memo::new(move |_| {
        s.stops.with(|stops| {
            group_stops(stops)
                .into_iter()
                .map(|(division, places)| {
                    let tiles: Vec<_> = places
                        .into_iter()
                        .map(|place| {
                            (
                                place,
                                stop_name(&stops[place]).to_string(),
                                stops[place].name.clone(),
                            )
                        })
                        .collect();
                    (
                        division_name(&division, &t("default_division_heading")),
                        tiles,
                    )
                })
                .collect::<Vec<_>>()
        })
    });
    let tile = move |(place, shown, name): (usize, String, String)| {
        let stop = move || s.stops.with_untracked(|stops| stops.get(place).cloned());
        let is_active = Signal::derive(move || {
            let channel = s.channel.get();
            s.stops.with(|stops| {
                stops
                    .get(place)
                    .is_some_and(|stop| stop.active_channels.contains(&channel))
            })
        });
        let tap = move |_| {
            if let Some(stop) = stop() {
                set_stop(
                    stop.index,
                    s.channel.get_untracked(),
                    !is_active.get_untracked(),
                );
            }
        };
        let long = move |_| {
            if let Some(stop) = stop() {
                open_stop_actions(stop, s.channel.get_untracked());
            }
        };
        view! {
            <Tile look=Look::Small active=is_active title=name on_tap=Callback::new(tap) on_long=Some(Callback::new(long))>
                {shown}
            </Tile>
        }
    };
    view! {
        <SectionHead title=t("tab_stops") hint=t("stops_channel_hint")>
            <label class="flex items-center gap-3">
                <span>{t("stops_channel_label")}</span>
                <SelectBox
                    label=t("stops_channel_label")
                    value=Signal::derive(move || s.channel.get().to_string())
                    choices=channel_choices()
                    on_select=Callback::new(move |channel: String| s.channel.set(channel.parse().unwrap_or(0)))
                />
            </label>
        </SectionHead>
        <div class="flex flex-col gap-4">
            {move || {
                divisions
                    .get()
                    .into_iter()
                    .map(|(division, tiles)| {
                        view! {
                            <section class="rounded-lg border border-l-4 border-l-primary bg-card p-3.5">
                                <h3 class="mb-3 border-b pb-2 text-base font-bold tracking-wide text-primary">{division}</h3>
                                <div class="grid grid-cols-2 gap-1.5 sm:grid-cols-[repeat(auto-fill,minmax(170px,1fr))]">{tiles.into_iter().map(tile).collect_view()}</div>
                            </section>
                        }
                    })
                    .collect_view()
            }}
        </div>
    }
}
