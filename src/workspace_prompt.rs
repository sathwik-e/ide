//! Pickers and one-line text prompts in the command palette, for features
//! that need to ask something (an SSH host, a git URL, an extension name…).

use gpui_kit::*;

use super::Workspace;
use crate::{palette::Prompt, tasks::ProjectTask};

/// What the person did with a prompt.
pub enum Answer {
    /// Picked an item; carries the item's value.
    Picked(String),
    /// Typed text and pressed Enter (only for free-text prompts).
    Typed(String),
}

pub type OnAnswer = Box<dyn FnOnce(&mut Workspace, Answer, &mut Window, &mut Context<Workspace>)>;

/// A prompt waiting to be shown by `open_palette`.
pub struct PendingPrompt {
    pub items: Vec<ProjectTask>,
    pub prompt: Prompt,
}

impl Workspace {
    /// Show a picker of `(label, value)` items. With `free_text`, typing
    /// something that matches nothing and pressing Enter answers with the text.
    pub(super) fn ask(
        &mut self,
        placeholder: &str,
        empty_hint: &str,
        items: Vec<(String, String)>,
        free_text: bool,
        on_answer: impl FnOnce(&mut Workspace, Answer, &mut Window, &mut Context<Workspace>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = Prompt {
            placeholder: placeholder.to_string(),
            empty_hint: empty_hint.to_string(),
            free_text,
            ..Default::default()
        };
        self.ask_with(prompt, items, on_answer, window, cx);
    }

    /// [`Self::ask`] with every option of the prompt (an icon, text already
    /// typed).
    pub(super) fn ask_with(
        &mut self,
        prompt: Prompt,
        items: Vec<(String, String)>,
        on_answer: impl FnOnce(&mut Workspace, Answer, &mut Window, &mut Context<Workspace>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_palette(window, cx);
        self.prompt_items = Some(PendingPrompt {
            items: items.into_iter().map(|(label, command)| ProjectTask { label, command }).collect(),
            prompt,
        });
        self.prompt_answer = Some(Box::new(on_answer));
        self.open_palette("!task", window, cx);
    }

    /// Ask for one line of text.
    pub(super) fn ask_text(
        &mut self,
        placeholder: &str,
        on_text: impl FnOnce(&mut Workspace, String, &mut Window, &mut Context<Workspace>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask(
            placeholder,
            "Type, then press Enter",
            Vec::new(),
            true,
            move |this, answer, window, cx| {
                let text = match answer {
                    Answer::Picked(t) | Answer::Typed(t) => t,
                };
                if !text.trim().is_empty() {
                    on_text(this, text.trim().to_string(), window, cx);
                }
            },
            window,
            cx,
        );
    }
}
