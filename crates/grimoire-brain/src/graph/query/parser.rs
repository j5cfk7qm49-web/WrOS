//! Lexer, recursive-descent parser, picker-bound ID binder, and renderer for
//! the WrOS Brain query language.

use std::collections::BTreeMap;
use std::ops::Range;
use std::str::FromStr;

use chrono::NaiveDate;

use crate::graph::edges::{EdgeId, EdgeKind, UnavailableEndpoint};
use crate::graph::fields::{ChoiceId, DiagnosticKind, FiniteNumber, Value};
use crate::graph::items::{Parent, PlacementId};
use crate::graph::query::{
    Atom, Cell, Clause, Comparison, Limits, Query, QueryError, QueryProblem, Relation, Rule, Term,
};
use crate::graph::taxonomy::{TagId, TypeId};
use crate::graph::{Creation, GraphOpId, OperationId};
use crate::library::EditionKey;
use crate::model::{Builtin, FieldId, NodeId, OpId};

/// Expected identifier namespace when resolving a picker `@name` reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingTarget {
    Item,
    Parent,
    Tag,
    Type,
    Field,
    EdgeKind,
    Any,
}

/// Catalog of current user-visible labels mapped to stable Brain IDs.
///
/// Used by the editor picker when binding `@name` references into a saved
/// [`Query`] and when rendering saved stable IDs back with their current labels.
#[derive(Clone, Debug, Default)]
pub struct NameCatalog {
    items: BTreeMap<NodeId, String>,
    tags: BTreeMap<TagId, String>,
    types: BTreeMap<TypeId, String>,
    fields: BTreeMap<FieldId, String>,
    edge_kinds: BTreeMap<EdgeKind, String>,
}

impl NameCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_item(&mut self, id: NodeId, label: impl Into<String>) {
        self.items.insert(id, label.into());
    }

    pub fn remove_item(&mut self, id: NodeId) {
        self.items.remove(&id);
    }

    pub fn insert_tag(&mut self, id: TagId, label: impl Into<String>) {
        self.tags.insert(id, label.into());
    }

    pub fn remove_tag(&mut self, id: TagId) {
        self.tags.remove(&id);
    }

    pub fn insert_type(&mut self, id: TypeId, label: impl Into<String>) {
        self.types.insert(id, label.into());
    }

    pub fn remove_type(&mut self, id: TypeId) {
        self.types.remove(&id);
    }

    pub fn insert_field(&mut self, id: FieldId, label: impl Into<String>) {
        self.fields.insert(id, label.into());
    }

    pub fn remove_field(&mut self, id: FieldId) {
        self.fields.remove(&id);
    }

    pub fn insert_edge_kind(&mut self, kind: EdgeKind, label: impl Into<String>) {
        self.edge_kinds.insert(kind, label.into());
    }

    pub fn remove_edge_kind(&mut self, kind: EdgeKind) {
        self.edge_kinds.remove(&kind);
    }

    pub fn resolve(&self, name: &str, target: BindingTarget) -> Result<Cell, String> {
        let mut matches = Vec::new();
        match target {
            BindingTarget::Item => {
                for (&id, label) in &self.items {
                    if label == name {
                        matches.push((format!("item {}", id.external_id()), Cell::Item(id)));
                    }
                }
            }
            BindingTarget::Parent => {
                if name.eq_ignore_ascii_case("root") {
                    return Ok(Cell::Parent(Parent::Root));
                }
                for (&id, label) in &self.items {
                    if label == name {
                        matches.push((
                            format!("parent {}", id.external_id()),
                            Cell::Parent(Parent::Item(id)),
                        ));
                    }
                }
            }
            BindingTarget::Tag => {
                for (&id, label) in &self.tags {
                    if label == name {
                        matches.push((format!("tag {}", id.external_id()), Cell::Item(id)));
                    }
                }
                if matches.is_empty() {
                    for (&id, label) in &self.items {
                        if label == name {
                            matches.push((format!("item {}", id.external_id()), Cell::Item(id)));
                        }
                    }
                }
            }
            BindingTarget::Type => {
                for (&id, label) in &self.types {
                    if label == name {
                        matches.push((format!("type {}", encode_type_id(id)), Cell::Type(id)));
                    }
                }
            }
            BindingTarget::Field => {
                for (&id, label) in &self.fields {
                    if label == name {
                        matches.push((format!("field {}", encode_field_id(id)), Cell::Field(id)));
                    }
                }
            }
            BindingTarget::EdgeKind => {
                if name.eq_ignore_ascii_case("plain") {
                    matches.push(("kind plain".to_string(), Cell::EdgeKind(EdgeKind::Plain)));
                }
                for (&kind, label) in &self.edge_kinds {
                    if label == name {
                        matches.push((
                            format!("kind {}", encode_edge_kind(kind)),
                            Cell::EdgeKind(kind),
                        ));
                    }
                }
            }
            BindingTarget::Any => {
                for (&id, label) in &self.items {
                    if label == name {
                        matches.push((format!("item {}", id.external_id()), Cell::Item(id)));
                    }
                }
                for (&id, label) in &self.tags {
                    if label == name && !self.items.contains_key(&id) {
                        matches.push((format!("tag {}", id.external_id()), Cell::Item(id)));
                    }
                }
                for (&id, label) in &self.types {
                    if label == name {
                        matches.push((format!("type {}", encode_type_id(id)), Cell::Type(id)));
                    }
                }
                for (&id, label) in &self.fields {
                    if label == name {
                        matches.push((format!("field {}", encode_field_id(id)), Cell::Field(id)));
                    }
                }
                for (&kind, label) in &self.edge_kinds {
                    if label == name {
                        matches.push((
                            format!("kind {}", encode_edge_kind(kind)),
                            Cell::EdgeKind(kind),
                        ));
                    }
                }
            }
        }

        match matches.len() {
            0 => Err(format!("Unknown reference `@{name}`")),
            1 => Ok(matches.remove(0).1),
            _ => {
                let ids = matches
                    .into_iter()
                    .map(|(desc, _)| desc)
                    .collect::<Vec<_>>()
                    .join(", ");
                Err(format!(
                    "Ambiguous reference `@{name}` matches multiple definitions ({ids}); choose a specific definition before saving"
                ))
            }
        }
    }

    pub fn label_for_cell(&self, cell: &Cell) -> Option<String> {
        match cell {
            Cell::Item(id) => self.items.get(id).or_else(|| self.tags.get(id)).cloned(),
            Cell::Parent(Parent::Root) => Some("root".to_string()),
            Cell::Parent(Parent::Item(id)) => self.items.get(id).cloned(),
            Cell::EdgeKind(EdgeKind::Plain) => self
                .edge_kinds
                .get(&EdgeKind::Plain)
                .cloned()
                .or_else(|| Some("plain".to_string())),
            Cell::EdgeKind(kind) => self.edge_kinds.get(kind).cloned(),
            Cell::Type(id) => self.types.get(id).cloned(),
            Cell::Field(id) => self.fields.get(id).cloned(),
            _ => None,
        }
    }
}

/// Parse a query that already uses direct stable `@...` IDs (no picker catalog).
pub fn parse_query(text: &str, limits: Limits) -> Result<Query, QueryError> {
    parse_internal(text, None, limits)
}

/// Parse a query and bind picker `@name` references against `catalog`.
pub fn parse_and_bind(
    text: &str,
    catalog: &NameCatalog,
    limits: Limits,
) -> Result<Query, QueryError> {
    parse_internal(text, Some(catalog), limits)
}

fn parse_internal(
    text: &str,
    catalog: Option<&NameCatalog>,
    limits: Limits,
) -> Result<Query, QueryError> {
    if text.len() > limits.text_bytes {
        return Err(QueryError::Invalid(vec![QueryProblem {
            message: format!(
                "Query text is {} bytes, exceeding the {} byte limit",
                text.len(),
                limits.text_bytes
            ),
            span: Some(limits.text_bytes..text.len()),
        }]));
    }
    let tokens = lex(text)?;
    let mut parser = Parser {
        tokens,
        pos: 0,
        catalog,
        problems: Vec::new(),
    };
    let query = parser.parse_program();
    if !parser.problems.is_empty() {
        return Err(QueryError::Invalid(parser.problems));
    }
    match query {
        Some(q) => Ok(q),
        None => Err(QueryError::Invalid(vec![QueryProblem {
            message: "Expected a Brain query".to_string(),
            span: Some(0..0),
        }])),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum TokenKind {
    Rule,
    Return,
    Where,
    Not,
    True,
    False,
    ColonDash,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LParen,
    RParen,
    Comma,
    Dot,
    Wildcard,
    Ident(String),
    Variable(String),
    Str(String),
    Number(FiniteNumber),
    Date(NaiveDate),
    BoundRef(String),
    Eof,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    span: Range<usize>,
}

fn lex(input: &str) -> Result<Vec<Token>, QueryError> {
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut tokens = Vec::new();
    let mut problems = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        let start = i;
        match b {
            b'(' => {
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::LParen,
                    span: start..i,
                });
            }
            b')' => {
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::RParen,
                    span: start..i,
                });
            }
            b',' => {
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::Comma,
                    span: start..i,
                });
            }
            b'.' => {
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::Dot,
                    span: start..i,
                });
            }
            b':' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'-' {
                    i += 2;
                    tokens.push(Token {
                        kind: TokenKind::ColonDash,
                        span: start..i,
                    });
                } else {
                    i += 1;
                    problems.push(QueryProblem {
                        message: "Expected `:-` after `:`".to_string(),
                        span: Some(start..i),
                    });
                }
            }
            b'=' => {
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::Eq,
                    span: start..i,
                });
            }
            b'!' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                    i += 2;
                    tokens.push(Token {
                        kind: TokenKind::Ne,
                        span: start..i,
                    });
                } else {
                    i += 1;
                    problems.push(QueryProblem {
                        message: "Expected `!=` after `!`".to_string(),
                        span: Some(start..i),
                    });
                }
            }
            b'<' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                    i += 2;
                    tokens.push(Token {
                        kind: TokenKind::Le,
                        span: start..i,
                    });
                } else {
                    i += 1;
                    tokens.push(Token {
                        kind: TokenKind::Lt,
                        span: start..i,
                    });
                }
            }
            b'>' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                    i += 2;
                    tokens.push(Token {
                        kind: TokenKind::Ge,
                        span: start..i,
                    });
                } else {
                    i += 1;
                    tokens.push(Token {
                        kind: TokenKind::Gt,
                        span: start..i,
                    });
                }
            }
            b'?' => {
                i += 1;
                let name_start = i;
                while i < bytes.len() && is_ident_continue(bytes[i]) {
                    i += 1;
                }
                if i == name_start || !is_ident_start(bytes[name_start]) {
                    problems.push(QueryProblem {
                        message: "Expected a variable name after `?`".to_string(),
                        span: Some(start..i),
                    });
                } else {
                    tokens.push(Token {
                        kind: TokenKind::Variable(input[name_start..i].to_string()),
                        span: start..i,
                    });
                }
            }
            b'"' => match lex_quoted_string(input, &mut i) {
                Ok(s) => tokens.push(Token {
                    kind: TokenKind::Str(s),
                    span: start..i,
                }),
                Err(msg) => problems.push(QueryProblem {
                    message: msg,
                    span: Some(start..i),
                }),
            },
            b'@' => {
                i += 1;
                if i < bytes.len() && bytes[i] == b'"' {
                    match lex_quoted_string(input, &mut i) {
                        Ok(s) => {
                            if s.is_empty() {
                                problems.push(QueryProblem {
                                    message: "Reference name after `@` cannot be empty".to_string(),
                                    span: Some(start..i),
                                });
                            } else {
                                tokens.push(Token {
                                    kind: TokenKind::BoundRef(s),
                                    span: start..i,
                                });
                            }
                        }
                        Err(msg) => problems.push(QueryProblem {
                            message: msg,
                            span: Some(start..i),
                        }),
                    }
                } else {
                    let ref_start = i;
                    while i < bytes.len() && is_ref_char(bytes[i]) {
                        // Do not consume a trailing period that terminates a clause/program.
                        if bytes[i] == b'.'
                            && (i + 1 >= bytes.len()
                                || bytes[i + 1].is_ascii_whitespace()
                                || bytes[i + 1] == b'#')
                        {
                            break;
                        }
                        i += 1;
                    }
                    if i == ref_start {
                        problems.push(QueryProblem {
                            message: "Expected a reference name or ID after `@`".to_string(),
                            span: Some(start..i),
                        });
                    } else {
                        tokens.push(Token {
                            kind: TokenKind::BoundRef(input[ref_start..i].to_string()),
                            span: start..i,
                        });
                    }
                }
            }
            b'0'..=b'9' => {
                if looks_like_date(bytes, i) {
                    let date_end = i + 10;
                    let raw = &input[i..date_end];
                    i = date_end;
                    match NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
                        Ok(date) => tokens.push(Token {
                            kind: TokenKind::Date(date),
                            span: start..i,
                        }),
                        Err(_) => problems.push(QueryProblem {
                            message: format!("Invalid date literal `{raw}`"),
                            span: Some(start..i),
                        }),
                    }
                } else {
                    lex_number(input, &mut i, start, &mut tokens, &mut problems);
                }
            }
            b'-' => {
                if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                    lex_number(input, &mut i, start, &mut tokens, &mut problems);
                } else {
                    i += 1;
                    problems.push(QueryProblem {
                        message: "Unexpected `-`".to_string(),
                        span: Some(start..i),
                    });
                }
            }
            _ if is_ident_start(b) => {
                while i < bytes.len() && is_ident_continue(bytes[i]) {
                    i += 1;
                }
                let word = &input[start..i];
                let kind = match word {
                    "rule" => TokenKind::Rule,
                    "return" => TokenKind::Return,
                    "where" => TokenKind::Where,
                    "not" => TokenKind::Not,
                    "true" => TokenKind::True,
                    "false" => TokenKind::False,
                    "_" => TokenKind::Wildcard,
                    _ => TokenKind::Ident(word.to_string()),
                };
                tokens.push(Token {
                    kind,
                    span: start..i,
                });
            }
            _ => {
                let ch = input[i..].chars().next().unwrap_or('\u{FFFD}');
                i += ch.len_utf8();
                problems.push(QueryProblem {
                    message: format!("Unexpected character `{ch}`"),
                    span: Some(start..i),
                });
            }
        }
    }

    if !problems.is_empty() {
        return Err(QueryError::Invalid(problems));
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        span: input.len()..input.len(),
    });
    Ok(tokens)
}

fn lex_quoted_string(input: &str, i: &mut usize) -> Result<String, String> {
    let bytes = input.as_bytes();
    *i += 1; // opening quote
    let mut out = String::new();
    while *i < bytes.len() {
        let ch = input[*i..].chars().next().unwrap_or('\u{FFFD}');
        *i += ch.len_utf8();
        match ch {
            '"' => return Ok(out),
            '\\' => {
                if *i >= bytes.len() {
                    return Err("Unterminated escape sequence in string literal".to_string());
                }
                let esc = input[*i..].chars().next().unwrap_or('\u{FFFD}');
                *i += esc.len_utf8();
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => {
                        return Err(format!(
                            "Unknown escape sequence `\\{other}` in string literal"
                        ));
                    }
                }
            }
            other => out.push(other),
        }
    }
    Err("Unterminated string literal".to_string())
}

fn looks_like_date(bytes: &[u8], i: usize) -> bool {
    if i + 10 > bytes.len() {
        return false;
    }
    let slice = &bytes[i..i + 10];
    let pattern = slice[0].is_ascii_digit()
        && slice[1].is_ascii_digit()
        && slice[2].is_ascii_digit()
        && slice[3].is_ascii_digit()
        && slice[4] == b'-'
        && slice[5].is_ascii_digit()
        && slice[6].is_ascii_digit()
        && slice[7] == b'-'
        && slice[8].is_ascii_digit()
        && slice[9].is_ascii_digit();
    if !pattern {
        return false;
    }
    if i + 10 < bytes.len() {
        let next = bytes[i + 10];
        if next.is_ascii_alphanumeric() || next == b'_' || next == b'-' {
            return false;
        }
    }
    true
}

fn lex_number(
    input: &str,
    i: &mut usize,
    start: usize,
    tokens: &mut Vec<Token>,
    problems: &mut Vec<QueryProblem>,
) {
    let bytes = input.as_bytes();
    if bytes[*i] == b'-' {
        *i += 1;
    }
    while *i < bytes.len() && bytes[*i].is_ascii_digit() {
        *i += 1;
    }
    if *i + 1 < bytes.len() && bytes[*i] == b'.' && bytes[*i + 1].is_ascii_digit() {
        *i += 1;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
    }
    if *i < bytes.len() && (bytes[*i] == b'e' || bytes[*i] == b'E') {
        let exp_pos = *i;
        *i += 1;
        if *i < bytes.len() && (bytes[*i] == b'+' || bytes[*i] == b'-') {
            *i += 1;
        }
        let digits_start = *i;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i == digits_start {
            *i = exp_pos;
        }
    }
    let raw = &input[start..*i];
    match raw
        .parse::<f64>()
        .ok()
        .and_then(|n| FiniteNumber::try_from(n).ok())
    {
        Some(num) => tokens.push(Token {
            kind: TokenKind::Number(num),
            span: start..*i,
        }),
        None => problems.push(QueryProblem {
            message: format!("Invalid finite number literal `{raw}`"),
            span: Some(start..*i),
        }),
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_ref_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.' | b'/')
}

struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    catalog: Option<&'a NameCatalog>,
    problems: Vec<QueryProblem>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| &self.tokens[self.tokens.len() - 1])
    }

    fn peek_next(&self) -> &Token {
        self.tokens
            .get(self.pos + 1)
            .unwrap_or_else(|| &self.tokens[self.tokens.len() - 1])
    }

    fn bump(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn expect(&mut self, expected: &TokenKind, label: &str) -> bool {
        if &self.peek().kind == expected {
            self.bump();
            true
        } else {
            let span = self.peek().span.clone();
            self.problems.push(QueryProblem {
                message: format!("Expected {label}"),
                span: Some(span),
            });
            false
        }
    }

    fn parse_program(&mut self) -> Option<Query> {
        let mut rules = Vec::new();
        while self.peek().kind == TokenKind::Rule {
            if let Some(rule) = self.parse_rule() {
                rules.push(rule);
            } else {
                self.sync_to_dot();
            }
        }

        if !self.expect(&TokenKind::Return, "`return`") {
            return None;
        }
        if !self.expect(&TokenKind::LParen, "`(` after `return`") {
            return None;
        }

        let mut columns = Vec::new();
        loop {
            let tok = self.peek().clone();
            match tok.kind {
                TokenKind::Variable(name) => {
                    self.bump();
                    columns.push(Term::Variable(name));
                }
                _ => {
                    self.problems.push(QueryProblem {
                        message: "Expected a variable like `?item` in `return (...)`".to_string(),
                        span: Some(tok.span),
                    });
                    return None;
                }
            }
            if self.peek().kind == TokenKind::Comma {
                self.bump();
            } else {
                break;
            }
        }

        if !self.expect(&TokenKind::RParen, "`)` after return variables") {
            return None;
        }
        if !self.expect(&TokenKind::Where, "`where`") {
            return None;
        }

        let body = self.parse_body()?;
        if !self.expect(&TokenKind::Dot, "`.` at end of query") {
            return None;
        }
        if self.peek().kind != TokenKind::Eof {
            let span = self.peek().span.clone();
            self.problems.push(QueryProblem {
                message: "Unexpected trailing tokens after `.`".to_string(),
                span: Some(span),
            });
            return None;
        }

        Some(Query {
            columns,
            body,
            rules,
        })
    }

    fn parse_rule(&mut self) -> Option<Rule> {
        self.expect(&TokenKind::Rule, "`rule`");
        let name_tok = self.bump();
        let name = match name_tok.kind {
            TokenKind::Ident(name) => {
                if builtin_relation(&name).is_some() {
                    self.problems.push(QueryProblem {
                        message: format!("Rule name `{name}` cannot shadow a built-in relation"),
                        span: Some(name_tok.span),
                    });
                }
                name
            }
            _ => {
                self.problems.push(QueryProblem {
                    message: "Expected rule predicate name after `rule`".to_string(),
                    span: Some(name_tok.span),
                });
                return None;
            }
        };

        if !self.expect(&TokenKind::LParen, "`(` after rule name") {
            return None;
        }
        let mut parameters = Vec::new();
        loop {
            let tok = self.peek().clone();
            match tok.kind {
                TokenKind::Variable(v) => {
                    self.bump();
                    parameters.push(v);
                }
                _ => {
                    self.problems.push(QueryProblem {
                        message: "Rule head arguments must be variables like `?x`".to_string(),
                        span: Some(tok.span),
                    });
                    return None;
                }
            }
            if self.peek().kind == TokenKind::Comma {
                self.bump();
            } else {
                break;
            }
        }
        if !self.expect(&TokenKind::RParen, "`)` after rule parameters") {
            return None;
        }
        if !self.expect(&TokenKind::ColonDash, "`:-`") {
            return None;
        }
        let body = self.parse_body()?;
        if !self.expect(&TokenKind::Dot, "`.` at end of rule") {
            return None;
        }
        Some(Rule {
            name,
            parameters,
            body,
        })
    }

    fn parse_body(&mut self) -> Option<Vec<Clause>> {
        let mut clauses = Vec::new();
        loop {
            let clause = self.parse_clause()?;
            clauses.push(clause);
            if self.peek().kind == TokenKind::Comma {
                self.bump();
            } else {
                break;
            }
        }
        Some(clauses)
    }

    fn parse_clause(&mut self) -> Option<Clause> {
        if self.peek().kind == TokenKind::Not {
            self.bump();
            let atom = self.parse_call()?;
            return Some(Clause::Negative(atom));
        }

        if matches!(self.peek().kind, TokenKind::Ident(_))
            && self.peek_next().kind == TokenKind::LParen
        {
            let atom = self.parse_call()?;
            return Some(Clause::Positive(atom));
        }

        let left = self.parse_term(BindingTarget::Any)?;
        let op_tok = self.bump();
        let operator = match op_tok.kind {
            TokenKind::Eq => Comparison::Eq,
            TokenKind::Ne => Comparison::Ne,
            TokenKind::Lt => Comparison::Lt,
            TokenKind::Le => Comparison::Le,
            TokenKind::Gt => Comparison::Gt,
            TokenKind::Ge => Comparison::Ge,
            _ => {
                self.problems.push(QueryProblem {
                    message: "Expected a comparison operator (`=`, `!=`, `<`, `<=`, `>`, `>=`)"
                        .to_string(),
                    span: Some(op_tok.span),
                });
                return None;
            }
        };
        let right = self.parse_term(BindingTarget::Any)?;
        Some(Clause::Compare {
            left,
            operator,
            right,
        })
    }

    fn parse_call(&mut self) -> Option<Atom> {
        let name_tok = self.bump();
        let name = match name_tok.kind {
            TokenKind::Ident(name) => name,
            _ => {
                self.problems.push(QueryProblem {
                    message: "Expected a relation or rule name".to_string(),
                    span: Some(name_tok.span),
                });
                return None;
            }
        };
        let relation = builtin_relation(&name).unwrap_or(Relation::Rule(name));

        if !self.expect(&TokenKind::LParen, "`(` after relation name") {
            return None;
        }

        let mut terms = Vec::new();
        let mut arg_index = 0usize;
        loop {
            let target = expected_binding_target(&relation, arg_index);
            let term = self.parse_term(target)?;
            terms.push(term);
            arg_index += 1;
            if self.peek().kind == TokenKind::Comma {
                self.bump();
            } else {
                break;
            }
        }
        if !self.expect(&TokenKind::RParen, "`)` after call arguments") {
            return None;
        }
        Some(Atom { relation, terms })
    }

    fn parse_term(&mut self, target: BindingTarget) -> Option<Term> {
        let tok = self.bump();
        match tok.kind {
            TokenKind::Variable(name) => Some(Term::Variable(name)),
            TokenKind::Wildcard => Some(Term::Wildcard),
            TokenKind::Str(s) => Some(Term::Literal(Cell::Value(Value::Text(s)))),
            TokenKind::Number(n) => Some(Term::Literal(Cell::Value(Value::Number(n)))),
            TokenKind::Date(d) => Some(Term::Literal(Cell::Value(Value::Date(d)))),
            TokenKind::True => Some(Term::Literal(Cell::Value(Value::Text("true".to_string())))),
            TokenKind::False => Some(Term::Literal(Cell::Value(Value::Text("false".to_string())))),
            TokenKind::BoundRef(raw) => {
                if let Some(cell) = parse_direct_bound_id(&raw, target) {
                    return Some(Term::Literal(cell));
                }
                if let Some(catalog) = self.catalog {
                    match catalog.resolve(&raw, target) {
                        Ok(cell) => Some(Term::Literal(cell)),
                        Err(msg) => {
                            self.problems.push(QueryProblem {
                                message: msg,
                                span: Some(tok.span),
                            });
                            None
                        }
                    }
                } else {
                    self.problems.push(QueryProblem {
                        message: format!(
                            "Unbound reference `@{raw}`; bind picker names or use a stable ID"
                        ),
                        span: Some(tok.span),
                    });
                    None
                }
            }
            _ => {
                self.problems.push(QueryProblem {
                    message: "Expected a term (variable, literal, or `@reference`)".to_string(),
                    span: Some(tok.span),
                });
                None
            }
        }
    }

    fn sync_to_dot(&mut self) {
        while !matches!(self.peek().kind, TokenKind::Dot | TokenKind::Eof) {
            self.bump();
        }
        if self.peek().kind == TokenKind::Dot {
            self.bump();
        }
    }
}

pub(crate) fn builtin_relation(name: &str) -> Option<Relation> {
    match name {
        "item" => Some(Relation::Item),
        "text" => Some(Relation::Text),
        "tag" => Some(Relation::Tag),
        "tag_under" => Some(Relation::TagUnder),
        "direct_type" => Some(Relation::DirectType),
        "type" => Some(Relation::Type),
        "extends" => Some(Relation::Extends),
        "value" => Some(Relation::Value),
        "edge" => Some(Relation::Edge),
        "placed" => Some(Relation::Placed),
        "source" => Some(Relation::Source),
        "incomplete" => Some(Relation::Incomplete),
        "conflict" => Some(Relation::Conflict),
        "alternative" => Some(Relation::Alternative),
        "unresolved" => Some(Relation::Unresolved),
        _ => None,
    }
}

pub(crate) fn relation_name(relation: &Relation) -> &str {
    match relation {
        Relation::Item => "item",
        Relation::Text => "text",
        Relation::Tag => "tag",
        Relation::TagUnder => "tag_under",
        Relation::DirectType => "direct_type",
        Relation::Type => "type",
        Relation::Extends => "extends",
        Relation::Value => "value",
        Relation::Edge => "edge",
        Relation::Placed => "placed",
        Relation::Source => "source",
        Relation::Incomplete => "incomplete",
        Relation::Conflict => "conflict",
        Relation::Alternative => "alternative",
        Relation::Unresolved => "unresolved",
        Relation::Rule(name) => name.as_str(),
    }
}

fn expected_binding_target(relation: &Relation, index: usize) -> BindingTarget {
    match (relation, index) {
        (Relation::Item | Relation::Incomplete, 0) => BindingTarget::Item,
        (Relation::Text, 0) => BindingTarget::Item,
        (Relation::Tag, 0) => BindingTarget::Item,
        (Relation::Tag, 1) => BindingTarget::Tag,
        (Relation::TagUnder, 0 | 1) => BindingTarget::Tag,
        (Relation::DirectType | Relation::Type, 0) => BindingTarget::Item,
        (Relation::DirectType | Relation::Type, 1) => BindingTarget::Type,
        (Relation::Extends, 0 | 1) => BindingTarget::Type,
        (Relation::Value | Relation::Conflict | Relation::Alternative, 0) => BindingTarget::Item,
        (Relation::Value | Relation::Conflict | Relation::Alternative, 1) => BindingTarget::Field,
        (Relation::Edge, 1 | 3) => BindingTarget::Item,
        (Relation::Edge, 2) => BindingTarget::EdgeKind,
        (Relation::Placed, 1) => BindingTarget::Parent,
        (Relation::Placed, 2) => BindingTarget::Item,
        (Relation::Source, 0) => BindingTarget::Item,
        (Relation::Unresolved, 1) => BindingTarget::Item,
        _ => BindingTarget::Any,
    }
}

/// Parse a direct stable ID token (without leading `@`).
pub(crate) fn parse_direct_bound_id(raw: &str, target: BindingTarget) -> Option<Cell> {
    if let Some((prefix, rest)) = raw.split_once(':') {
        return match prefix {
            "item" => NodeId::from_str(rest).ok().map(Cell::Item),
            "parent" => {
                if rest == "root" {
                    Some(Cell::Parent(Parent::Root))
                } else {
                    NodeId::from_str(rest)
                        .ok()
                        .map(|n| Cell::Parent(Parent::Item(n)))
                }
            }
            "placement" => decode_placement_id(rest).map(Cell::Placement),
            "edge" => decode_edge_id(rest).map(Cell::Edge),
            "kind" => decode_edge_kind(rest).map(Cell::EdgeKind),
            "type" => decode_type_id(rest).map(Cell::Type),
            "field" => decode_field_id(rest).map(Cell::Field),
            "choice" => decode_choice_id(rest).map(|c| Cell::Value(Value::Choice(c))),
            "link" => NodeId::from_str(rest)
                .ok()
                .map(|n| Cell::Value(Value::Link(n))),
            "url" => Some(Cell::Value(Value::Url(rest.to_string()))),
            "hash" => decode_hash(rest).map(|h| Cell::Value(Value::FileHash(h))),
            "op" => decode_operation_id(rest).map(Cell::Operation),
            "edition" => decode_edition_key(rest).map(Cell::Edition),
            "diag" => decode_diagnostic_kind(rest).map(Cell::Diagnostic),
            "unavailable" => decode_unavailable_endpoint(rest).map(Cell::Unavailable),
            _ => None,
        };
    }

    // Shorthand for direct NodeId external IDs (`n-...`, `b-...`, `d-...`).
    if let Ok(node) = NodeId::from_str(raw) {
        return Some(match target {
            BindingTarget::Parent => Cell::Parent(Parent::Item(node)),
            BindingTarget::Type => Cell::Type(TypeId::Item(node)),
            _ => Cell::Item(node),
        });
    }
    None
}

/// Render a saved [`Query`] using current human-readable labels from `catalog`,
/// displaying missing definitions explicitly when an ID is absent from `catalog`.
pub fn render_query(query: &Query, catalog: &NameCatalog) -> String {
    render_query_with(query, Some(catalog))
}

/// Render a saved [`Query`] using direct stable IDs that round-trip through
/// [`parse_query`] without needing a catalog.
pub fn render_stable_query(query: &Query) -> String {
    render_query_with(query, None)
}

fn render_query_with(query: &Query, catalog: Option<&NameCatalog>) -> String {
    let mut out = String::new();
    for rule in &query.rules {
        out.push_str("rule ");
        out.push_str(&rule.name);
        out.push('(');
        for (idx, param) in rule.parameters.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            out.push('?');
            out.push_str(param);
        }
        out.push_str(") :- ");
        render_clauses(&rule.body, catalog, &mut out);
        out.push_str(".\n");
    }

    out.push_str("return (");
    for (idx, col) in query.columns.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        render_term(col, catalog, &mut out);
    }
    out.push_str(") where ");
    render_clauses(&query.body, catalog, &mut out);
    out.push('.');
    out
}

fn render_clauses(clauses: &[Clause], catalog: Option<&NameCatalog>, out: &mut String) {
    for (idx, clause) in clauses.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        match clause {
            Clause::Positive(atom) => render_atom(atom, catalog, out),
            Clause::Negative(atom) => {
                out.push_str("not ");
                render_atom(atom, catalog, out);
            }
            Clause::Compare {
                left,
                operator,
                right,
            } => {
                render_term(left, catalog, out);
                out.push(' ');
                out.push_str(match operator {
                    Comparison::Eq => "=",
                    Comparison::Ne => "!=",
                    Comparison::Lt => "<",
                    Comparison::Le => "<=",
                    Comparison::Gt => ">",
                    Comparison::Ge => ">=",
                });
                out.push(' ');
                render_term(right, catalog, out);
            }
        }
    }
}

fn render_atom(atom: &Atom, catalog: Option<&NameCatalog>, out: &mut String) {
    out.push_str(relation_name(&atom.relation));
    out.push('(');
    for (idx, term) in atom.terms.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        render_term(term, catalog, out);
    }
    out.push(')');
}

fn render_term(term: &Term, catalog: Option<&NameCatalog>, out: &mut String) {
    match term {
        Term::Variable(name) => {
            out.push('?');
            out.push_str(name);
        }
        Term::Wildcard => out.push('_'),
        Term::Literal(cell) => render_cell(cell, catalog, out),
    }
}

fn render_cell(cell: &Cell, catalog: Option<&NameCatalog>, out: &mut String) {
    match cell {
        Cell::Value(Value::Text(s)) => push_quoted_string(s, out),
        Cell::Value(Value::Number(n)) => out.push_str(&String::from(*n)),
        Cell::Value(Value::Date(d)) => out.push_str(&d.format("%Y-%m-%d").to_string()),
        // Keep stable `@link:` spelling so re-binding preserves Value::Link instead of Item.
        Cell::Value(Value::Link(_)) => {
            let encoded = encode_stable_cell_ref(cell);
            push_at_label(&encoded, out);
        }
        _ => {
            if let Some(cat) = catalog {
                if let Some(label) = cat.label_for_cell(cell) {
                    push_at_label(&label, out);
                } else {
                    out.push_str("@<missing:");
                    out.push_str(&encode_stable_cell_ref(cell));
                    out.push('>');
                }
            } else {
                let encoded = encode_stable_cell_ref(cell);
                push_at_label(&encoded, out);
            }
        }
    }
}

fn push_at_label(label: &str, out: &mut String) {
    out.push('@');
    if !label.is_empty() && label.bytes().all(is_ref_char) && !label.ends_with('.') {
        out.push_str(label);
    } else {
        push_quoted_string(label, out);
    }
}

fn push_quoted_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
}

// --- Canonical ID encodings shared across parser and SQL compiler ---

pub(crate) fn encode_creation(c: Creation) -> String {
    format!(
        "{:016x}:{:016x}:{:08x}",
        c.operation.clock, c.operation.device, c.slot
    )
}

pub(crate) fn decode_creation(raw: &str) -> Option<Creation> {
    let mut parts = raw.split(':');
    let clock = u64::from_str_radix(parts.next()?, 16).ok()?;
    let device = u64::from_str_radix(parts.next()?, 16).ok()?;
    let slot = u32::from_str_radix(parts.next()?, 16).ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Creation {
        operation: GraphOpId { clock, device },
        slot,
    })
}

pub(crate) fn encode_parent(parent: Parent) -> String {
    match parent {
        Parent::Root => "root".to_string(),
        Parent::Item(node) => format!("item:{}", node.external_id()),
    }
}

pub(crate) fn encode_placement_id(id: PlacementId) -> String {
    match id {
        PlacementId::Legacy(node) => format!("legacy:{}", node.external_id()),
        PlacementId::Created(c) => format!("created:{}", encode_creation(c)),
    }
}

fn decode_placement_id(raw: &str) -> Option<PlacementId> {
    let (kind, rest) = raw.split_once(':')?;
    match kind {
        "legacy" => NodeId::from_str(rest).ok().map(PlacementId::Legacy),
        "created" => decode_creation(rest).map(PlacementId::Created),
        _ => None,
    }
}

pub(crate) fn encode_edge_id(id: EdgeId) -> String {
    match id {
        EdgeId::Legacy { from, to } => {
            format!("legacy:{}:{}", from.external_id(), to.external_id())
        }
        EdgeId::Created(c) => format!("created:{}", encode_creation(c)),
    }
}

fn decode_edge_id(raw: &str) -> Option<EdgeId> {
    let (kind, rest) = raw.split_once(':')?;
    match kind {
        "legacy" => {
            let (from, to) = rest.split_once(':')?;
            Some(EdgeId::Legacy {
                from: NodeId::from_str(from).ok()?,
                to: NodeId::from_str(to).ok()?,
            })
        }
        "created" => decode_creation(rest).map(EdgeId::Created),
        _ => None,
    }
}

pub(crate) fn encode_edge_kind(kind: EdgeKind) -> String {
    match kind {
        EdgeKind::Plain => "plain".to_string(),
        EdgeKind::Named(c) => format!("named:{}", encode_creation(c)),
    }
}

fn decode_edge_kind(raw: &str) -> Option<EdgeKind> {
    if raw == "plain" {
        return Some(EdgeKind::Plain);
    }
    let rest = raw.strip_prefix("named:")?;
    decode_creation(rest).map(EdgeKind::Named)
}

pub(crate) fn encode_type_id(id: TypeId) -> String {
    match id {
        TypeId::Item(node) => format!("item:{}", node.external_id()),
        TypeId::LegacyCompanion(node) => format!("legacy:{}", node.external_id()),
    }
}

fn decode_type_id(raw: &str) -> Option<TypeId> {
    let (kind, rest) = raw.split_once(':')?;
    match kind {
        "item" => NodeId::from_str(rest).ok().map(TypeId::Item),
        "legacy" => NodeId::from_str(rest).ok().map(TypeId::LegacyCompanion),
        _ => None,
    }
}

pub(crate) fn encode_field_id(id: FieldId) -> String {
    match id {
        FieldId::Custom(OpId { clock, device }) => format!("custom:{clock:016x}:{device:016x}"),
        FieldId::Builtin { tag, slot } => format!("builtin:{}:{slot:04x}", tag.name()),
        FieldId::Graph(c) => format!("graph:{}", encode_creation(c)),
    }
}

fn decode_field_id(raw: &str) -> Option<FieldId> {
    let (kind, rest) = raw.split_once(':')?;
    match kind {
        "custom" => {
            let (clock, device) = rest.split_once(':')?;
            Some(FieldId::Custom(OpId {
                clock: u64::from_str_radix(clock, 16).ok()?,
                device: u64::from_str_radix(device, 16).ok()?,
            }))
        }
        "builtin" => {
            let (tag_name, slot) = rest.split_once(':')?;
            let tag = Builtin::ALL.into_iter().find(|b| b.name() == tag_name)?;
            let slot = u16::from_str_radix(slot, 16).ok()?;
            Some(FieldId::Builtin { tag, slot })
        }
        "graph" => decode_creation(rest).map(FieldId::Graph),
        _ => None,
    }
}

pub(crate) fn encode_choice_id(id: &ChoiceId) -> String {
    match id {
        ChoiceId::Legacy { field, label } => {
            format!("legacy:{}:{label}", encode_field_id(*field))
        }
        ChoiceId::Created(c) => format!("created:{}", encode_creation(*c)),
    }
}

fn decode_choice_id(raw: &str) -> Option<ChoiceId> {
    if let Some(rest) = raw.strip_prefix("created:") {
        return decode_creation(rest).map(ChoiceId::Created);
    }
    let rest = raw.strip_prefix("legacy:")?;
    // Field encoding has 2 colons (custom/builtin) or 3 colons (graph).
    let field_kind = rest.split(':').next()?;
    let colons = if field_kind == "graph" { 4 } else { 3 };
    let mut split_idx = None;
    let mut seen = 0;
    for (idx, b) in rest.bytes().enumerate() {
        if b == b':' {
            seen += 1;
            if seen == colons {
                split_idx = Some(idx);
                break;
            }
        }
    }
    let idx = split_idx?;
    let field = decode_field_id(&rest[..idx])?;
    let label = rest[idx + 1..].to_string();
    Some(ChoiceId::Legacy { field, label })
}

pub(crate) fn encode_operation_id(op: OperationId) -> String {
    match op {
        OperationId::Legacy(OpId { clock, device }) => format!("legacy:{clock:016x}:{device:016x}"),
        OperationId::Graph(GraphOpId { clock, device }) => {
            format!("graph:{clock:016x}:{device:016x}")
        }
    }
}

fn decode_operation_id(raw: &str) -> Option<OperationId> {
    let (kind, rest) = raw.split_once(':')?;
    let (clock, device) = rest.split_once(':')?;
    let clock = u64::from_str_radix(clock, 16).ok()?;
    let device = u64::from_str_radix(device, 16).ok()?;
    match kind {
        "legacy" => Some(OperationId::Legacy(OpId { clock, device })),
        "graph" => Some(OperationId::Graph(GraphOpId { clock, device })),
        _ => None,
    }
}

pub(crate) fn encode_edition_key(key: EditionKey) -> String {
    format!(
        "{}:{:016x}:{:016x}",
        key.work.external_id(),
        key.edition.clock,
        key.edition.device
    )
}

fn decode_edition_key(raw: &str) -> Option<EditionKey> {
    let mut parts = raw.split(':');
    let work = NodeId::from_str(parts.next()?).ok()?;
    let clock = u64::from_str_radix(parts.next()?, 16).ok()?;
    let device = u64::from_str_radix(parts.next()?, 16).ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(EditionKey {
        work,
        edition: OpId { clock, device },
    })
}

pub(crate) fn encode_diagnostic_kind(kind: DiagnosticKind) -> &'static str {
    match kind {
        DiagnosticKind::MissingEssential => "missing_essential",
        DiagnosticKind::Unparseable => "unparseable",
        DiagnosticKind::DisallowedValue => "disallowed_value",
        DiagnosticKind::InvalidTarget => "invalid_target",
        DiagnosticKind::ExcessValues => "excess_values",
        DiagnosticKind::ValueConflict => "value_conflict",
        DiagnosticKind::SchemaConflict => "schema_conflict",
    }
}

fn decode_diagnostic_kind(raw: &str) -> Option<DiagnosticKind> {
    match raw {
        "missing_essential" => Some(DiagnosticKind::MissingEssential),
        "unparseable" => Some(DiagnosticKind::Unparseable),
        "disallowed_value" => Some(DiagnosticKind::DisallowedValue),
        "invalid_target" => Some(DiagnosticKind::InvalidTarget),
        "excess_values" => Some(DiagnosticKind::ExcessValues),
        "value_conflict" => Some(DiagnosticKind::ValueConflict),
        "schema_conflict" => Some(DiagnosticKind::SchemaConflict),
        _ => None,
    }
}

pub(crate) fn encode_unavailable_endpoint(endpoint: UnavailableEndpoint) -> &'static str {
    match endpoint {
        UnavailableEndpoint::Deleted => "deleted",
        UnavailableEndpoint::Pending => "pending",
        UnavailableEndpoint::Missing => "missing",
    }
}

fn decode_unavailable_endpoint(raw: &str) -> Option<UnavailableEndpoint> {
    match raw {
        "deleted" => Some(UnavailableEndpoint::Deleted),
        "pending" => Some(UnavailableEndpoint::Pending),
        "missing" => Some(UnavailableEndpoint::Missing),
        _ => None,
    }
}

pub(crate) fn encode_hash(hash: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for byte in hash {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn decode_hash(raw: &str) -> Option<[u8; 32]> {
    if raw.len() != 64 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (idx, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&raw[idx * 2..idx * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn encode_stable_cell_ref(cell: &Cell) -> String {
    match cell {
        Cell::Item(id) => format!("item:{}", id.external_id()),
        Cell::Parent(Parent::Root) => "parent:root".to_string(),
        Cell::Parent(Parent::Item(id)) => format!("parent:{}", id.external_id()),
        Cell::Placement(id) => format!("placement:{}", encode_placement_id(*id)),
        Cell::Edge(id) => format!("edge:{}", encode_edge_id(*id)),
        Cell::EdgeKind(kind) => format!("kind:{}", encode_edge_kind(*kind)),
        Cell::Type(id) => format!("type:{}", encode_type_id(*id)),
        Cell::Field(id) => format!("field:{}", encode_field_id(*id)),
        Cell::Operation(op) => format!("op:{}", encode_operation_id(*op)),
        Cell::Edition(key) => format!("edition:{}", encode_edition_key(*key)),
        Cell::Diagnostic(kind) => format!("diag:{}", encode_diagnostic_kind(*kind)),
        Cell::Unavailable(u) => format!("unavailable:{}", encode_unavailable_endpoint(*u)),
        Cell::Value(Value::Choice(id)) => format!("choice:{}", encode_choice_id(id)),
        Cell::Value(Value::Link(id)) => format!("link:{}", id.external_id()),
        Cell::Value(Value::Url(url)) => format!("url:{url}"),
        Cell::Value(Value::FileHash(hash)) => format!("hash:{}", encode_hash(hash)),
        Cell::Value(Value::Text(s)) => s.clone(),
        Cell::Value(Value::Number(n)) => String::from(*n),
        Cell::Value(Value::Date(d)) => d.format("%Y-%m-%d").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc36_cr250_044() {
        let malformed = format!("aé{}", "0".repeat(61));
        assert_eq!(malformed.len(), 64);
        assert_eq!(decode_hash(&malformed), None);

        let valid = "a0".repeat(32);
        let decoded = decode_hash(&valid).expect("valid hex hash");
        assert_eq!(encode_hash(&decoded), valid);
    }

    #[test]
    fn rc36_cr250_045() {
        let book = NodeId::from_str("b-book").expect("valid builtin node id");
        let cell = Cell::Parent(Parent::Item(book));
        let rendered = encode_stable_cell_ref(&cell);
        assert_eq!(rendered, "parent:b-book");
        assert_eq!(
            parse_direct_bound_id(&rendered, BindingTarget::Any),
            Some(cell)
        );

        let root = Cell::Parent(Parent::Root);
        let rendered_root = encode_stable_cell_ref(&root);
        assert_eq!(rendered_root, "parent:root");
        assert_eq!(
            parse_direct_bound_id(&rendered_root, BindingTarget::Any),
            Some(root)
        );
    }

    #[test]
    fn rc36_cr250_043() {
        let book = NodeId::from_str("b-book").expect("valid builtin node id");
        let mut catalog = NameCatalog::default();
        catalog.items.insert(book, "Book".to_string());
        assert_eq!(
            catalog.label_for_cell(&Cell::Value(Value::Link(book))),
            None
        );

        let query = parse_query(
            "return (?i) where value(?i, _, @link:b-book).",
            Limits::default(),
        )
        .expect("parse");
        let rendered = render_query(&query, &catalog);
        assert!(rendered.contains("@link:b-book"), "got: {rendered}");
        assert!(!rendered.contains("@Book"), "got: {rendered}");
        assert!(!rendered.contains("@<missing:"), "got: {rendered}");
        let reparsed = parse_and_bind(&rendered, &catalog, Limits::default()).expect("reparse");
        assert_eq!(reparsed, query);
    }
}
