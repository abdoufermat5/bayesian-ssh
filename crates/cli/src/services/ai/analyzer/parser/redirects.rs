use super::*;

impl Parser {
    pub(super) fn parse_redirs(&mut self) -> Res<Vec<Redir>> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Some(Tok::IoNumber(_)) | Some(Tok::HereDoc(_)) => out.push(self.parse_redir()?),
                Some(Tok::Op(op)) if is_redir_op(*op) => out.push(self.parse_redir()?),
                _ => return Ok(out),
            }
        }
    }

    pub(super) fn parse_redir(&mut self) -> Res<Redir> {
        let fd = if let Some(Tok::IoNumber(n)) = self.peek() {
            let n = *n;
            self.i += 1;
            Some(n)
        } else {
            None
        };
        match self.peek().cloned() {
            Some(Tok::HereDoc(idx)) => {
                self.i += 1;
                let hd = &self.heredocs[idx];
                Ok(Redir {
                    fd,
                    kind: RedirKind::HereDoc,
                    target: literal_word(&hd.delim),
                    subs: hd.subs.clone(),
                })
            }
            Some(Tok::Op(op)) if is_redir_op(op) => {
                self.i += 1;
                let Some(Tok::Word(target)) = self.peek().cloned() else {
                    return Err(format!("missing target after '{}'", op.text()));
                };
                self.i += 1;
                Ok(Redir {
                    fd,
                    kind: redir_kind(op),
                    target,
                    subs: Vec::new(),
                })
            }
            _ => Err("expected redirection".into()),
        }
    }
}

pub(super) fn literal_word(text: &str) -> Word {
    Word {
        parts: vec![super::super::ast::Part::Lit {
            text: text.to_string(),
            quoted: true,
        }],
        subs: Vec::new(),
    }
}

pub(super) fn is_redir_op(op: Op) -> bool {
    matches!(
        op,
        Op::Less
            | Op::Great
            | Op::DGreat
            | Op::Clobber
            | Op::LessGreat
            | Op::LessAnd
            | Op::GreatAnd
            | Op::AndGreat
            | Op::AndDGreat
            | Op::TLess
    )
}

fn redir_kind(op: Op) -> RedirKind {
    match op {
        Op::Less => RedirKind::In,
        Op::Great => RedirKind::Out,
        Op::DGreat => RedirKind::Append,
        Op::Clobber => RedirKind::Clobber,
        Op::LessGreat => RedirKind::ReadWrite,
        Op::LessAnd => RedirKind::DupIn,
        Op::GreatAnd => RedirKind::DupOut,
        Op::AndGreat => RedirKind::OutErr,
        Op::AndDGreat => RedirKind::AppendErr,
        _ => RedirKind::HereString,
    }
}
