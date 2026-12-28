//! Recursive-descent parser for POSIX shell (plus the bash bits agents use):
//! lists, `&&`/`||`, pipelines, subshells, groups, `if`/`for`/`while`/`until`/`case`/`select`,
//! functions, `[[ ]]`, `(( ))`, redirections and here-docs.

use super::ast::{Assign, GroupKind, Node, Redir, RedirKind, SimpleCmd, Word};
use super::lexer::{Heredoc, MAX_DEPTH, Op, Tok, Token, lex};

/// Nesting limit for compound commands (guards the recursion).
const MAX_NEST: usize = 48;

pub fn parse_program(src: &str, depth: usize) -> Result<Node, String> {
    if depth > MAX_DEPTH {
        return Err("nested too deep".into());
    }
    let lexed = lex(src, depth).map_err(|e| e.to_string())?;
    let mut p = Parser {
        toks: lexed.toks,
        heredocs: lexed.heredocs,
        i: 0,
        nest: 0,
    };
    let body = p.parse_list(&[])?;
    if let Some(t) = p.toks.get(p.i) {
        return Err(format!("unexpected {}", describe(&t.tok)));
    }
    Ok(Node::Seq(body))
}

fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Word(w) => format!("'{}'", w.text()),
        Tok::IoNumber(n) => format!("'{n}'"),
        Tok::Op(op) => format!("'{}'", op.text()),
        Tok::Newline => "newline".into(),
        Tok::HereDoc(_) => "'<<'".into(),
    }
}

struct Parser {
    toks: Vec<Token>,
    heredocs: Vec<Heredoc>,
    i: usize,
    nest: usize,
}

type Res<T> = Result<T, String>;

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|t| &t.tok)
    }

    fn peek_op(&self) -> Option<Op> {
        match self.peek() {
            Some(Tok::Op(op)) => Some(*op),
            _ => None,
        }
    }

    fn peek_reserved(&self) -> Option<&str> {
        match self.peek() {
            Some(Tok::Word(w)) => w.reserved(),
            _ => None,
        }
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek(), Some(Tok::Newline)) {
            self.i += 1;
        }
    }

    /// Skips `;` and newlines between compound-command parts.
    fn skip_separators(&mut self) {
        while matches!(self.peek(), Some(Tok::Newline) | Some(Tok::Op(Op::Semi))) {
            self.i += 1;
        }
    }

    fn expect_reserved(&mut self, word: &str) -> Res<()> {
        if self.peek_reserved() == Some(word) {
            self.i += 1;
            Ok(())
        } else {
            Err(match self.peek() {
                Some(t) => format!("expected '{word}', found {}", describe(t)),
                None => format!("expected '{word}', found end of input"),
            })
        }
    }

    fn expect_op(&mut self, op: Op) -> Res<()> {
        if self.peek_op() == Some(op) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}'", op.text()))
        }
    }

    fn is_stop(&self, stops: &[&str]) -> bool {
        match self.peek() {
            Some(Tok::Word(w)) => w.reserved().is_some_and(|r| stops.contains(&r)),
            Some(Tok::Op(Op::RParen)) => stops.contains(&")"),
            Some(Tok::Op(Op::CaseEnd)) => stops.contains(&";;"),
            _ => false,
        }
    }

    fn parse_list(&mut self, stops: &[&str]) -> Res<Vec<Node>> {
        self.nest += 1;
        if self.nest > MAX_NEST {
            return Err("nested too deep".into());
        }
        let mut out = Vec::new();
        loop {
            while matches!(self.peek(), Some(Tok::Newline)) {
                self.i += 1;
            }
            if self.peek().is_none() || self.is_stop(stops) {
                break;
            }
            out.push(self.parse_and_or()?);
            match self.peek() {
                Some(Tok::Op(Op::Semi)) | Some(Tok::Op(Op::Amp)) | Some(Tok::Newline) => {
                    self.i += 1;
                }
                None => break,
                _ if self.is_stop(stops) => break,
                Some(t) => return Err(format!("unexpected {}", describe(t))),
            }
        }
        self.nest -= 1;
        Ok(out)
    }

    fn parse_and_or(&mut self) -> Res<Node> {
        let mut parts = vec![self.parse_pipeline()?];
        while matches!(self.peek_op(), Some(Op::AndIf) | Some(Op::OrIf)) {
            self.i += 1;
            self.skip_newlines();
            parts.push(self.parse_pipeline()?);
        }
        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Node::Seq(parts)
        })
    }

    fn parse_pipeline(&mut self) -> Res<Node> {
        while self.peek_reserved() == Some("!") {
            self.i += 1;
        }
        let mut stages = vec![self.parse_command()?];
        while matches!(self.peek_op(), Some(Op::Pipe) | Some(Op::PipeAmp)) {
            self.i += 1;
            self.skip_newlines();
            stages.push(self.parse_command()?);
        }
        Ok(if stages.len() == 1 {
            stages.remove(0)
        } else {
            Node::Pipeline(stages)
        })
    }

    fn parse_command(&mut self) -> Res<Node> {
        if let Some(op) = self.peek_op() {
            return match op {
                Op::LParen => {
                    if self.is_arith_start() {
                        self.parse_arith()
                    } else {
                        self.i += 1;
                        let body = self.parse_list(&[")"])?;
                        self.expect_op(Op::RParen)?;
                        self.finish_group(GroupKind::Subshell, body, Vec::new())
                    }
                }
                other if is_redir_op(other) => self.parse_simple(),
                other => Err(format!("unexpected '{}'", other.text())),
            };
        }
        match self.peek_reserved().map(str::to_owned).as_deref() {
            Some("{") => {
                self.i += 1;
                let body = self.parse_list(&["}"])?;
                self.expect_reserved("}")?;
                self.finish_group(GroupKind::Brace, body, Vec::new())
            }
            Some("if") => self.parse_if(),
            Some("while") | Some("until") => self.parse_while(),
            Some("for") | Some("select") => self.parse_for(),
            Some("case") => self.parse_case(),
            Some("function") => self.parse_function_kw(),
            Some(r @ ("then" | "else" | "elif" | "fi" | "do" | "done" | "esac" | "}" | "in")) => {
                Err(format!("unexpected '{r}'"))
            }
            _ => {
                if self.is_function_def() {
                    return self.parse_function_def();
                }
                self.parse_simple()
            }
        }
    }
}

mod commands;
mod redirects;

use redirects::{is_redir_op, literal_word};
