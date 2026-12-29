//! Block and inline Markdown parser (streaming-safe for unclosed code fences).

use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MdBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph(String),
    CodeBlock {
        lang: String,
        code: String,
        unclosed: bool,
    },
    BulletItem {
        depth: usize,
        text: String,
    },
    NumberedItem {
        depth: usize,
        marker: String,
        text: String,
    },
    Blockquote(String),
    HorizontalRule,
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InlineKind {
    Bold,
    Italic,
    Code,
    Strike,
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct InlineSpan {
    pub(super) range: Range<usize>,
    pub(super) kind: InlineKind,
}

pub(super) fn parse_markdown_blocks(input: &str) -> Vec<MdBlock> {
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;
    let mut para_buf: Vec<&str> = Vec::new();

    let flush_para = |buf: &mut Vec<&str>, out: &mut Vec<MdBlock>| {
        if !buf.is_empty() {
            let text = buf.join("\n");
            if !text.trim().is_empty() {
                out.push(MdBlock::Paragraph(text));
            }
            buf.clear();
        }
    };

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        // Fenced code block (supports unclosed fences while streaming).
        if let Some(fence_rest) = trimmed
            .strip_prefix("```")
            .or_else(|| trimmed.strip_prefix("~~~"))
        {
            flush_para(&mut para_buf, &mut blocks);
            let marker = if trimmed.starts_with("~~~") {
                "~~~"
            } else {
                "```"
            };
            let lang = fence_rest.trim().to_string();
            let mut code_lines = Vec::new();
            let mut closed = false;
            i += 1;
            while i < lines.len() {
                if lines[i].trim().starts_with(marker) {
                    closed = true;
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
                unclosed: !closed,
            });
            continue;
        }

        // Blank line terminates current paragraph.
        if trimmed.is_empty() {
            flush_para(&mut para_buf, &mut blocks);
            i += 1;
            continue;
        }

        // Horizontal rule.
        if is_horizontal_rule(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::HorizontalRule);
            i += 1;
            continue;
        }

        // ATX Heading (`#` .. `####`).
        if let Some((level, heading_text)) = parse_heading(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::Heading {
                level,
                text: heading_text.to_string(),
            });
            i += 1;
            continue;
        }

        // Markdown table (`| a | b |` followed by `|---|---|`).
        if trimmed.contains('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1].trim()) {
            flush_para(&mut para_buf, &mut blocks);
            let headers = split_table_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim().contains('|') && !lines[i].trim().is_empty() {
                rows.push(split_table_row(lines[i].trim()));
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }

        // Blockquote (`> ...`).
        if let Some(quote) = trimmed.strip_prefix('>') {
            flush_para(&mut para_buf, &mut blocks);
            let mut q_lines = vec![quote.trim_start()];
            i += 1;
            while i < lines.len() {
                if let Some(next_q) = lines[i].trim().strip_prefix('>') {
                    q_lines.push(next_q.trim_start());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::Blockquote(q_lines.join("\n")));
            continue;
        }

        // Bullet list item (`- `, `* `, `• `).
        if let Some((depth, item_text)) = parse_bullet_item(line) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::BulletItem {
                depth,
                text: item_text.to_string(),
            });
            i += 1;
            continue;
        }

        // Numbered list item (`1. `).
        if let Some((depth, marker, item_text)) = parse_numbered_item(line) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::NumberedItem {
                depth,
                marker,
                text: item_text.to_string(),
            });
            i += 1;
            continue;
        }

        para_buf.push(trimmed);
        i += 1;
    }

    flush_para(&mut para_buf, &mut blocks);
    blocks
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3
        && (chars.iter().all(|&c| c == '-')
            || chars.iter().all(|&c| c == '*')
            || chars.iter().all(|&c| c == '_'))
}

fn parse_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &trimmed[hashes..];
        if rest.starts_with(' ') || rest.starts_with('\t') {
            return Some((hashes.min(4) as u8, rest.trim()));
        }
    }
    None
}

fn parse_bullet_item(line: &str) -> Option<(usize, &str)> {
    let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
    let trimmed = line.trim_start();
    for prefix in ["- ", "* ", "+ ", "• "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((leading_spaces / 2, rest.trim()));
        }
    }
    None
}

fn parse_numbered_item(line: &str) -> Option<(usize, String, &str)> {
    let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
    let trimmed = line.trim_start();
    let digit_end = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_end > 0 && digit_end <= 4 {
        let after = &trimmed[digit_end..];
        if let Some(rest) = after
            .strip_prefix(". ")
            .or_else(|| after.strip_prefix(") "))
        {
            return Some((
                leading_spaces / 2,
                format!("{}.", &trimmed[..digit_end]),
                rest.trim(),
            ));
        }
    }
    None
}

fn is_table_separator(trimmed: &str) -> bool {
    trimmed.contains('|')
        && trimmed.contains('-')
        && trimmed
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn split_table_row(trimmed: &str) -> Vec<String> {
    let inner = trimmed.trim_matches('|');
    inner
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

/// Parses inline markdown into plain text + strictly non-overlapping, sorted UTF-8 byte ranges.
pub(super) fn parse_inline_markdown(input: &str) -> (String, Vec<InlineSpan>) {
    let mut out = String::with_capacity(input.len());
    let mut spans = Vec::new();
    let mut i = 0;

    while i < input.len() {
        let rest = &input[i..];

        // Inline code: `` `...` ``
        if rest.starts_with('`') {
            if let Some(rel_end) = rest[1..].find('`') {
                let code = &rest[1..1 + rel_end];
                if !code.is_empty() {
                    let start = out.len();
                    out.push_str(code);
                    let end = out.len();
                    spans.push(InlineSpan {
                        range: start..end,
                        kind: InlineKind::Code,
                    });
                    i += rel_end + 2;
                    continue;
                }
            }
        }

        // Bold: `**...**` or `__...__`
        let bold_match = ["**", "__"].into_iter().find_map(|delim| {
            if rest.starts_with(delim)
                && let Some(rel_end) = rest[2..].find(delim)
                && rel_end > 0
            {
                Some((&rest[2..2 + rel_end], rel_end + 4))
            } else {
                None
            }
        });
        if let Some((inner, consumed)) = bold_match {
            let start = out.len();
            out.push_str(inner);
            let end = out.len();
            spans.push(InlineSpan {
                range: start..end,
                kind: InlineKind::Bold,
            });
            i += consumed;
            continue;
        }

        // Strikethrough: `~~...~~`
        if rest.starts_with("~~")
            && let Some(rel_end) = rest[2..].find("~~")
            && rel_end > 0
        {
            let inner = &rest[2..2 + rel_end];
            let start = out.len();
            out.push_str(inner);
            let end = out.len();
            spans.push(InlineSpan {
                range: start..end,
                kind: InlineKind::Strike,
            });
            i += rel_end + 4;
            continue;
        }

        // Italic: `*...*` (single asterisk, not followed by space)
        if rest.starts_with('*')
            && !rest.starts_with("**")
            && !rest[1..].starts_with(char::is_whitespace)
            && let Some(rel_end) = rest[1..].find('*')
            && rel_end > 0
        {
            let inner = &rest[1..1 + rel_end];
            let start = out.len();
            out.push_str(inner);
            let end = out.len();
            spans.push(InlineSpan {
                range: start..end,
                kind: InlineKind::Italic,
            });
            i += rel_end + 2;
            continue;
        }

        // Markdown link: `[label](https://...)`
        if rest.starts_with('[')
            && let Some(close_bracket) = rest[1..].find("](")
        {
            let label = &rest[1..1 + close_bracket];
            let after_open = &rest[1 + close_bracket + 2..];
            if let Some(close_paren) = after_open.find(')')
                && !label.is_empty()
            {
                let start = out.len();
                out.push_str(label);
                let end = out.len();
                spans.push(InlineSpan {
                    range: start..end,
                    kind: InlineKind::Link,
                });
                i += 1 + close_bracket + 2 + close_paren + 1;
                continue;
            }
        }

        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    (out, spans)
}
