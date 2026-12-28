use super::*;

impl Lexer {
    /// One shell word, with quotes removed and expansions recorded.
    pub(super) fn read_word(&mut self) -> Result<Word, LexError> {
        let mut wb = WordBuilder::default();
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\n' | ';' | '&' | '|' | '(' | ')' => break,
                '<' | '>' => {
                    if self.peek_at(1) == Some('(') {
                        self.process_subst(&mut wb)?;
                    } else {
                        break;
                    }
                }
                '\\' => match self.peek_at(1) {
                    Some('\n') => self.i += 2,
                    Some(n) => {
                        wb.ch(n, Quoting::Quoted);
                        self.i += 2;
                    }
                    None => {
                        wb.ch('\\', Quoting::Quoted);
                        self.i += 1;
                    }
                },
                '\'' => {
                    self.i += 1;
                    let start = self.i;
                    while self.peek().is_some_and(|c| c != '\'') {
                        self.i += 1;
                    }
                    if self.peek().is_none() {
                        return Err(LexError::UnterminatedSingleQuote);
                    }
                    let text: String = self.chars[start..self.i].iter().collect();
                    self.i += 1;
                    wb.lit(&text, Quoting::Quoted);
                }
                '"' => {
                    self.i += 1;
                    wb.lit("", Quoting::Quoted);
                    self.dq_content(Some('"'), &mut wb)?;
                }
                '$' => self.dollar(&mut wb, DollarContext::Bare)?,
                '`' => self.backtick(&mut wb)?,
                _ => {
                    wb.ch(c, Quoting::Bare);
                    self.i += 1;
                }
            }
        }
        Ok(wb.finish())
    }

    /// Inside double quotes (terminator `"`) or a here-doc body (no terminator).
    pub(super) fn dq_content(
        &mut self,
        term: Option<char>,
        wb: &mut WordBuilder,
    ) -> Result<(), LexError> {
        loop {
            let Some(c) = self.peek() else {
                return if term.is_some() {
                    Err(LexError::UnterminatedDoubleQuote)
                } else {
                    Ok(())
                };
            };
            if Some(c) == term {
                self.i += 1;
                return Ok(());
            }
            match c {
                '\\' => match self.peek_at(1) {
                    Some('\n') => self.i += 2,
                    Some(n @ ('$' | '`' | '"' | '\\')) => {
                        wb.ch(n, Quoting::Quoted);
                        self.i += 2;
                    }
                    _ => {
                        wb.ch('\\', Quoting::Quoted);
                        self.i += 1;
                    }
                },
                '$' => self.dollar(wb, DollarContext::DoubleQuoted)?,
                '`' => self.backtick(wb)?,
                _ => {
                    wb.ch(c, Quoting::Quoted);
                    self.i += 1;
                }
            }
        }
    }

    fn dollar(&mut self, wb: &mut WordBuilder, ctx: DollarContext) -> Result<(), LexError> {
        let start = self.i;
        let in_dq = ctx == DollarContext::DoubleQuoted;
        match self.peek_at(1) {
            Some('\'') if !in_dq => {
                self.i += 2;
                let text = self.ansi_c()?;
                wb.lit(&text, Quoting::Quoted);
            }
            Some('"') if !in_dq => {
                self.i += 2;
                wb.lit("", Quoting::Quoted);
                self.dq_content(Some('"'), wb)?;
            }
            Some('(') => {
                if self.peek_at(2) == Some('(')
                    && let Some(end) = find_close_paren(&self.chars, self.i + 2)
                {
                    let inner = &self.chars[self.i + 2..end];
                    if inner.last() == Some(&')')
                        && find_close_paren(inner, 1) == Some(inner.len() - 1)
                    {
                        // `$(( ... ))`: arithmetic. Expansions inside still run.
                        let body: String = inner[1..inner.len() - 1].iter().collect();
                        wb.subs.extend(subs_in_text(&body, self.depth + 1)?);
                        let src: String = self.chars[start..=end].iter().collect();
                        wb.parts.push(Part::Dynamic(src));
                        self.i = end + 1;
                        return Ok(());
                    }
                }
                let end = find_close_paren(&self.chars, self.i + 2)
                    .ok_or(LexError::UnterminatedCommandSubst)?;
                let inner: String = self.chars[self.i + 2..end].iter().collect();
                wb.subs.push(self.parse_inner(&inner)?);
                let src: String = self.chars[start..=end].iter().collect();
                wb.parts.push(Part::Dynamic(src));
                self.i = end + 1;
            }
            Some('{') => {
                let end = find_close_brace(&self.chars, self.i + 2)
                    .ok_or(LexError::UnterminatedParamExpansion)?;
                let inner: String = self.chars[self.i + 2..end].iter().collect();
                wb.subs.extend(subs_in_text(&inner, self.depth + 1)?);
                let src: String = self.chars[start..=end].iter().collect();
                wb.parts.push(Part::Dynamic(src));
                self.i = end + 1;
            }
            Some(c) if is_name_start(c) => {
                self.i += 1;
                let s = self.i;
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    self.i += 1;
                }
                let name: String = self.chars[s..self.i].iter().collect();
                wb.parts.push(Part::Dynamic(format!("${name}")));
            }
            Some(c)
                if c.is_ascii_digit() || matches!(c, '@' | '*' | '#' | '?' | '$' | '!' | '-') =>
            {
                self.i += 2;
                wb.parts.push(Part::Dynamic(format!("${c}")));
            }
            _ => {
                wb.ch(
                    '$',
                    if in_dq {
                        Quoting::Quoted
                    } else {
                        Quoting::Bare
                    },
                );
                self.i += 1;
            }
        }
        Ok(())
    }

    fn backtick(&mut self, wb: &mut WordBuilder) -> Result<(), LexError> {
        let start = self.i;
        let end =
            find_backtick_end(&self.chars, self.i + 1).ok_or(LexError::UnterminatedBacktick)?;
        let mut inner = String::new();
        let mut k = self.i + 1;
        while k < end {
            let c = self.chars[k];
            if c == '\\' && matches!(self.chars.get(k + 1), Some('`' | '\\' | '$')) {
                inner.push(self.chars[k + 1]);
                k += 2;
            } else {
                inner.push(c);
                k += 1;
            }
        }
        wb.subs.push(self.parse_inner(&inner)?);
        let src: String = self.chars[start..=end].iter().collect();
        wb.parts.push(Part::Dynamic(src));
        self.i = end + 1;
        Ok(())
    }

    /// `<(cmd)` and `>(cmd)`
    fn process_subst(&mut self, wb: &mut WordBuilder) -> Result<(), LexError> {
        let start = self.i;
        let end =
            find_close_paren(&self.chars, self.i + 2).ok_or(LexError::UnterminatedProcessSubst)?;
        let inner: String = self.chars[self.i + 2..end].iter().collect();
        wb.subs.push(self.parse_inner(&inner)?);
        let src: String = self.chars[start..=end].iter().collect();
        wb.parts.push(Part::Dynamic(src));
        self.i = end + 1;
        Ok(())
    }

    fn parse_inner(&self, src: &str) -> Result<Node, LexError> {
        if self.depth + 1 > MAX_DEPTH {
            return Err(LexError::NestedTooDeep);
        }
        parse_program(src, self.depth + 1).map_err(LexError::Parse)
    }

    /// Body of `$'...'`, `self.i` just after the opening quote.
    fn ansi_c(&mut self) -> Result<String, LexError> {
        let mut out = String::new();
        loop {
            let c = self.peek().ok_or(LexError::UnterminatedAnsiC)?;
            self.i += 1;
            match c {
                '\'' => return Ok(out),
                '\\' => {
                    let e = self.peek().ok_or(LexError::UnterminatedAnsiC)?;
                    self.i += 1;
                    match e {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        'a' => out.push('\x07'),
                        'b' => out.push('\x08'),
                        'e' | 'E' => out.push('\x1b'),
                        'f' => out.push('\x0c'),
                        'v' => out.push('\x0b'),
                        '\\' | '\'' | '"' | '?' => out.push(e),
                        'x' => out.push(self.hex_escape(2)),
                        'u' => out.push(self.hex_escape(4)),
                        'U' => out.push(self.hex_escape(8)),
                        '0'..='7' => {
                            let mut v = e.to_digit(8).unwrap_or(0);
                            for _ in 0..2 {
                                match self.peek().and_then(|c| c.to_digit(8)) {
                                    Some(d) => {
                                        v = v * 8 + d;
                                        self.i += 1;
                                    }
                                    None => break,
                                }
                            }
                            out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                        }
                        'c' => {
                            if let Some(x) = self.peek() {
                                self.i += 1;
                                out.push(char::from_u32((x as u32) & 0x1f).unwrap_or('\u{fffd}'));
                            }
                        }
                        other => {
                            out.push('\\');
                            out.push(other);
                        }
                    }
                }
                _ => out.push(c),
            }
        }
    }

    fn hex_escape(&mut self, max: usize) -> char {
        let mut v = 0u32;
        let mut n = 0;
        while n < max {
            match self.peek().and_then(|c| c.to_digit(16)) {
                Some(d) => {
                    v = v.wrapping_mul(16).wrapping_add(d);
                    self.i += 1;
                    n += 1;
                }
                None => break,
            }
        }
        if n == 0 {
            return '\u{fffd}';
        }
        char::from_u32(v).unwrap_or('\u{fffd}')
    }
}

// ------------------------------------------------------------- bracket scanners
// All take the index just after the opening delimiter and return the index of the closer.

fn find_close_paren(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '\'' => {
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
            }
            '"' => i = skip_dq(chars, i + 1)?,
            '`' => i = find_backtick_end(chars, i + 1)?,
            '#' if i == start
                || matches!(chars[i - 1], ' ' | '\t' | '\n' | ';' | '&' | '|' | '(') =>
            {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_close_brace(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '\'' => {
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
            }
            '"' => i = skip_dq(chars, i + 1)?,
            '`' => i = find_backtick_end(chars, i + 1)?,
            '$' if chars.get(i + 1) == Some(&'(') => i = find_close_paren(chars, i + 2)?,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Index of the closing `"`, `start` just after the opening one.
fn skip_dq(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '"' => return Some(i),
            '`' => i = find_backtick_end(chars, i + 1)?,
            '$' if chars.get(i + 1) == Some(&'(') => i = find_close_paren(chars, i + 2)?,
            '$' if chars.get(i + 1) == Some(&'{') => i = find_close_brace(chars, i + 2)?,
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_backtick_end(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '`' => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}
