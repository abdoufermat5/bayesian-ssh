use super::*;

impl Parser {
    pub(super) fn finish_group(
        &mut self,
        kind: GroupKind,
        body: Vec<Node>,
        words: Vec<Word>,
    ) -> Res<Node> {
        let redirs = self.parse_redirs()?;
        Ok(Node::Group {
            kind,
            body,
            words,
            redirs,
        })
    }

    pub(super) fn parse_if(&mut self) -> Res<Node> {
        self.expect_reserved("if")?;
        let mut body = self.parse_list(&["then"])?;
        self.expect_reserved("then")?;
        body.extend(self.parse_list(&["elif", "else", "fi"])?);
        loop {
            match self.peek_reserved() {
                Some("elif") => {
                    self.i += 1;
                    body.extend(self.parse_list(&["then"])?);
                    self.expect_reserved("then")?;
                    body.extend(self.parse_list(&["elif", "else", "fi"])?);
                }
                Some("else") => {
                    self.i += 1;
                    body.extend(self.parse_list(&["fi"])?);
                }
                _ => break,
            }
        }
        self.expect_reserved("fi")?;
        self.finish_group(GroupKind::If, body, Vec::new())
    }

    pub(super) fn parse_while(&mut self) -> Res<Node> {
        self.i += 1; // while / until
        let mut body = self.parse_list(&["do"])?;
        self.expect_reserved("do")?;
        body.extend(self.parse_list(&["done"])?);
        self.expect_reserved("done")?;
        self.finish_group(GroupKind::Loop, body, Vec::new())
    }

    pub(super) fn parse_for(&mut self) -> Res<Node> {
        self.i += 1; // for / select
        let mut words = Vec::new();
        if self.peek_op() == Some(Op::LParen) && self.is_arith_start() {
            // for (( init; cond; step ))
            self.skip_arith_tokens(&mut words)?;
        } else {
            match self.peek() {
                Some(Tok::Word(_)) => self.i += 1, // loop variable
                _ => return Err("expected loop variable".into()),
            }
            self.skip_newlines();
            if self.peek_reserved() == Some("in") {
                self.i += 1;
                while let Some(Tok::Word(w)) = self.peek() {
                    words.push(w.clone());
                    self.i += 1;
                }
            }
        }
        self.skip_separators();
        self.expect_reserved("do")?;
        let body = self.parse_list(&["done"])?;
        self.expect_reserved("done")?;
        self.finish_group(GroupKind::Loop, body, words)
    }

    pub(super) fn parse_case(&mut self) -> Res<Node> {
        self.expect_reserved("case")?;
        let mut words = Vec::new();
        match self.peek() {
            Some(Tok::Word(w)) => {
                words.push(w.clone());
                self.i += 1;
            }
            _ => return Err("expected case subject".into()),
        }
        self.skip_newlines();
        self.expect_reserved("in")?;
        let mut body = Vec::new();
        loop {
            self.skip_newlines();
            if self.peek_reserved() == Some("esac") {
                break;
            }
            if self.peek_op() == Some(Op::LParen) {
                self.i += 1;
            }
            loop {
                match self.peek() {
                    Some(Tok::Word(w)) => {
                        words.push(w.clone());
                        self.i += 1;
                    }
                    _ => return Err("expected case pattern".into()),
                }
                if self.peek_op() == Some(Op::Pipe) {
                    self.i += 1;
                } else {
                    break;
                }
            }
            self.expect_op(Op::RParen)?;
            body.extend(self.parse_list(&[";;", "esac"])?);
            if self.peek_op() == Some(Op::CaseEnd) {
                self.i += 1;
            } else if self.peek_reserved() != Some("esac") {
                return Err("expected ';;' or 'esac'".into());
            }
        }
        self.expect_reserved("esac")?;
        self.finish_group(GroupKind::Case, body, words)
    }

    pub(super) fn is_function_def(&self) -> bool {
        matches!(self.toks.get(self.i).map(|t| &t.tok), Some(Tok::Word(_)))
            && matches!(
                self.toks.get(self.i + 1).map(|t| &t.tok),
                Some(Tok::Op(Op::LParen))
            )
            && matches!(
                self.toks.get(self.i + 2).map(|t| &t.tok),
                Some(Tok::Op(Op::RParen))
            )
    }

    pub(super) fn parse_function_def(&mut self) -> Res<Node> {
        self.i += 3; // name ( )
        self.skip_newlines();
        let body = self.parse_command()?;
        Ok(Node::Group {
            kind: GroupKind::Function,
            body: vec![body],
            words: Vec::new(),
            redirs: Vec::new(),
        })
    }

    pub(super) fn parse_function_kw(&mut self) -> Res<Node> {
        self.i += 1; // function
        match self.peek() {
            Some(Tok::Word(_)) => self.i += 1,
            _ => return Err("expected function name".into()),
        }
        if self.peek_op() == Some(Op::LParen) {
            self.i += 1;
            self.expect_op(Op::RParen)?;
        }
        self.skip_newlines();
        let body = self.parse_command()?;
        Ok(Node::Group {
            kind: GroupKind::Function,
            body: vec![body],
            words: Vec::new(),
            redirs: Vec::new(),
        })
    }

    /// `((` with the two parens adjacent and closed by an adjacent `))`.
    pub(super) fn is_arith_start(&self) -> bool {
        let (Some(a), Some(b)) = (self.toks.get(self.i), self.toks.get(self.i + 1)) else {
            return false;
        };
        if !matches!(a.tok, Tok::Op(Op::LParen))
            || !matches!(b.tok, Tok::Op(Op::LParen))
            || b.pos != a.pos + 1
        {
            return false;
        }
        let Some(outer_end) = self.matching_rparen(self.i) else {
            return false;
        };
        let Some(inner_end) = self.matching_rparen(self.i + 1) else {
            return false;
        };
        inner_end + 1 == outer_end && self.toks[outer_end].pos == self.toks[inner_end].pos + 1
    }

    /// Index of the `)` matching the `(` at `open`.
    fn matching_rparen(&self, open: usize) -> Option<usize> {
        let mut depth = 0usize;
        for (k, t) in self.toks.iter().enumerate().skip(open) {
            match t.tok {
                Tok::Op(Op::LParen) => depth += 1,
                Tok::Op(Op::RParen) => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(k);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Consumes `(( ... ))`, keeping its words (they may hold expansions).
    fn skip_arith_tokens(&mut self, words: &mut Vec<Word>) -> Res<()> {
        let end = self.matching_rparen(self.i).ok_or("unterminated '(('")?;
        for t in &self.toks[self.i..=end] {
            if let Tok::Word(w) = &t.tok {
                words.push(w.clone());
            }
        }
        self.i = end + 1;
        Ok(())
    }

    pub(super) fn parse_arith(&mut self) -> Res<Node> {
        let mut words = Vec::new();
        self.skip_arith_tokens(&mut words)?;
        self.finish_group(GroupKind::Arith, Vec::new(), words)
    }

    pub(super) fn parse_simple(&mut self) -> Res<Node> {
        let mut cmd = SimpleCmd::default();
        loop {
            match self.peek() {
                Some(Tok::Word(w)) => {
                    let w = w.clone();
                    self.i += 1;
                    if cmd.words.is_empty() {
                        if let Some((name, value)) = w.split_assignment() {
                            cmd.assigns.push(Assign { name, value });
                            continue;
                        }
                        if w.reserved() == Some("[[") {
                            cmd.words.push(w);
                            self.parse_cond_body(&mut cmd.words)?;
                            continue;
                        }
                    }
                    cmd.words.push(w);
                }
                Some(Tok::IoNumber(_)) | Some(Tok::HereDoc(_)) => {
                    cmd.redirs.push(self.parse_redir()?)
                }
                Some(Tok::Op(op)) if is_redir_op(*op) => cmd.redirs.push(self.parse_redir()?),
                _ => break,
            }
        }
        if cmd.words.is_empty() && cmd.assigns.is_empty() && cmd.redirs.is_empty() {
            return Err(match self.peek() {
                Some(t) => format!("unexpected {}", describe(t)),
                None => "unexpected end of input".into(),
            });
        }
        Ok(Node::Simple(cmd))
    }

    /// After `[[`: everything up to `]]` is part of the test; operators are plain words.
    fn parse_cond_body(&mut self, words: &mut Vec<Word>) -> Res<()> {
        loop {
            match self.toks.get(self.i).map(|t| t.tok.clone()) {
                Some(Tok::Word(w)) => {
                    self.i += 1;
                    let end = w.reserved() == Some("]]");
                    words.push(w);
                    if end {
                        return Ok(());
                    }
                }
                Some(Tok::Op(op)) => {
                    self.i += 1;
                    words.push(literal_word(op.text()));
                }
                Some(Tok::Newline) => self.i += 1,
                Some(_) => return Err("unsupported syntax inside '[['".into()),
                None => return Err("unterminated '[['".into()),
            }
        }
    }
}
