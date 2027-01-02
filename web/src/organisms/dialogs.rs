use crate::organisms::added_manuals::ChooseStopsDialog;
use crate::organisms::confirm_dialog::confirm_dialog;
use crate::organisms::control_dialog::ControlDialog;
use crate::organisms::crescendo::CrescendoDialog;
use crate::organisms::file_browser::FileBrowser;
use crate::organisms::mapping_dialog::MappingDialog;
use crate::organisms::menu_dialog::MenuDialog;
use crate::organisms::name_dialog::NameDialog;
use crate::organisms::piece_dialog::PieceDialog;
use crate::organisms::rename_combination_dialog::RenameCombinationDialog;
use crate::organisms::rename_recording_dialog::RenameRecordingDialog;
use crate::shared::store::{Dialog, store};
use leptos::prelude::*;

/// The dialog that the user has opened, if any.
#[component]
pub fn Dialogs() -> impl IntoView {
    let dialog = store().dialog;
    move || {
        dialog.get().map(|dialog| match dialog {
            Dialog::Control {
                control,
                title,
                description,
                actions,
            } => view! { <ControlDialog control=control title=title description=description actions=actions /> }
                .into_any(),
            Dialog::Confirm {
                question,
                details,
                confirm,
                on_confirm,
            } => confirm_dialog(question, details, confirm, on_confirm).into_any(),
            Dialog::Name {
                title,
                label,
                description,
                name,
                max_number,
                on_save,
            } => view! {
                <NameDialog title=title label=label description=description name=name max_number=max_number on_save=on_save />
            }
            .into_any(),
            Dialog::Menu { title, actions } => view! { <MenuDialog title=title actions=actions /> }.into_any(),
            Dialog::ChooseStops(id) => view! { <ChooseStopsDialog id=id /> }.into_any(),
            Dialog::Crescendo(id) => view! { <CrescendoDialog id=id /> }.into_any(),
            Dialog::Piece { piece, concert } => view! { <PieceDialog piece=piece concert=concert /> }.into_any(),
            Dialog::RenameCombination(combination) => {
                view! { <RenameCombinationDialog combination=combination /> }.into_any()
            }
            Dialog::RenameRecording(recording) => {
                view! { <RenameRecordingDialog recording=recording /> }.into_any()
            }
            Dialog::Files {
                title,
                extensions,
                on_pick,
            } => view! { <FileBrowser title=title extensions=extensions on_pick=on_pick /> }
                .into_any(),
            Dialog::Mapping(name) => view! { <MappingDialog name=name /> }.into_any(),
        })
    }
}
