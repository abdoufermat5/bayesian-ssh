//! POSIX/bash shell tokenizer. Command substitutions are parsed on the spot (recursively),
//! so every command hidden in a word ends up in `Word::subs`.

use super::ast::{Node, Part, Word};
use super::parser::parse_program;

/// Why the tokenizer gave up. The `Display` text ends up in the analysis' `unknown_reason`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LexError {
    #[error("here-doc without delimiter")]
    HereDocWithoutDelimiter,
    #[error("unexpected character '{0}'")]
    UnexpectedChar(char),
    #[error("unterminated single quote")]
    UnterminatedSingleQuote,
    #[error("unterminated double quote")]
    UnterminatedDoubleQuote,
    #[error("unterminated $(")]
    UnterminatedCommandSubst,
    #[error("unterminated ${{")]
    UnterminatedParamExpansion,
    #[error("unterminated backtick")]
    UnterminatedBacktick,
    #[error("unterminated process substitution")]
    UnterminatedProcessSubst,
    #[error("unterminated $'")]
    UnterminatedAnsiC,
    #[error("substitutions nested too deep")]
    NestedTooDeep,
    /// A nested command failed to parse; the parser's message, unchanged.
    #[error("{0}")]
    Parse(String),
}

/// Nesting limit for `$(...)`, backticks, and `sh -c` strings.
pub const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Semi,
    /// `;;`, `;&`, `;;&`
    CaseEnd,
    Amp,
    AndIf,
    OrIf,
    Pipe,
    PipeAmp,
    LParen,
    RParen,
    Less,
    Great,
    DGreat,
    Clobber,
    LessGreat,
    LessAnd,
    GreatAnd,
    AndGreat,
    AndDGreat,
    TLess,
}

impl Op {
    /// Source text, for `[[ ... ]]` bodies where operators are plain words.
    pub fn text(self) -> &'static str {
        match self {
            Op::Semi => ";",
            Op::CaseEnd => ";;",
            Op::Amp => "&",
            Op::AndIf => "&&",
            Op::OrIf => "||",
            Op::Pipe => "|",
            Op::PipeAmp => "|&",
            Op::LParen => "(",
            Op::RParen => ")",
            Op::Less => "<",
            Op::Great => ">",
            Op::DGreat => ">>",
            Op::Clobber => ">|",
            Op::LessGreat => "<>",
            Op::LessAnd => "<&",
            Op::GreatAnd => ">&",
            Op::AndGreat => "&>",
            Op::AndDGreat => "&>>",
            Op::TLess => "<<<",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Tok {
    Word(Word),
    /// `2` in `2>file`
    IoNumber(u32),
    Op(Op),
    Newline,
    /// Index into `Lexed::heredocs`.
    HereDoc(usize),
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub pos: usize,
}

#[derive(Debug, Clone)]
pub struct Heredoc {
    pub delim: String,
    pub subs: Vec<Node>,
}

pub struct Lexed {
    pub toks: Vec<Token>,
    pub heredocs: Vec<Heredoc>,
}

pub fn lex(src: &str, depth: usize) -> Result<Lexed, LexError> {
    let mut lx = Lexer {
        chars: src.chars().collect(),
        i: 0,
        depth,
        toks: Vec::new(),
        heredocs: Vec::new(),
        pending: Vec::new(),
        want_delim: None,
    };
    lx.run()?;
    if lx.want_delim.is_some() {
        return Err(LexError::HereDocWithoutDelimiter);
    }
    Ok(Lexed {
        toks: lx.toks,
        heredocs: lx.heredocs,
    })
}

/// Commands hidden in text the shell expands but doesn't split into words
/// (here-doc bodies, `${...}` and `$((...))` contents).
fn subs_in_text(text: &str, depth: usize) -> Result<Vec<Node>, LexError> {
    let mut lx = Lexer::bare(text, depth);
    let mut wb = WordBuilder::default();
    lx.dq_content(None, &mut wb)?;
    Ok(wb.subs)
}

struct Lexer {
    chars: Vec<char>,
    i: usize,
    depth: usize,
    toks: Vec<Token>,
    heredocs: Vec<Heredoc>,
    /// Here-docs whose bodies start after the next newline.
    pending: Vec<PendingHeredoc>,
    /// After `<<` / `<<-`: the next word is the delimiter.
    want_delim: Option<TabStrip>,
}

/// Whether text came from inside quotes or from a backslash escape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quoting {
    Bare,
    Quoted,
}

impl Quoting {
    fn is_quoted(self) -> bool {
        self == Quoting::Quoted
    }
}

/// Where a `$` appears: inside double quotes (or a here-doc body) or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DollarContext {
    Bare,
    DoubleQuoted,
}

/// `<<-` strips leading tabs from the body lines, `<<` does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabStrip {
    Keep,
    Strip,
}

/// A here-doc whose body starts after the next newline.
struct PendingHeredoc {
    idx: usize,
    tabs: TabStrip,
    quoted: Quoting,
}

#[derive(Default)]
struct WordBuilder {
    parts: Vec<Part>,
    subs: Vec<Node>,
}

impl WordBuilder {
    fn lit(&mut self, text: &str, quoting: Quoting) {
        let quoted = quoting.is_quoted();
        if let Some(Part::Lit {
            text: last,
            quoted: q,
        }) = self.parts.last_mut()
            && *q == quoted
        {
            last.push_str(text);
            return;
        }
        self.parts.push(Part::Lit {
            text: text.to_string(),
            quoted,
        });
    }

    fn ch(&mut self, c: char, quoting: Quoting) {
        let mut buf = [0u8; 4];
        self.lit(c.encode_utf8(&mut buf), quoting);
    }

    fn finish(self) -> Word {
        Word {
            parts: self.parts,
            subs: self.subs,
        }
    }
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

mod scan;
mod words;
