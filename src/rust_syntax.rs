//! Syntax postcondition for the Rust translation units GERC emits.
//!
//! The lexer accepts Rust tokens with identifiers restricted to ASCII. The
//! parser accepts the item, type and expression shapes that the emitters write
//! and rejects everything else.

use std::fmt;

/// A rejected Rust source with a 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SyntaxError {
    message: String,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// Checks that `content` is a complete Rust file built only from emitted shapes.
pub(crate) fn parse_file(content: &str) -> Result<(), SyntaxError> {
    let start = content.len() - file_body(content).len();
    let body = &content[start..];
    let tokens = tokenize(body).map_err(|offset| {
        error_at(
            content,
            start + offset,
            "cannot parse string into token stream",
        )
    })?;
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
        end: tokens.len(),
        end_offset: body.len(),
    };
    file(&mut parser).map_err(|failure| error_at(content, start + failure.offset, failure.message))
}

fn error_at(content: &str, offset: usize, message: &str) -> SyntaxError {
    let before = content.get(..offset).unwrap_or(content);
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |tail| tail.chars().count())
        + 1;
    SyntaxError {
        message: format!("{message} at line {line}, column {column}"),
    }
}

/// Strips byte order marks and a leading shebang line.
fn file_body(mut content: &str) -> &str {
    const BYTE_ORDER_MARK: &str = "\u{feff}";
    if let Some(rest) = content.strip_prefix(BYTE_ORDER_MARK) {
        content = rest;
    }
    if content.starts_with("#!") && !skip_whitespace(&content[2..]).starts_with('[') {
        content = content.find('\n').map_or("", |index| &content[index..]);
    }
    content.strip_prefix(BYTE_ORDER_MARK).unwrap_or(content)
}

fn skip_one_whitespace(s: &str) -> Option<&str> {
    let ch = s.chars().next()?;
    let is_space = match ch {
        ' ' | '\u{9}'..='\u{d}' => true,
        ch if ch.is_ascii() => false,
        ch => is_whitespace(ch),
    };
    is_space.then(|| &s[ch.len_utf8()..])
}

fn is_whitespace(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{200e}' || ch == '\u{200f}'
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delimiter {
    Parenthesis,
    Bracket,
    Brace,
}

#[derive(Clone, Copy)]
enum Kind<'a> {
    Ident { name: &'a str, raw: bool },
    Punct { ch: char, joint: bool },
    Literal { string: bool },
    Open { delimiter: Delimiter, close: usize },
    Close,
}

#[derive(Clone, Copy)]
struct Token<'a> {
    kind: Kind<'a>,
    offset: usize,
}

const ERROR_LITERAL: &str = "(/*ERROR*/)";

/// Splits `source` into a flat token list; groups record their closing index.
fn tokenize(source: &str) -> Result<Vec<Token<'_>>, usize> {
    let mut tokens = Vec::new();
    let mut open_groups: Vec<(Delimiter, usize)> = Vec::new();
    let mut input = source;
    loop {
        input = skip_whitespace(input);
        let offset = source.len() - input.len();
        if let Some((rest, comment, inner)) = doc_comment(input) {
            if has_bare_carriage_return(comment) {
                return Err(offset);
            }
            push_doc_attribute(&mut tokens, offset, inner);
            input = rest;
            continue;
        }
        let Some(&first) = input.as_bytes().first() else {
            return match open_groups.last() {
                None => Ok(tokens),
                Some(&(_, open)) => Err(tokens[open].offset),
            };
        };
        let open = match first {
            b'(' if !input.starts_with(ERROR_LITERAL) => Some(Delimiter::Parenthesis),
            b'[' => Some(Delimiter::Bracket),
            b'{' => Some(Delimiter::Brace),
            _ => None,
        };
        let close = match first {
            b')' => Some(Delimiter::Parenthesis),
            b']' => Some(Delimiter::Bracket),
            b'}' => Some(Delimiter::Brace),
            _ => None,
        };
        if let Some(delimiter) = open {
            open_groups.push((delimiter, tokens.len()));
            tokens.push(Token {
                kind: Kind::Open {
                    delimiter,
                    close: 0,
                },
                offset,
            });
            input = &input[1..];
        } else if let Some(delimiter) = close {
            match open_groups.pop() {
                Some((open_delimiter, open)) if open_delimiter == delimiter => {
                    let close_index = tokens.len();
                    if let Kind::Open { close, .. } = &mut tokens[open].kind {
                        *close = close_index;
                    }
                }
                _ => return Err(offset),
            }
            tokens.push(Token {
                kind: Kind::Close,
                offset,
            });
            input = &input[1..];
        } else {
            let (rest, kind) = leaf_token(input).ok_or(offset)?;
            tokens.push(Token { kind, offset });
            input = rest;
        }
    }
}

fn push_doc_attribute(tokens: &mut Vec<Token<'_>>, offset: usize, inner: bool) {
    let mut push = |kind| tokens.push(Token { kind, offset });
    push(Kind::Punct {
        ch: '#',
        joint: false,
    });
    if inner {
        push(Kind::Punct {
            ch: '!',
            joint: false,
        });
    }
    let open = tokens.len();
    tokens.push(Token {
        kind: Kind::Open {
            delimiter: Delimiter::Bracket,
            close: open + 4,
        },
        offset,
    });
    for kind in [
        Kind::Ident {
            name: "doc",
            raw: false,
        },
        Kind::Punct {
            ch: '=',
            joint: false,
        },
        Kind::Literal { string: true },
        Kind::Close,
    ] {
        tokens.push(Token { kind, offset });
    }
}

fn has_bare_carriage_return(comment: &str) -> bool {
    comment
        .match_indices('\r')
        .any(|(index, _)| !comment[index + 1..].starts_with('\n'))
}

fn skip_whitespace(mut s: &str) -> &str {
    loop {
        while let Some(rest) = skip_one_whitespace(s) {
            s = rest;
        }
        if s.starts_with("//")
            && (!s.starts_with("///") || s.starts_with("////"))
            && !s.starts_with("//!")
        {
            s = take_until_newline_or_eof(s).0;
        } else if s.starts_with("/**/") {
            s = &s[4..];
        } else if s.starts_with("/*")
            && (!s.starts_with("/**") || s.starts_with("/***"))
            && !s.starts_with("/*!")
        {
            match block_comment(s) {
                Some((rest, _)) => s = rest,
                None => return s,
            }
        } else {
            return s;
        }
    }
}

fn block_comment(input: &str) -> Option<(&str, &str)> {
    if !input.starts_with("/*") {
        return None;
    }
    let bytes = input.as_bytes();
    let mut depth = 0usize;
    let mut index = 0;
    while index < bytes.len() - 1 {
        if bytes[index] == b'/' && bytes[index + 1] == b'*' {
            depth += 1;
            index += 1;
        } else if bytes[index] == b'*' && bytes[index + 1] == b'/' {
            depth -= 1;
            if depth == 0 {
                return Some((&input[index + 2..], &input[..index + 2]));
            }
            index += 1;
        }
        index += 1;
    }
    None
}

fn take_until_newline_or_eof(input: &str) -> (&str, &str) {
    for (index, ch) in input.char_indices() {
        if ch == '\n' {
            return (&input[index..], &input[..index]);
        } else if ch == '\r' && input[index + 1..].starts_with('\n') {
            return (&input[index + 1..], &input[..index]);
        }
    }
    (&input[input.len()..], input)
}

fn doc_comment(input: &str) -> Option<(&str, &str, bool)> {
    if let Some(rest) = input.strip_prefix("//!") {
        let (rest, comment) = take_until_newline_or_eof(rest);
        Some((rest, comment, true))
    } else if input.starts_with("/*!") {
        let (rest, comment) = block_comment(input)?;
        Some((rest, comment.get(3..comment.len() - 2)?, true))
    } else if let Some(rest) = input.strip_prefix("///") {
        if rest.starts_with('/') {
            return None;
        }
        let (rest, comment) = take_until_newline_or_eof(rest);
        Some((rest, comment, false))
    } else if input.starts_with("/**") && !input[3..].starts_with('*') {
        let (rest, comment) = block_comment(input)?;
        Some((rest, comment.get(3..comment.len() - 2)?, false))
    } else {
        None
    }
}

fn leaf_token(input: &str) -> Option<(&str, Kind<'_>)> {
    if let Some((rest, string)) = literal(input) {
        Some((rest, Kind::Literal { string }))
    } else if let Some((rest, ch, joint)) = punct(input) {
        Some((rest, Kind::Punct { ch, joint }))
    } else if let Some((rest, name, raw)) = ident(input) {
        Some((rest, Kind::Ident { name, raw }))
    } else {
        input
            .strip_prefix(ERROR_LITERAL)
            .map(|rest| (rest, Kind::Literal { string: false }))
    }
}

const NON_IDENT_PREFIXES: [&str; 10] = [
    "r\"", "r#\"", "r##", "b\"", "b'", "br\"", "br#", "c\"", "cr\"", "cr#",
];

fn ident(input: &str) -> Option<(&str, &str, bool)> {
    if NON_IDENT_PREFIXES
        .iter()
        .any(|prefix| input.starts_with(prefix))
    {
        None
    } else {
        ident_any(input)
    }
}

fn ident_any(input: &str) -> Option<(&str, &str, bool)> {
    let raw = input.starts_with("r#");
    let (rest, name) = ident_not_raw(if raw { &input[2..] } else { input })?;
    if raw && matches!(name, "_" | "super" | "self" | "Self" | "crate") {
        return None;
    }
    Some((rest, name, raw))
}

fn ident_not_raw(input: &str) -> Option<(&str, &str)> {
    let mut chars = input.char_indices();
    if !chars.next().is_some_and(|(_, ch)| is_ident_start(ch)) {
        return None;
    }
    let end = chars
        .find(|&(_, ch)| !is_ident_continue(ch))
        .map_or(input.len(), |(index, _)| index);
    Some((&input[end..], &input[..end]))
}

fn punct(input: &str) -> Option<(&str, char, bool)> {
    let (rest, ch) = punct_char(input)?;
    if ch != '\'' {
        return Some((rest, ch, punct_char(rest).is_some()));
    }
    let (after_lifetime, _, _) = ident_any(rest)?;
    if after_lifetime.starts_with('\'')
        || (after_lifetime.starts_with('#') && !rest.starts_with("r#"))
    {
        None
    } else {
        Some((rest, '\'', true))
    }
}

fn punct_char(input: &str) -> Option<(&str, char)> {
    if input.starts_with("//") || input.starts_with("/*") {
        return None;
    }
    let first = input.chars().next()?;
    "~!@#$%^&*-=+|;:,<.>/?'"
        .contains(first)
        .then(|| (&input[first.len_utf8()..], first))
}

/// Returns the rest after a literal and whether it is a string literal.
fn literal(input: &str) -> Option<(&str, bool)> {
    if let Some(rest) = string(input) {
        return Some((rest, true));
    }
    let rest = byte_string(input)
        .or_else(|| c_string(input))
        .or_else(|| byte(input))
        .or_else(|| character(input))
        .or_else(|| float(input))
        .or_else(|| int(input))?;
    Some((rest, false))
}

fn literal_suffix(input: &str) -> &str {
    ident_not_raw(input).map_or(input, |(rest, _)| rest)
}

fn string(input: &str) -> Option<&str> {
    if let Some(rest) = input.strip_prefix('"') {
        cooked_string(rest)
    } else if let Some(rest) = input.strip_prefix('r') {
        raw_string(rest, |_| true)
    } else {
        None
    }
}

fn cooked_string(mut input: &str) -> Option<&str> {
    let mut chars = input.char_indices();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '"' => return Some(literal_suffix(&input[index + 1..])),
            '\r' => {
                if !matches!(chars.next(), Some((_, '\n'))) {
                    return None;
                }
            }
            '\\' => match chars.next() {
                Some((_, 'x')) => backslash_x_char(&mut chars)?,
                Some((_, 'n' | 'r' | 't' | '\\' | '\'' | '"' | '0')) => {}
                Some((_, 'u')) => {
                    backslash_u(&mut chars)?;
                }
                Some((newline, ch @ ('\n' | '\r'))) => {
                    input = trailing_backslash(&input[newline + 1..], ch as u8)?;
                    chars = input.char_indices();
                }
                _ => return None,
            },
            _ => {}
        }
    }
    None
}

fn raw_string(input: &str, allowed: fn(u8) -> bool) -> Option<&str> {
    let (input, delimiter) = delimiter_of_raw_string(input)?;
    let mut bytes = input.bytes().enumerate();
    while let Some((index, byte)) = bytes.next() {
        match byte {
            b'"' if input[index + 1..].starts_with(delimiter) => {
                return Some(literal_suffix(&input[index + 1 + delimiter.len()..]));
            }
            b'\r' => {
                if !matches!(bytes.next(), Some((_, b'\n'))) {
                    return None;
                }
            }
            byte if !allowed(byte) => return None,
            _ => {}
        }
    }
    None
}

fn delimiter_of_raw_string(input: &str) -> Option<(&str, &str)> {
    for (index, byte) in input.bytes().enumerate() {
        match byte {
            b'"' if index > 255 => return None,
            b'"' => return Some((&input[index + 1..], &input[..index])),
            b'#' => {}
            _ => return None,
        }
    }
    None
}

fn byte_string(input: &str) -> Option<&str> {
    if let Some(rest) = input.strip_prefix("b\"") {
        cooked_byte_string(rest)
    } else if let Some(rest) = input.strip_prefix("br") {
        raw_string(rest, |byte| byte.is_ascii())
    } else {
        None
    }
}

fn cooked_byte_string(mut input: &str) -> Option<&str> {
    let mut bytes = input.bytes().enumerate();
    while let Some((offset, byte)) = bytes.next() {
        match byte {
            b'"' => return Some(literal_suffix(&input[offset + 1..])),
            b'\r' => {
                if !matches!(bytes.next(), Some((_, b'\n'))) {
                    return None;
                }
            }
            b'\\' => match bytes.next() {
                Some((_, b'x')) => backslash_x_byte(&mut bytes)?,
                Some((_, b'n' | b'r' | b't' | b'\\' | b'0' | b'\'' | b'"')) => {}
                Some((newline, byte @ (b'\n' | b'\r'))) => {
                    input = trailing_backslash(&input[newline + 1..], byte)?;
                    bytes = input.bytes().enumerate();
                }
                _ => return None,
            },
            byte if byte.is_ascii() => {}
            _ => return None,
        }
    }
    None
}

fn c_string(input: &str) -> Option<&str> {
    if let Some(rest) = input.strip_prefix("c\"") {
        cooked_c_string(rest)
    } else if let Some(rest) = input.strip_prefix("cr") {
        raw_string(rest, |byte| byte != 0)
    } else {
        None
    }
}

fn cooked_c_string(mut input: &str) -> Option<&str> {
    let mut chars = input.char_indices();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '"' => return Some(literal_suffix(&input[index + 1..])),
            '\r' => {
                if !matches!(chars.next(), Some((_, '\n'))) {
                    return None;
                }
            }
            '\\' => match chars.next() {
                Some((_, 'x')) => backslash_x_nonzero(&mut chars)?,
                Some((_, 'n' | 'r' | 't' | '\\' | '\'' | '"')) => {}
                Some((_, 'u')) => {
                    if backslash_u(&mut chars)? == '\0' {
                        return None;
                    }
                }
                Some((newline, ch @ ('\n' | '\r'))) => {
                    input = trailing_backslash(&input[newline + 1..], ch as u8)?;
                    chars = input.char_indices();
                }
                _ => return None,
            },
            '\0' => return None,
            _ => {}
        }
    }
    None
}

fn byte(input: &str) -> Option<&str> {
    let input = input.strip_prefix("b'")?;
    let mut bytes = input.bytes().enumerate();
    let valid = match bytes.next().map(|(_, byte)| byte) {
        Some(b'\\') => match bytes.next().map(|(_, byte)| byte) {
            Some(b'x') => backslash_x_byte(&mut bytes).is_some(),
            Some(b'n' | b'r' | b't' | b'\\' | b'0' | b'\'' | b'"') => true,
            _ => false,
        },
        byte => byte.is_some(),
    };
    if !valid {
        return None;
    }
    let (offset, _) = bytes.next()?;
    if !input.is_char_boundary(offset) {
        return None;
    }
    Some(literal_suffix(input[offset..].strip_prefix('\'')?))
}

fn character(input: &str) -> Option<&str> {
    let input = input.strip_prefix('\'')?;
    let mut chars = input.char_indices();
    let valid = match chars.next().map(|(_, ch)| ch) {
        Some('\\') => match chars.next().map(|(_, ch)| ch) {
            Some('x') => backslash_x_char(&mut chars).is_some(),
            Some('u') => backslash_u(&mut chars).is_some(),
            Some('n' | 'r' | 't' | '\\' | '0' | '\'' | '"') => true,
            _ => false,
        },
        ch => ch.is_some(),
    };
    if !valid {
        return None;
    }
    let (index, _) = chars.next()?;
    Some(literal_suffix(input[index..].strip_prefix('\'')?))
}

fn backslash_x_char<I: Iterator<Item = (usize, char)>>(chars: &mut I) -> Option<()> {
    let high = chars.next()?.1;
    let low = chars.next()?.1;
    (matches!(high, '0'..='7') && low.is_ascii_hexdigit()).then_some(())
}

fn backslash_x_byte<I: Iterator<Item = (usize, u8)>>(bytes: &mut I) -> Option<()> {
    let high = bytes.next()?.1;
    let low = bytes.next()?.1;
    (high.is_ascii_hexdigit() && low.is_ascii_hexdigit()).then_some(())
}

fn backslash_x_nonzero<I: Iterator<Item = (usize, char)>>(chars: &mut I) -> Option<()> {
    let high = chars.next()?.1;
    let low = chars.next()?.1;
    (high.is_ascii_hexdigit() && low.is_ascii_hexdigit() && !(high == '0' && low == '0'))
        .then_some(())
}

fn backslash_u<I: Iterator<Item = (usize, char)>>(chars: &mut I) -> Option<char> {
    if chars.next()?.1 != '{' {
        return None;
    }
    let mut value = 0u32;
    let mut len = 0;
    for (_, ch) in chars {
        let digit = match ch {
            '_' if len > 0 => continue,
            '}' if len > 0 => return char::from_u32(value),
            ch => ch.to_digit(16)?,
        };
        if len == 6 {
            return None;
        }
        value = value * 0x10 + digit;
        len += 1;
    }
    None
}

fn trailing_backslash(input: &str, mut last: u8) -> Option<&str> {
    let mut whitespace = input.bytes().enumerate();
    loop {
        if last == b'\r' && whitespace.next().is_none_or(|(_, byte)| byte != b'\n') {
            return None;
        }
        match whitespace.next() {
            Some((_, byte @ (b' ' | b'\t' | b'\n' | b'\r'))) => last = byte,
            Some((offset, _)) => return Some(&input[offset..]),
            None => return None,
        }
    }
}

fn float(input: &str) -> Option<&str> {
    let mut rest = float_digits(input)?;
    if rest.chars().next().is_some_and(is_ident_start) {
        rest = ident_not_raw(rest)?.0;
    }
    word_break(rest)
}

fn float_digits(input: &str) -> Option<&str> {
    let mut chars = input.chars().peekable();
    if !chars.next().is_some_and(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let mut len = 1;
    let mut has_dot = false;
    let mut has_exp = false;
    while let Some(&ch) = chars.peek() {
        match ch {
            '0'..='9' | '_' => {
                chars.next();
                len += 1;
            }
            '.' => {
                if has_dot {
                    break;
                }
                chars.next();
                if chars
                    .peek()
                    .is_some_and(|&ch| ch == '.' || is_ident_start(ch))
                {
                    return None;
                }
                len += 1;
                has_dot = true;
            }
            'e' | 'E' => {
                chars.next();
                len += 1;
                has_exp = true;
                break;
            }
            _ => break,
        }
    }
    if !(has_dot || has_exp) {
        return None;
    }
    if has_exp {
        let token_before_exp = has_dot.then(|| &input[len - 1..]);
        let mut has_sign = false;
        let mut has_exp_value = false;
        while let Some(&ch) = chars.peek() {
            match ch {
                '+' | '-' => {
                    if has_exp_value {
                        break;
                    }
                    if has_sign {
                        return token_before_exp;
                    }
                    chars.next();
                    len += 1;
                    has_sign = true;
                }
                '0'..='9' => {
                    chars.next();
                    len += 1;
                    has_exp_value = true;
                }
                '_' => {
                    chars.next();
                    len += 1;
                }
                _ => break,
            }
        }
        if !has_exp_value {
            return token_before_exp;
        }
    }
    Some(&input[len..])
}

fn int(input: &str) -> Option<&str> {
    let mut rest = digits(input)?;
    if rest.chars().next().is_some_and(is_ident_start) {
        rest = ident_not_raw(rest)?.0;
    }
    word_break(rest)
}

fn digits(mut input: &str) -> Option<&str> {
    let mut base = 10;
    for (prefix, prefix_base) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(rest) = input.strip_prefix(prefix) {
            input = rest;
            base = prefix_base;
            break;
        }
    }
    let mut len = 0;
    let mut empty = true;
    for byte in input.bytes() {
        match byte {
            b'0'..=b'9' => {
                if u32::from(byte - b'0') >= base {
                    return None;
                }
            }
            b'a'..=b'f' | b'A'..=b'F' => {
                if u32::from(byte.to_ascii_lowercase() - b'a') + 10 >= base {
                    break;
                }
            }
            b'_' => {
                if empty && base == 10 {
                    return None;
                }
                len += 1;
                continue;
            }
            _ => break,
        }
        len += 1;
        empty = false;
    }
    (!empty).then(|| &input[len..])
}

fn word_break(input: &str) -> Option<&str> {
    match input.chars().next() {
        Some(ch) if is_ident_continue(ch) => None,
        _ => Some(input),
    }
}

/// Reserved words that are not accepted as plain identifiers.
const KEYWORDS: [&str; 52] = [
    "_", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "Self", "self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

struct Failure {
    offset: usize,
    message: &'static str,
}

type Parsed = Result<(), Failure>;

struct Parser<'t, 'a> {
    tokens: &'t [Token<'a>],
    position: usize,
    end: usize,
    end_offset: usize,
}

impl<'t, 'a> Parser<'t, 'a> {
    fn kind(&self, ahead: usize) -> Option<Kind<'a>> {
        let index = self.position + ahead;
        (index < self.end).then(|| self.tokens[index].kind)
    }

    fn is_empty(&self) -> bool {
        self.position >= self.end
    }

    fn fail<T>(&self, message: &'static str) -> Result<T, Failure> {
        let offset = if self.is_empty() {
            self.end_offset
        } else {
            self.tokens[self.position].offset
        };
        Err(Failure { offset, message })
    }

    fn peek_punct(&self, text: &str) -> bool {
        let last = text.len() - 1;
        for (ahead, expected) in text.chars().enumerate() {
            match self.kind(ahead) {
                Some(Kind::Punct { ch, joint }) if ch == expected && ch != '\'' => {
                    if ahead == last {
                        return true;
                    }
                    if !joint {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        false
    }

    fn eat_punct(&mut self, text: &str) -> bool {
        let found = self.peek_punct(text);
        if found {
            self.position += text.len();
        }
        found
    }

    fn expect_punct(&mut self, text: &str, message: &'static str) -> Parsed {
        if self.eat_punct(text) {
            Ok(())
        } else {
            self.fail(message)
        }
    }

    fn peek_keyword(&self, keyword: &str) -> bool {
        matches!(self.kind(0), Some(Kind::Ident { name, raw: false }) if name == keyword)
    }

    fn eat_keyword(&mut self, keyword: &str) -> bool {
        let found = self.peek_keyword(keyword);
        if found {
            self.position += 1;
        }
        found
    }

    fn peek_ident(&self, ahead: usize) -> bool {
        matches!(
            self.kind(ahead),
            Some(Kind::Ident { name, raw }) if raw || !KEYWORDS.contains(&name)
        )
    }

    fn expect_ident(&mut self) -> Parsed {
        if self.peek_ident(0) {
            self.position += 1;
            Ok(())
        } else {
            self.fail("expected identifier")
        }
    }

    fn eat_literal(&mut self, only_string: bool) -> bool {
        let found = matches!(
            self.kind(0),
            Some(Kind::Literal { string }) if string || !only_string
        );
        if found {
            self.position += 1;
        }
        found
    }

    fn peek_group(&self, delimiter: Delimiter) -> bool {
        matches!(self.kind(0), Some(Kind::Open { delimiter: actual, .. }) if actual == delimiter)
    }

    fn group(&mut self, delimiter: Delimiter, message: &'static str) -> Result<Self, Failure> {
        match self.kind(0) {
            Some(Kind::Open {
                delimiter: actual,
                close,
            }) if actual == delimiter => {
                let inner = Parser {
                    tokens: self.tokens,
                    position: self.position + 1,
                    end: close,
                    end_offset: self.tokens[close].offset,
                };
                self.position = close + 1;
                Ok(inner)
            }
            _ => self.fail(message),
        }
    }

    fn skip_group(&mut self) -> Parsed {
        match self.kind(0) {
            Some(Kind::Open { close, .. }) => {
                self.position = close + 1;
                Ok(())
            }
            _ => self.fail("expected delimiter"),
        }
    }

    fn expect_end(&self) -> Parsed {
        if self.is_empty() {
            Ok(())
        } else {
            self.fail("unexpected token")
        }
    }
}

fn file(p: &mut Parser<'_, '_>) -> Parsed {
    while p.peek_punct("#") && matches!(p.kind(1), Some(Kind::Punct { ch: '!', .. })) {
        p.position += 2;
        attribute_body(p)?;
    }
    while !p.is_empty() {
        item(p)?;
    }
    Ok(())
}

fn outer_attributes(p: &mut Parser<'_, '_>) -> Parsed {
    while p.eat_punct("#") {
        attribute_body(p)?;
    }
    Ok(())
}

/// Parses `[path]`, `[path(..)]` or `[path = literal]`.
fn attribute_body(p: &mut Parser<'_, '_>) -> Parsed {
    let mut meta = p.group(Delimiter::Bracket, "expected `[`")?;
    meta.expect_ident()?;
    while meta.eat_punct("::") {
        meta.expect_ident()?;
    }
    if matches!(meta.kind(0), Some(Kind::Open { .. })) {
        meta.skip_group()?;
    } else if meta.peek_punct("=") && !meta.peek_punct("==") && !meta.peek_punct("=>") {
        meta.position += 1;
        if !meta.eat_literal(false) {
            return meta.fail("expected literal");
        }
    }
    meta.expect_end()
}

fn visibility(p: &mut Parser<'_, '_>) -> Parsed {
    if p.eat_keyword("pub") && p.peek_group(Delimiter::Parenthesis) {
        return p.fail("restricted visibility is not emitted");
    }
    Ok(())
}

fn item(p: &mut Parser<'_, '_>) -> Parsed {
    outer_attributes(p)?;
    if p.peek_keyword("unsafe") || p.peek_keyword("extern") {
        return foreign_module(p);
    }
    visibility(p)?;
    if p.eat_keyword("const") {
        if !(p.peek_ident(0) || p.peek_keyword("_")) {
            return p.fail("expected identifier or `_`");
        }
        p.position += 1;
        p.expect_punct(":", "expected `:`")?;
        ty(p)?;
        p.expect_punct("=", "expected `=`")?;
        expression(p)?;
        p.expect_punct(";", "expected `;`")
    } else if p.eat_keyword("type") {
        p.expect_ident()?;
        p.expect_punct("=", "expected `=`")?;
        ty(p)?;
        p.expect_punct(";", "expected `;`")
    } else if p.eat_keyword("struct") {
        record(p)
    } else if p.peek_keyword("union") && p.peek_ident(1) {
        p.position += 1;
        record(p)
    } else {
        p.fail("expected an emitted item")
    }
}

fn record(p: &mut Parser<'_, '_>) -> Parsed {
    p.expect_ident()?;
    let mut fields = p.group(Delimiter::Brace, "expected `{`")?;
    while !fields.is_empty() {
        outer_attributes(&mut fields)?;
        visibility(&mut fields)?;
        fields.expect_ident()?;
        fields.expect_punct(":", "expected `:`")?;
        ty(&mut fields)?;
        if fields.is_empty() {
            break;
        }
        fields.expect_punct(",", "expected `,`")?;
    }
    Ok(())
}

fn foreign_module(p: &mut Parser<'_, '_>) -> Parsed {
    p.eat_keyword("unsafe");
    if !p.eat_keyword("extern") {
        return p.fail("expected `extern`");
    }
    p.eat_literal(true);
    let mut body = p.group(Delimiter::Brace, "expected `{`")?;
    while !body.is_empty() {
        foreign_item(&mut body)?;
    }
    Ok(())
}

fn foreign_item(p: &mut Parser<'_, '_>) -> Parsed {
    outer_attributes(p)?;
    visibility(p)?;
    if p.eat_keyword("fn") {
        p.expect_ident()?;
        let mut arguments = p.group(Delimiter::Parenthesis, "expected `(`")?;
        function_arguments(&mut arguments)?;
        return_type(p)?;
    } else if p.eat_keyword("static") {
        p.eat_keyword("mut");
        p.expect_ident()?;
        p.expect_punct(":", "expected `:`")?;
        ty(p)?;
    } else {
        return p.fail("expected `fn` or `static`");
    }
    p.expect_punct(";", "expected `;`")
}

fn function_arguments(p: &mut Parser<'_, '_>) -> Parsed {
    while !p.is_empty() {
        outer_attributes(p)?;
        if p.eat_punct("...") {
            if !p.is_empty() {
                p.expect_punct(",", "expected `,`")?;
            }
            break;
        }
        p.expect_ident()?;
        p.expect_punct(":", "expected `:`")?;
        ty(p)?;
        if p.is_empty() {
            break;
        }
        p.expect_punct(",", "expected `,`")?;
    }
    p.expect_end()
}

fn return_type(p: &mut Parser<'_, '_>) -> Parsed {
    if p.eat_punct("->") {
        ty(p)?;
    }
    Ok(())
}

fn ty(p: &mut Parser<'_, '_>) -> Parsed {
    if p.peek_group(Delimiter::Parenthesis) {
        p.group(Delimiter::Parenthesis, "expected `(`")?
            .expect_end()
    } else if p.eat_punct("*") {
        if !(p.eat_keyword("const") || p.eat_keyword("mut")) {
            return p.fail("expected `mut` or `const` keyword in raw pointer type");
        }
        ty(p)
    } else if p.eat_punct("&") {
        ty(p)
    } else if p.peek_group(Delimiter::Bracket) {
        let mut array = p.group(Delimiter::Bracket, "expected `[`")?;
        ty(&mut array)?;
        array.expect_punct(";", "expected `;`")?;
        expression(&mut array)?;
        array.expect_end()
    } else if p.peek_keyword("fn") || p.peek_keyword("unsafe") || p.peek_keyword("extern") {
        function_pointer(p)
    } else if p.peek_ident(0) {
        loop {
            p.expect_ident()?;
            if p.peek_punct("<") {
                generic_arguments(p)?;
            }
            if !p.eat_punct("::") {
                return Ok(());
            }
        }
    } else {
        p.fail("expected type")
    }
}

fn function_pointer(p: &mut Parser<'_, '_>) -> Parsed {
    p.eat_keyword("unsafe");
    if p.eat_keyword("extern") {
        p.eat_literal(true);
    }
    if !p.eat_keyword("fn") {
        return p.fail("expected `fn`");
    }
    let mut arguments = p.group(Delimiter::Parenthesis, "expected `(`")?;
    while !arguments.is_empty() {
        outer_attributes(&mut arguments)?;
        if arguments.eat_punct("...") {
            arguments.eat_punct(",");
            break;
        }
        ty(&mut arguments)?;
        if arguments.is_empty() {
            break;
        }
        arguments.expect_punct(",", "expected `,`")?;
    }
    arguments.expect_end()?;
    return_type(p)
}

fn generic_arguments(p: &mut Parser<'_, '_>) -> Parsed {
    p.expect_punct("<", "expected `<`")?;
    while !p.peek_punct(">") {
        ty(p)?;
        if p.peek_punct(">") {
            break;
        }
        p.expect_punct(",", "expected `,`")?;
    }
    p.expect_punct(">", "expected `>`")
}

/// Parses literals, unary minus, macro invocations and `as` casts.
fn expression(p: &mut Parser<'_, '_>) -> Parsed {
    while p.eat_punct("-") {}
    if !p.eat_literal(false) {
        p.expect_ident()?;
        while p.eat_punct("::") {
            p.expect_ident()?;
        }
        if !p.peek_punct("!") || p.peek_punct("!=") {
            return p.fail("expected literal or macro invocation");
        }
        p.position += 1;
        p.skip_group()?;
    }
    while p.eat_keyword("as") {
        ty(p)?;
    }
    Ok(())
}
