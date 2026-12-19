//! The dialogs the host puts up on a panel's behalf, built from termide's
//! own modal widgets, and the `PanelCommand` each answer goes back as.
//!
//! Every `ActiveModal` renders and takes input standalone, so the host can
//! show any of them; what is specific is routing the answer. The prompts a
//! panel raises as `PanelEvent`s with a `Custom(action)` are routed here.
//! Anything else (a commit dialog, save-as...) is opened by the tool through
//! `Tool::take_modal` / `HostCtx::open_modal` and answered to the tool.

use std::any::Any;

use termide_core::{ConfirmAction, InputAction, PanelCommand, PanelEvent, SelectAction};
use termide_modal::{
    ActiveModal, ChoiceModal, ConfirmModal, InfoModal, InputModal, ModalOutput, ModalResult,
    SelectModal,
};

/// What to do with a dialog's answer.
pub enum ModalToken {
    /// Nothing: an information or error box.
    None,
    /// `PanelCommand::Confirmed { action }` when the answer is yes.
    Confirm(String),
    /// `PanelCommand::InputSubmitted { action, text }`.
    Input(String),
    /// `PanelCommand::SelectionMade { action, index }`.
    Select(String),
    /// Hand the answer to `Tool::on_modal_result` with this token.
    Tool(Box<dyn Any>),
}

/// An error box with one button.
pub fn error(message: String) -> ActiveModal {
    let title = termide_i18n::t().modal_error_title();
    let lines = vec![(String::new(), message)];
    ActiveModal::Info(Box::new(InfoModal::new(title, lines)))
}

/// The help box: a tool's keys and what they do.
pub fn help(keys: &[(&str, &str)]) -> ActiveModal {
    let lines = keys
        .iter()
        .map(|(key, does)| (key.to_string(), does.to_string()))
        .collect();
    ActiveModal::Info(Box::new(InfoModal::new("keys", lines)))
}

/// The dialog a panel event asks for, or the event back when it is not a
/// prompt the host answers by itself.
pub fn from_event(event: PanelEvent) -> Result<(ModalToken, ActiveModal), PanelEvent> {
    let t = termide_i18n::t();
    match event {
        PanelEvent::ShowConfirm {
            message,
            on_confirm: ConfirmAction::Custom(action),
        } => {
            // As in termide: a panel's own confirmation is often destructive,
            // so it starts on "No".
            let modal = ConfirmModal::new(t.modal_confirm_title(), message).defaulting_to_no();
            Ok((
                ModalToken::Confirm(action),
                ActiveModal::Confirm(Box::new(modal)),
            ))
        }
        PanelEvent::ShowInput {
            prompt,
            initial_value,
            on_submit: InputAction::Custom(action),
        } => {
            let modal = InputModal::with_default(t.modal_input_title(), prompt, initial_value);
            Ok((
                ModalToken::Input(action),
                ActiveModal::Input(Box::new(modal)),
            ))
        }
        PanelEvent::ShowSelect {
            title,
            options,
            on_select: SelectAction::Custom(action),
        } => {
            let modal = SelectModal::single(title, "", options);
            Ok((
                ModalToken::Select(action),
                ActiveModal::Select(Box::new(modal)),
            ))
        }
        PanelEvent::ShowChoice {
            title,
            message,
            buttons,
            on_select: SelectAction::Custom(action),
        } => {
            let message = (!message.is_empty()).then_some(message);
            let modal = ChoiceModal::new(title, message, buttons);
            Ok((
                ModalToken::Select(action),
                ActiveModal::Choice(Box::new(modal)),
            ))
        }
        other => Err(other),
    }
}

/// The command that carries a host-routed answer back to the panel. `None`
/// when the dialog was cancelled or needs no answer: a cancelled prompt
/// leaves the panel as it was, as in termide.
pub fn answer(
    token: ModalToken,
    result: &ModalResult<ModalOutput>,
) -> Option<PanelCommand<'static>> {
    let ModalResult::Confirmed(value) = result else {
        return None;
    };
    match token {
        ModalToken::None | ModalToken::Tool(_) => None,
        ModalToken::Confirm(action) => value
            .get::<bool>()
            .copied()
            .unwrap_or(false)
            .then_some(PanelCommand::Confirmed { action }),
        ModalToken::Input(action) => {
            let text = value.get::<String>()?.clone();
            Some(PanelCommand::InputSubmitted { action, text })
        }
        ModalToken::Select(action) => {
            // A list answers with the rows picked, a row of buttons with the
            // one pressed.
            let index = value
                .get::<Vec<usize>>()
                .and_then(|picked| picked.first().copied())
                .or_else(|| value.get::<usize>().copied())?;
            Some(PanelCommand::SelectionMade { action, index })
        }
    }
}
