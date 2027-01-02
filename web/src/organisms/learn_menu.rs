use crate::shared::connection::operate;
use crate::shared::panel_logic::Learnable;
use crate::shared::store::{Action, ActionKind, Dialog, open_dialog, t};
use serde_json::json;

/// Asks which MIDI event to learn for a stop, coupler or combination.
pub fn open_learn_menu((kind, item): Learnable) {
    let index = item.index;
    let learn = move |enable: bool| {
        operate(vec![
            json!({ "action": "learn", "target": kind, "index": index, "enable": enable }),
        ])
    };
    let mut actions = if kind == "combination" {
        vec![Action::new(t("console_learn_trigger"), move || learn(true))]
    } else {
        vec![
            Action::new(t("console_learn_on"), move || learn(true)),
            Action::new(t("console_learn_off"), move || learn(false)),
        ]
    };
    if item.binding.is_some() {
        let clear = move || {
            operate(vec![
                json!({ "action": "clear_binding", "target": kind, "index": index }),
            ])
        };
        actions.push(Action::new(t("console_learn_clear"), clear).kind(ActionKind::Destructive));
    }
    let description = item.binding.map(|binding| format!("MIDI: {binding}"));
    open_dialog(Dialog::Actions {
        title: item.name,
        description,
        actions,
    });
}
