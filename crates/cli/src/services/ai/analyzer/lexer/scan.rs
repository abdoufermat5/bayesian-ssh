use super::*;

impl Lexer {
    pub(super) fn bare(text: &str, depth: usize) -> Self {
        Lexer {
            chars: text.chars().collect(),
            i: 0,
            depth,
            toks: Vec::new(),
            heredocs: Vec::new(),
            pending: Vec::new(),
            want_delim: None,
        }
    }

    pub(super) fn peek(&self) -> Option<char> {
        self.chars.get(self.i).copied()
    }

    pub(super) fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.i + n).copied()
    }

    fn push(&mut self, tok: Tok, pos: usize) {
        self.toks.push(Token { tok, pos });
    }

    pub(super) fn run(&mut self) -> Result<(), LexError> {
        loop {
            while let Some(c) = self.peek() {
                if c == ' ' || c == '\t' {
                    self.i += 1;
                } else if c == '\\' && self.peek_at(1) == Some('\n') {
                    self.i += 2;
                } else {
                    break;
                }
            }
            let Some(c) = self.peek() else {
                return Ok(());
            };
            let pos = self.i;
            match c {
                '#' => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                '\n' => {
                    self.i += 1;
                    self.push(Tok::Newline, pos);
                    self.read_heredoc_bodies()?;
                }
                '<' | '>' if self.peek_at(1) == Some('(') => self.word()?,
                ';' | '&' | '|' | '(' | ')' | '<' | '>' => self.operator()?,
                _ => self.word()?,
            }
        }
    }

    fn operator(&mut self) -> Result<(), LexError> {
        let pos = self.i;
        let c = self.chars[self.i];
        let n1 = self.peek_at(1);
        let n2 = self.peek_at(2);
        let (op, len) = match (c, n1, n2) {
            (';', Some(';'), Some('&')) => (Op::CaseEnd, 3),
            (';', Some(';'), _) | (';', Some('&'), _) => (Op::CaseEnd, 2),
            (';', _, _) => (Op::Semi, 1),
            ('&', Some('&'), _) => (Op::AndIf, 2),
            ('&', Some('>'), Some('>')) => (Op::AndDGreat, 3),
            ('&', Some('>'), _) => (Op::AndGreat, 2),
            ('&', _, _) => (Op::Amp, 1),
            ('|', Some('|'), _) => (Op::OrIf, 2),
            ('|', Some('&'), _) => (Op::PipeAmp, 2),
            ('|', _, _) => (Op::Pipe, 1),
            ('(', _, _) => (Op::LParen, 1),
            (')', _, _) => (Op::RParen, 1),
            ('<', Some('<'), Some('<')) => (Op::TLess, 3),
            ('<', Some('<'), Some('-')) => {
                self.i += 3;
                self.want_delim = Some(TabStrip::Strip);
                return Ok(());
            }
            ('<', Some('<'), _) => {
                self.i += 2;
                self.want_delim = Some(TabStrip::Keep);
                return Ok(());
            }
            ('<', Some('&'), _) => (Op::LessAnd, 2),
            ('<', Some('>'), _) => (Op::LessGreat, 2),
            ('<', _, _) => (Op::Less, 1),
            ('>', Some('>'), _) => (Op::DGreat, 2),
            ('>', Some('&'), _) => (Op::GreatAnd, 2),
            ('>', Some('|'), _) => (Op::Clobber, 2),
            ('>', _, _) => (Op::Great, 1),
            _ => return Err(LexError::UnexpectedChar(c)),
        };
        if self.want_delim.is_some() {
            return Err(LexError::HereDocWithoutDelimiter);
        }
        self.i += len;
        self.push(Tok::Op(op), pos);
        Ok(())
    }

    fn word(&mut self) -> Result<(), LexError> {
        let pos = self.i;
        let word = self.read_word()?;
        if let Some(tabs) = self.want_delim.take() {
            let quoted = if word
                .parts
                .iter()
                .any(|p| matches!(p, Part::Lit { quoted: true, .. }))
            {
                Quoting::Quoted
            } else {
                Quoting::Bare
            };
            let idx = self.heredocs.len();
            self.heredocs.push(Heredoc {
                delim: word.text(),
                subs: Vec::new(),
            });
            self.pending.push(PendingHeredoc { idx, tabs, quoted });
            self.push(Tok::HereDoc(idx), pos);
            return Ok(());
        }
        if let [
            Part::Lit {
                text,
                quoted: false,
            },
        ] = word.parts.as_slice()
            && text.chars().all(|c| c.is_ascii_digit())
            && matches!(self.peek(), Some('<') | Some('>'))
            && self.peek_at(1) != Some('(')
            && let Ok(n) = text.parse::<u32>()
        {
            self.push(Tok::IoNumber(n), pos);
            return Ok(());
        }
        self.push(Tok::Word(word), pos);
        Ok(())
    }

    fn read_heredoc_bodies(&mut self) -> Result<(), LexError> {
        let pending = std::mem::take(&mut self.pending);
        for PendingHeredoc { idx, tabs, quoted } in pending {
            let delim = self.heredocs[idx].delim.clone();
            let mut body = String::new();
            while self.i < self.chars.len() {
                let start = self.i;
                while self.peek().is_some_and(|c| c != '\n') {
                    self.i += 1;
                }
                let line: String = self.chars[start..self.i].iter().collect();
                if self.peek() == Some('\n') {
                    self.i += 1;
                }
                let cmp = if tabs == TabStrip::Strip {
                    line.trim_start_matches('\t')
                } else {
                    line.as_str()
                };
                if cmp == delim {
                    break;
                }
                body.push_str(&line);
                body.push('\n');
            }
            if !quoted.is_quoted() {
                self.heredocs[idx].subs = subs_in_text(&body, self.depth + 1)?;
            }
        }
        Ok(())
    }
}
