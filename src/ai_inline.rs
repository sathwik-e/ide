//! AI inline suggestions: grey text at the cursor that Tab accepts.
//!
//! After a pause in typing (the editor debounces), the code around the
//! cursor goes to the assistant's provider with a request for only the text
//! that belongs at the cursor. Nothing is sent unless the assistant is set
//! up and Settings → Assistant → *Inline suggestions* is on.

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
};

use anyhow::Result;
use gpui_kit::component::input::Rope;
use gpui_kit::{App, AppContext as _, Task, Window};
use lsp_types::{InlineCompletionContext, InlineCompletionItem, InlineCompletionResponse};
use serde_json::{Value, json};

use crate::settings::{AiSettings, Settings};

/// How much code goes with a request, in bytes, before and after the cursor.
const BEFORE: usize = 6000;
const AFTER: usize = 1500;
/// Longest suggestion shown, in lines.
const MAX_LINES: usize = 16;

pub struct InlineSuggestions {
    pub path: PathBuf,
    pub language: String,
    /// The last request's code and its answer, so moving away and back (or a
    /// repeated debounce) doesn't ask again.
    last: Rc<RefCell<Option<(String, String)>>>,
}

impl InlineSuggestions {
    pub fn new(path: PathBuf, language: String) -> Rc<Self> {
        Rc::new(Self { path, language, last: Rc::new(RefCell::new(None)) })
    }

    /// Whether suggestions are on and the assistant has a key.
    pub fn enabled(cx: &App) -> bool {
        let ai = &Settings::get(cx).ai;
        ai.enabled && ai.inline_suggestions && !ai.active().api_key.trim().is_empty()
    }

    pub fn suggest(
        &self,
        rope: &Rope,
        offset: usize,
        _trigger: InlineCompletionContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<InlineCompletionResponse>> {
        let empty = || Task::ready(Ok(InlineCompletionResponse::Array(Vec::new())));
        if !Self::enabled(cx) {
            return empty();
        }
        let text = rope.to_string();
        let Some((prefix, suffix)) = context(&text, offset) else { return empty() };
        let key = format!("{prefix}\u{0}{suffix}");
        if let Some((k, answer)) = self.last.borrow().as_ref() {
            if *k == key {
                return Task::ready(Ok(response(answer.clone())));
            }
        }
        let ai = Settings::get(cx).ai.clone();
        let file = self.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let language = crate::icons::language_label(&self.language);
        let (prefix, suffix) = (prefix.to_string(), suffix.to_string());
        let task = cx.background_spawn(async move {
            let raw = request(&ai, &file, &language, &prefix, &suffix)?;
            anyhow::Ok(clean(&raw, &prefix, &suffix))
        });
        let cache = self.last.clone();
        cx.spawn(async move |_| {
            let answer: String = task.await?;
            *cache.borrow_mut() = Some((key, answer.clone()));
            Ok(response(answer))
        })
    }
}

fn response(answer: String) -> InlineCompletionResponse {
    if answer.is_empty() {
        return InlineCompletionResponse::Array(Vec::new());
    }
    InlineCompletionResponse::Array(vec![InlineCompletionItem {
        insert_text: answer,
        filter_text: None,
        range: None,
        command: None,
        insert_text_format: None,
    }])
}

/// The code before and after `offset`, or `None` where a suggestion makes no
/// sense: in the middle of a word, or with code after the cursor on the line
/// (other than closing brackets and quotes).
pub fn context(text: &str, offset: usize) -> Option<(&str, &str)> {
    if offset > text.len() || !text.is_char_boundary(offset) {
        return None;
    }
    let rest = text[offset..].split('\n').next().unwrap_or("");
    if !rest.trim().chars().all(|c| matches!(c, ')' | ']' | '}' | '"' | '\'' | '`' | ';' | ',' | '>')) {
        return None;
    }
    let line_start = text[..offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line = &text[line_start..offset];
    // Nothing typed on an empty file isn't worth a request.
    if text[..offset].trim().is_empty() {
        return None;
    }
    // Right after a word character that continues into the next character
    // ("fo|o") would split a word.
    if line.chars().last().is_some_and(|c| c.is_alphanumeric())
        && text[offset..].chars().next().is_some_and(|c| c.is_alphanumeric())
    {
        return None;
    }
    let mut start = offset.saturating_sub(BEFORE);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let mut end = (offset + AFTER).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Some((&text[start..offset], &text[offset..end]))
}

const SYSTEM: &str = "You are a code completion engine inside a code editor. You see a file with the marker <CURSOR> where the user's cursor is. Reply with only the exact text to insert at the cursor: the rest of the current line, or a few lines that finish the statement or block the user has started. Match the file's style and indentation. Never repeat code that is already before or after the cursor. No explanations, no Markdown, no code fences. If nothing useful fits, reply with nothing.";

fn user_message(file: &str, language: &str, prefix: &str, suffix: &str) -> String {
    format!("File: {file} ({language})\n\n{prefix}<CURSOR>{suffix}")
}

/// Ask the provider for the text at the cursor (blocking; run it off the
/// main thread).
fn request(ai: &AiSettings, file: &str, language: &str, prefix: &str, suffix: &str) -> Result<String> {
    let provider = ai.active();
    let model = if ai.inline_model.trim().is_empty() { provider.model.trim().to_string() } else { ai.inline_model.trim().to_string() };
    let user = user_message(file, language, prefix, suffix);
    let agent = crate::ai::agent();
    let read = |response: ureq::http::Response<ureq::Body>| -> Result<Value> {
        let status = response.status().as_u16();
        if status >= 400 {
            anyhow::bail!(crate::ai::api_error(status, response.into_body()));
        }
        let text = response.into_body().into_with_config().limit(1024 * 1024).read_to_string()?;
        Ok(serde_json::from_str(&text)?)
    };
    match ai.provider.as_str() {
        "openai" => {
            let body = json!({
                "model": model,
                "messages": [{"role": "system", "content": SYSTEM}, {"role": "user", "content": user}],
                "max_completion_tokens": 1024,
            });
            let v = read(
                agent
                    .post("https://api.openai.com/v1/chat/completions")
                    .header("Authorization", &format!("Bearer {}", provider.api_key))
                    .header("Content-Type", "application/json")
                    .send(body.to_string())?,
            )?;
            Ok(v.pointer("/choices/0/message/content").and_then(|t| t.as_str()).unwrap_or("").to_string())
        }
        "gemini" => {
            let model: String = model
                .bytes()
                .map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
                .collect();
            let body = json!({
                "systemInstruction": { "parts": [{ "text": SYSTEM }] },
                "contents": [{ "role": "user", "parts": [{ "text": user }] }],
                "generationConfig": { "maxOutputTokens": 1024 },
            });
            let v = read(
                agent
                    .post(&format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"))
                    .header("x-goog-api-key", &provider.api_key)
                    .header("Content-Type", "application/json")
                    .send(body.to_string())?,
            )?;
            let mut out = String::new();
            for p in v.pointer("/candidates/0/content/parts").and_then(|p| p.as_array()).into_iter().flatten() {
                out.push_str(p.get("text").and_then(|t| t.as_str()).unwrap_or(""));
            }
            Ok(out)
        }
        _ => {
            // Anthropic Messages API over plain HTTP (Rust has no official
            // SDK). Low effort keeps the wait short; the reply is a few lines.
            let model = if model.is_empty() { "claude-opus-5-5".to_string() } else { model };
            let mut body = json!({
                "model": model,
                "max_tokens": 2048,
                "system": SYSTEM,
                "messages": [{"role": "user", "content": user}],
                "output_config": { "effort": "low" },
            });
            let supports_fallback = matches!(
                model.as_str(),
                "claude-opus-5-5" | "claude-opus-5" | "claude-fable-5-2" | "claude-fable-5-1" | "claude-sonnet-5-5"
            );
            let mut req = agent
                .post("https://api.anthropic.com/v1/messages")
                .header("x-api-key", &provider.api_key)
                .header("anthropic-version", "2026-10-21")
                .header("Content-Type", "application/json");
            if supports_fallback {
                body["fallbacks"] = json!("default");
                req = req.header("anthropic-beta", "server-side-fallback-2026-07-01");
            }
            let v = read(req.send(body.to_string())?)?;
            match v.get("stop_reason").and_then(|s| s.as_str()) {
                // A declined request or a cut-off answer shows nothing.
                Some("refusal") | Some("max_tokens") => return Ok(String::new()),
                _ => {}
            }
            let mut out = String::new();
            for block in v.get("content").and_then(|c| c.as_array()).into_iter().flatten() {
                if block.get("type").and_then(|t| t.as_str()) == Some("text") {
                    out.push_str(block.get("text").and_then(|t| t.as_str()).unwrap_or(""));
                }
            }
            Ok(out)
        }
    }
}

/// Tidy a model's answer into text to insert: no fences, no repeat of what's
/// already on the line before the cursor or right after it, a few lines at
/// most.
pub fn clean(raw: &str, prefix: &str, suffix: &str) -> String {
    let mut s = raw.trim_end().to_string();
    // Code fences, if the model added them anyway.
    if s.trim_start().starts_with("```") {
        let inner: Vec<&str> = s.trim_start().lines().skip(1).collect();
        let mut inner = inner.join("\n");
        if let Some(i) = inner.rfind("```") {
            inner.truncate(i);
        }
        s = inner.trim_end().to_string();
    }
    s = s.replace("<CURSOR>", "");
    // An answer that starts by repeating the current line: keep what's new.
    let line = prefix.rsplit('\n').next().unwrap_or("");
    let trimmed = line.trim_start();
    if !trimmed.is_empty() {
        if let Some(rest) = s.strip_prefix(line) {
            s = rest.to_string();
        } else if let Some(rest) = s.trim_start().strip_prefix(trimmed) {
            s = rest.to_string();
        }
    }
    // At the start of an empty line the model often drops the indentation
    // the line already has; it's fine either way, but don't double it.
    if line.chars().all(|c| c == ' ' || c == '\t') && !line.is_empty() {
        if let Some(rest) = s.strip_prefix(line) {
            s = rest.to_string();
        }
    }
    // Don't repeat what follows the cursor (closing brackets on the line).
    let after = suffix.split('\n').next().unwrap_or("").trim();
    if !after.is_empty() {
        let first_line_end = s.find('\n').unwrap_or(s.len());
        if s[..first_line_end].trim_end().ends_with(after) {
            let cut = s[..first_line_end].trim_end().len() - after.len();
            s = format!("{}{}", &s[..cut], &s[first_line_end..]);
        }
    }
    let lines: Vec<&str> = s.lines().collect();
    if lines.len() > MAX_LINES {
        s = lines[..MAX_LINES].join("\n");
    }
    if s.trim().is_empty() { String::new() } else { s.trim_end().to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn only_where_a_suggestion_fits() {
        assert!(context("def f(x):\n    return ", 21).is_some());
        assert!(context("print(", 6).is_some());
        assert!(context("foo(bar)", 4).is_none()); // code after the cursor
        assert!(context("foo)", 3).is_some()); // only a closing bracket
        assert!(context("abc", 1).is_none()); // inside a word
        assert!(context("   ", 3).is_none()); // nothing written yet
        let (before, after) = context("ab\n)", 3).unwrap();
        assert_eq!((before, after), ("ab\n", ")"));
        assert!(context("ab\ncd", 3).is_none());
    }

    #[core::prelude::v1::test]
    fn cleans_answers() {
        assert_eq!(clean("```python\nreturn x\n```", "def f():\n    ", ""), "return x");
        assert_eq!(clean("    return x + 1", "def f(x):\n    return ", ""), "x + 1");
        assert_eq!(clean("return x + 1", "def f(x):\n    return ", ""), "x + 1");
        assert_eq!(clean("a, b)", "f(", ")"), "a, b");
        assert_eq!(clean("   \n", "x", ""), "");
        let long: String = (0..30).map(|i| format!("line{i}\n")).collect();
        assert_eq!(clean(&long, "", "").lines().count(), MAX_LINES);
    }
}
