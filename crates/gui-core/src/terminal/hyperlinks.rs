use std::sync::Arc;

const SCHEMES: [&str; 3] = ["https://", "http://", "file://"];

/// Detects `http://`, `https://`, and `file://` URLs inside a single terminal row.
///
/// Returns `(start_char, end_char, url)` tuples where `start_char..end_char` is a half-open
/// 0-based char/column range within `row_text`. Balanced parentheses/brackets/braces inside
/// a URL are preserved while trailing unmatched delimiters and prose punctuation are stripped.
pub fn detect_row_urls(row_text: &str) -> Vec<(usize, usize, Arc<str>)> {
    if !row_text.contains("://") {
        return Vec::new();
    }

    let mut results = Vec::new();
    let mut byte_cursor = 0usize;
    let mut char_cursor = 0usize;

    while byte_cursor < row_text.len() {
        let rest = &row_text[byte_cursor..];
        let Some((rel_start, scheme)) = find_next_scheme(rest) else {
            break;
        };

        let abs_start = byte_cursor + rel_start;
        char_cursor += rest[..rel_start].chars().count();
        byte_cursor = abs_start;

        // Ignore schemes glued directly onto an alphanumeric prefix (e.g. `myhttp://`).
        if let Some(prev) = row_text[..abs_start].chars().next_back()
            && prev.is_ascii_alphanumeric()
        {
            byte_cursor += scheme.len();
            char_cursor += scheme.len();
            continue;
        }

        let after_scheme = &row_text[abs_start + scheme.len()..];
        let body_len = after_scheme
            .find(|ch: char| ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>'))
            .unwrap_or(after_scheme.len());

        let raw_end = abs_start + scheme.len() + body_len;
        let trimmed = strip_trailing_punctuation(&row_text[abs_start..raw_end]);

        if trimmed.len() > scheme.len() {
            let char_len = trimmed.chars().count();
            results.push((char_cursor, char_cursor + char_len, Arc::from(trimmed)));
        }

        let consumed = &row_text[abs_start..raw_end];
        char_cursor += consumed.chars().count();
        byte_cursor = raw_end;
    }

    results
}

fn find_next_scheme(haystack: &str) -> Option<(usize, &'static str)> {
    let mut best: Option<(usize, &'static str)> = None;
    for scheme in SCHEMES {
        if let Some(pos) = haystack.find(scheme) {
            match best {
                Some((best_pos, _)) if pos >= best_pos => {}
                _ => best = Some((pos, scheme)),
            }
        }
    }
    best
}

fn strip_trailing_punctuation(mut slice: &str) -> &str {
    while let Some(last) = slice.chars().next_back() {
        let strip = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' => true,
            ')' => slice.matches('(').count() < slice.matches(')').count(),
            ']' => slice.matches('[').count() < slice.matches(']').count(),
            '}' => slice.matches('{').count() < slice.matches('}').count(),
            _ => false,
        };
        if strip {
            slice = &slice[..slice.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    slice
}
