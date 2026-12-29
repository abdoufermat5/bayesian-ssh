//! Reusable single-line UTF-8 text input state and recessed GPUI renderer.

use gpui::{Div, ElementId, Keystroke, Stateful, div, prelude::*, px};

use crate::theme_bridge::{PaletteTokens, icon};

/// Editable single-line text field state tracked by character cursor offset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextFieldState {
    pub value: String,
    /// Character index in `0..=self.value.chars().count()`.
    pub cursor: usize,
    pub placeholder: String,
}

impl TextFieldState {
    /// Creates an empty text field with the given placeholder label.
    #[must_use]
    pub fn new(placeholder: impl Into<String>) -> Self {
        Self {
            value: String::new(),
            cursor: 0,
            placeholder: placeholder.into(),
        }
    }

    /// Creates a pre-populated text field with the cursor positioned at the end.
    #[must_use]
    pub fn with_value(placeholder: impl Into<String>, value: impl Into<String>) -> Self {
        let value = value.into();
        let cursor = value.chars().count();
        Self {
            value,
            cursor,
            placeholder: placeholder.into(),
        }
    }

    /// Clears the field contents and resets the cursor to `0`.
    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    /// Replaces the field value and places the cursor at the end.
    pub fn set_value(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.cursor = self.value.chars().count();
    }

    /// Processes a GPUI [`Keystroke`] and optional clipboard contents.
    ///
    /// Returns `true` when the keystroke mutated state or was consumed by this field.
    pub fn handle_key(&mut self, ks: &Keystroke, clipboard_text: Option<String>) -> bool {
        let char_len = self.value.chars().count();
        if self.cursor > char_len {
            self.cursor = char_len;
        }

        let cmd_or_ctrl = ks.modifiers.control || ks.modifiers.platform;
        let key = ks.key.as_str();

        if cmd_or_ctrl && !ks.modifiers.alt {
            match key {
                "v" | "V" => {
                    if let Some(clip) = clipboard_text {
                        let single_line = clip.replace('\r', "").replace('\n', " ");
                        let trimmed = single_line.trim();
                        if !trimmed.is_empty() {
                            let byte_idx = byte_index_at_char(&self.value, self.cursor);
                            self.value.insert_str(byte_idx, trimmed);
                            self.cursor += trimmed.chars().count();
                        }
                    }
                    return true;
                }
                "u" | "U" => {
                    self.clear();
                    return true;
                }
                "a" | "A" => {
                    self.cursor = 0;
                    return true;
                }
                "e" | "E" => {
                    self.cursor = char_len;
                    return true;
                }
                _ => return false,
            }
        }

        if !cmd_or_ctrl && !ks.modifiers.alt {
            match key {
                "backspace" => {
                    if self.cursor > 0 {
                        let start = byte_index_at_char(&self.value, self.cursor - 1);
                        let end = byte_index_at_char(&self.value, self.cursor);
                        self.value.replace_range(start..end, "");
                        self.cursor -= 1;
                    }
                    return true;
                }
                "delete" => {
                    if self.cursor < char_len {
                        let start = byte_index_at_char(&self.value, self.cursor);
                        let end = byte_index_at_char(&self.value, self.cursor + 1);
                        self.value.replace_range(start..end, "");
                    }
                    return true;
                }
                "left" => {
                    self.cursor = self.cursor.saturating_sub(1);
                    return true;
                }
                "right" => {
                    self.cursor = (self.cursor + 1).min(char_len);
                    return true;
                }
                "home" => {
                    self.cursor = 0;
                    return true;
                }
                "end" => {
                    self.cursor = char_len;
                    return true;
                }
                "space" => {
                    let byte_idx = byte_index_at_char(&self.value, self.cursor);
                    self.value.insert(byte_idx, ' ');
                    self.cursor += 1;
                    return true;
                }
                "enter" | "escape" | "tab" | "up" | "down" | "pageup" | "pagedown" => {
                    return false;
                }
                _ => {}
            }
        }

        if cmd_or_ctrl {
            return false;
        }

        if let Some(text) = ks
            .key_char
            .as_deref()
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        {
            let byte_idx = byte_index_at_char(&self.value, self.cursor);
            self.value.insert_str(byte_idx, text);
            self.cursor += text.chars().count();
            return true;
        }

        false
    }
}

/// Renders a masked 32px-high secret input (bullets only; never displays raw characters).
pub fn render_secret_field(
    id: impl Into<ElementId>,
    state: &TextFieldState,
    focused: bool,
    icon_name: Option<&'static str>,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let masked = TextFieldState {
        value: "•".repeat(state.value.chars().count()),
        cursor: state.cursor,
        placeholder: state.placeholder.clone(),
    };
    render_text_field(id, &masked, focused, icon_name, tokens)
}

/// Renders a recessed 32px-high single-line text input with optional leading SVG icon and caret.
pub fn render_text_field(
    id: impl Into<ElementId>,
    state: &TextFieldState,
    focused: bool,
    icon_name: Option<&'static str>,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let border_color = if focused {
        tokens.accent_sage
    } else {
        tokens.border_subtle
    };
    let hover_border = if focused {
        tokens.accent_sage
    } else {
        tokens.border_strong
    };
    let icon_color = if focused {
        tokens.accent_sage
    } else {
        tokens.text_muted
    };

    let caret = || {
        div()
            .w(px(1.5))
            .h(px(15.0))
            .rounded(px(1.0))
            .flex_shrink_0()
            .bg(tokens.accent_sage)
    };

    let content = if state.value.is_empty() {
        div()
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .text_size(px(12.5))
            .whitespace_nowrap()
            .when(focused, |el| el.child(caret()))
            .child(
                div()
                    .text_color(tokens.text_muted)
                    .child(state.placeholder.clone()),
            )
    } else {
        let clamped_cursor = state.cursor.min(state.value.chars().count());
        let split_byte = byte_index_at_char(&state.value, clamped_cursor);
        let (before, after) = state.value.split_at(split_byte);

        div()
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .text_size(px(12.5))
            .whitespace_nowrap()
            // Keep the caret and newly typed suffix visible inside narrow fields (e.g. long URLs).
            .when(focused && after.is_empty(), |el| el.justify_end())
            .when(!before.is_empty(), |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .text_color(tokens.text_primary)
                        .child(before.to_owned()),
                )
            })
            .when(focused, |el| el.child(caret()))
            .when(!after.is_empty(), |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .text_color(tokens.text_primary)
                        .child(after.to_owned()),
                )
            })
    };

    div()
        .id(id)
        .flex()
        .items_center()
        .w_full()
        .h(px(32.0))
        .px(px(10.0))
        .gap(px(8.0))
        .rounded(px(7.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(border_color)
        .overflow_hidden()
        .cursor_text()
        .hover(move |s| s.border_color(hover_border))
        .when_some(icon_name, |el, name| el.child(icon(name, 14.0, icon_color)))
        .child(content)
}

#[inline]
fn byte_index_at_char(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(idx, _)| idx)
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers;

    use super::*;

    fn key(name: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: name.to_owned(),
            key_char: None,
        }
    }

    fn typed(ch: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: ch.to_owned(),
            key_char: Some(ch.to_owned()),
        }
    }

    fn ctrl(name: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: name.to_owned(),
            key_char: None,
        }
    }

    fn cmd(name: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            key: name.to_owned(),
            key_char: None,
        }
    }

    #[test]
    fn cursor_movement_and_bounds() {
        let mut field = TextFieldState::with_value("Host", "prod-01");
        assert_eq!(field.cursor, 7);

        assert!(field.handle_key(&key("right"), None));
        assert_eq!(field.cursor, 7);

        assert!(field.handle_key(&key("left"), None));
        assert!(field.handle_key(&key("left"), None));
        assert_eq!(field.cursor, 5);

        assert!(field.handle_key(&key("home"), None));
        assert_eq!(field.cursor, 0);

        assert!(field.handle_key(&key("left"), None));
        assert_eq!(field.cursor, 0);

        assert!(field.handle_key(&key("end"), None));
        assert_eq!(field.cursor, 7);

        assert!(field.handle_key(&ctrl("a"), None));
        assert_eq!(field.cursor, 0);

        assert!(field.handle_key(&ctrl("e"), None));
        assert_eq!(field.cursor, 7);
    }

    #[test]
    fn utf8_insertion_backspace_and_delete() {
        let mut field = TextFieldState::new("Search hosts");
        assert!(field.handle_key(&typed("é"), None));
        assert!(field.handle_key(&typed("日"), None));
        assert!(field.handle_key(&key("space"), None));
        assert!(field.handle_key(&typed("🔒"), None));
        assert_eq!(field.value, "é日 🔒");
        assert_eq!(field.cursor, 4);

        // Move left twice (between '日' and ' ') and insert a multi-byte char.
        assert!(field.handle_key(&key("left"), None));
        assert!(field.handle_key(&key("left"), None));
        assert_eq!(field.cursor, 2);
        assert!(field.handle_key(&typed("λ"), None));
        assert_eq!(field.value, "é日λ 🔒");
        assert_eq!(field.cursor, 3);

        // Backspace deletes 'λ'.
        assert!(field.handle_key(&key("backspace"), None));
        assert_eq!(field.value, "é日 🔒");
        assert_eq!(field.cursor, 2);

        // Delete removes the space after cursor.
        assert!(field.handle_key(&key("delete"), None));
        assert_eq!(field.value, "é日🔒");
        assert_eq!(field.cursor, 2);

        // Backspace at index 0 is a no-op but still consumed.
        assert!(field.handle_key(&key("home"), None));
        assert!(field.handle_key(&key("backspace"), None));
        assert_eq!(field.value, "é日🔒");
        assert_eq!(field.cursor, 0);
    }

    #[test]
    fn paste_clear_and_unconsumed_shortcuts() {
        let mut field = TextFieldState::with_value("Path", "/var/log");
        assert!(field.handle_key(&key("home"), None));
        assert!(field.handle_key(&ctrl("v"), Some("  /srv\r\n".to_owned())));
        assert_eq!(field.value, "/srv/var/log");
        assert_eq!(field.cursor, 4);

        assert!(field.handle_key(&key("end"), None));
        assert!(field.handle_key(&cmd("v"), Some("/nginx\naccess ".to_owned())));
        assert_eq!(field.value, "/srv/var/log/nginx access");
        assert_eq!(field.cursor, field.value.chars().count());

        // Global shortcuts & dialog controls must not be consumed.
        assert!(!field.handle_key(&ctrl("k"), None));
        assert!(!field.handle_key(&key("enter"), None));
        assert!(!field.handle_key(&key("escape"), None));
        assert!(!field.handle_key(&key("tab"), None));

        // Ctrl-U clears the entire line.
        assert!(field.handle_key(&ctrl("u"), None));
        assert_eq!(field.value, "");
        assert_eq!(field.cursor, 0);

        field.set_value("reassigned");
        assert_eq!(field.value, "reassigned");
        assert_eq!(field.cursor, 10);

        field.clear();
        assert_eq!(field.value, "");
        assert_eq!(field.cursor, 0);
    }
}
