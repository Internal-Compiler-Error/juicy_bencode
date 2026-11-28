//! Errors from decoding bencode.

use std::fmt;

/// Why decoding failed. See [`DecodeError`] for where.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The input ended in the middle of a value.
    UnexpectedEof { expected: Expected },
    /// A byte that can't appear at this position.
    UnexpectedByte { found: u8, expected: Expected },
    /// `ie`: an integer with no digits.
    EmptyInteger,
    /// `i03e`: bencode integers may not have leading zeros.
    LeadingZero,
    /// `i-0e`: bencode has no negative zero.
    NegativeZero,
    /// The integer is valid bencode but doesn't fit in an `i64`.
    IntegerOverflow,
    /// A string's declared length doesn't fit in a `usize`.
    StringLengthOverflow,
    /// A string declares more bytes than the input has left.
    StringTooLong { declared: usize, available: usize },
    /// Dict keys must appear in ascending byte order; `key` came after `previous`.
    UnsortedKey { key: Vec<u8>, previous: Vec<u8> },
    /// The same key appears twice in one dict.
    DuplicateKey { key: Vec<u8> },
    /// Lists and dicts nest deeper than `limit` ([`crate::MAX_NESTING`]).
    NestingTooDeep { limit: usize },
    /// [`crate::decode`] parsed a whole value but `count` bytes follow it.
    TrailingBytes { count: usize },
    /// Raised by a nom combinator of yours wrapped around this crate's parsers.
    Nom(nom::error::ErrorKind),
}

/// What the parser was looking for when it hit an unexpected byte or the end of input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Expected {
    Value,
    Integer,
    ByteString,
    List,
    Dict,
    ListItemOrEnd,
    KeyOrEnd,
    Digit,
    DigitOrMinus,
    DigitOrEnd,
    DigitOrColon,
}

/// One step from the top-level value down to where the error happened.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PathSegment {
    Key(Vec<u8>),
    Index(usize),
}

/// A bencode decoding error: what went wrong ([`kind`](Self::kind)), at which byte
/// ([`offset`](Self::offset)), and inside which dict keys and list items ([`path`](Self::path)).
///
/// `{}` prints one line:
///
/// ```text
/// integer has a leading zero at byte 17 in `info.length`
/// ```
///
/// `{:#}` adds the surrounding input with a caret under the problem:
///
/// ```text
/// integer has a leading zero at byte 17 in `info.length`
///
///     d4:infod6:lengthi03eee
///                      ^
/// ```
///
/// The offset counts from the start of the slice passed to the function that returned the error.
#[derive(Clone, PartialEq, Eq)]
pub struct DecodeError(Box<Repr>);

#[derive(Clone, PartialEq, Eq)]
struct Repr {
    kind: ErrorKind,
    offset: usize,
    remaining: usize,
    span: usize,
    path: Vec<PathSegment>,
    window: Vec<u8>,
    window_start: usize,
    cut_right: bool,
}

impl DecodeError {
    pub fn kind(&self) -> &ErrorKind {
        &self.0.kind
    }

    /// Byte offset of the problem. For [`ErrorKind::UnexpectedEof`] this is the input length.
    pub fn offset(&self) -> usize {
        self.0.offset
    }

    /// Dict keys and list indices leading from the top-level value to the problem, outermost
    /// first. Empty when the problem is in the top-level value itself.
    pub fn path(&self) -> &[PathSegment] {
        &self.0.path
    }
}

/// An error before we know which input it belongs to, so it can't have an offset yet.
pub(crate) struct Fail {
    kind: ErrorKind,
    /// Bytes from the problem to the end of input. Every slice the parsers see is a suffix of the
    /// original, so this pins the position regardless of where parsing started.
    at: usize,
    span: usize,
    /// Innermost segment first, since segments are added while the error unwinds.
    path: Vec<PathSegment>,
    /// The input didn't start the way this parser needs, so a nom `alt` may try another.
    pub(crate) soft: bool,
}

impl Fail {
    pub(crate) fn new(kind: ErrorKind, rest: &[u8]) -> Fail {
        Fail {
            kind,
            at: rest.len(),
            span: 1,
            path: Vec::new(),
            soft: false,
        }
    }

    /// `expected` at the start of `rest`, which holds something else or nothing.
    pub(crate) fn unexpected(rest: &[u8], expected: Expected) -> Fail {
        let kind = match rest.first() {
            None => ErrorKind::UnexpectedEof { expected },
            Some(&found) => ErrorKind::UnexpectedByte { found, expected },
        };
        Fail::new(kind, rest)
    }

    pub(crate) fn span(mut self, span: usize) -> Fail {
        self.span = span;
        self
    }

    pub(crate) fn soft(mut self) -> Fail {
        self.soft = true;
        self
    }

    /// The error happened inside `segment`. Once inside a container the parse is committed.
    pub(crate) fn within(mut self, segment: PathSegment) -> Fail {
        self.path.push(segment);
        self.soft = false;
        self
    }

    pub(crate) fn resolve(mut self, input: &[u8]) -> DecodeError {
        const CONTEXT: usize = 24;
        let offset = input.len() - self.at;
        let window_start = offset.saturating_sub(CONTEXT);
        let window_end = input
            .len()
            .min(offset + self.span.clamp(1, CONTEXT) + CONTEXT);
        self.path.reverse();
        DecodeError(Box::new(Repr {
            kind: self.kind,
            offset,
            remaining: self.at,
            span: self.span,
            path: self.path,
            window: input[window_start..window_end].to_vec(),
            window_start,
            cut_right: window_end < input.len(),
        }))
    }
}

fn escaped(byte: u8) -> String {
    match byte {
        0x20..=0x7e => (byte as char).to_string(),
        _ => format!("\\x{byte:02x}"),
    }
}

fn describe_byte(byte: u8) -> String {
    let what = match byte {
        b'i' => " (start of an integer)",
        b'l' => " (start of a list)",
        b'd' => " (start of a dict)",
        b'e' => " (end marker)",
        b'0'..=b'9' => " (start of a string)",
        _ => "",
    };
    format!("`{}`{what}", escaped(byte))
}

struct Quoted<'a>(&'a [u8]);

impl fmt::Display for Quoted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        for &b in self.0 {
            match b {
                b'"' => f.write_str("\\\"")?,
                _ => f.write_str(&escaped(b))?,
            }
        }
        f.write_str("\"")
    }
}

struct PathDisplay<'a>(&'a [PathSegment]);

/// Paths longer than this show their first and last few segments, so a too-deep error stays
/// readable.
const PATH_ENDS_SHOWN: usize = 3;

impl fmt::Display for PathDisplay<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = self.0.len();
        // eliding a single segment would make the path longer, not shorter
        let hidden = if len > 2 * PATH_ENDS_SHOWN + 1 {
            len - 2 * PATH_ENDS_SHOWN
        } else {
            0
        };
        for (i, segment) in self.0.iter().enumerate() {
            if hidden > 0 && i == PATH_ENDS_SHOWN {
                write!(f, "…({hidden} more)…")?;
            }
            if hidden > 0 && (PATH_ENDS_SHOWN..len - PATH_ENDS_SHOWN).contains(&i) {
                continue;
            }
            let after_gap = hidden > 0 && i == len - PATH_ENDS_SHOWN;
            match segment {
                PathSegment::Index(n) => write!(f, "[{n}]")?,
                PathSegment::Key(key) => {
                    if i > 0 && !after_gap {
                        f.write_str(".")?;
                    }
                    let bare = !key.is_empty()
                        && key
                            .iter()
                            .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-');
                    if bare {
                        f.write_str(&String::from_utf8_lossy(key))?;
                    } else {
                        write!(f, "{}", Quoted(key))?;
                    }
                }
            }
        }
        Ok(())
    }
}

impl fmt::Display for Expected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Expected::Value => "a value (`i`, `l`, `d` or a string length)",
            Expected::Integer => "an integer (`i`)",
            Expected::ByteString => "a string length",
            Expected::List => "a list (`l`)",
            Expected::Dict => "a dict (`d`)",
            Expected::ListItemOrEnd => "a list item or `e`",
            Expected::KeyOrEnd => "a string key or `e`",
            Expected::Digit => "a digit",
            Expected::DigitOrMinus => "a digit or `-`",
            Expected::DigitOrEnd => "a digit or `e`",
            Expected::DigitOrColon => "a digit or `:`",
        })
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorKind::UnexpectedEof { expected } => {
                write!(f, "unexpected end of input, expected {expected}")
            }
            ErrorKind::UnexpectedByte { found, expected } => {
                write!(f, "expected {expected}, found {}", describe_byte(*found))
            }
            ErrorKind::EmptyInteger => f.write_str("integer has no digits"),
            ErrorKind::LeadingZero => f.write_str("integer has a leading zero"),
            ErrorKind::NegativeZero => f.write_str("negative zero is not a valid integer"),
            ErrorKind::IntegerOverflow => f.write_str("integer does not fit in an i64"),
            ErrorKind::StringLengthOverflow => f.write_str("string length does not fit in a usize"),
            ErrorKind::StringTooLong {
                declared,
                available,
            } => write!(
                f,
                "string declares {declared} bytes but only {available} remain"
            ),
            ErrorKind::UnsortedKey { key, previous } => write!(
                f,
                "dict key {} comes after {}, but keys must be in ascending order",
                Quoted(key),
                Quoted(previous)
            ),
            ErrorKind::DuplicateKey { key } => {
                write!(f, "dict key {} appears more than once", Quoted(key))
            }
            ErrorKind::NestingTooDeep { limit } => {
                write!(f, "lists and dicts nest deeper than {limit} levels")
            }
            ErrorKind::TrailingBytes { count } => {
                let s = if *count == 1 { "" } else { "s" };
                write!(f, "{count} unexpected byte{s} after the end of the value")
            }
            ErrorKind::Nom(kind) => write!(f, "nom parser {kind:?} failed"),
        }
    }
}

/// Like the derived Debug, but bytes print as `b'i'` and keys as `b"info"`, not as numbers.
impl fmt::Debug for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::BytesDebug;
        match self {
            ErrorKind::UnexpectedEof { expected } => f
                .debug_struct("UnexpectedEof")
                .field("expected", expected)
                .finish(),
            ErrorKind::UnexpectedByte { found, expected } => f
                .debug_struct("UnexpectedByte")
                .field("found", &format_args!("b'{}'", escaped(*found)))
                .field("expected", expected)
                .finish(),
            ErrorKind::EmptyInteger => f.write_str("EmptyInteger"),
            ErrorKind::LeadingZero => f.write_str("LeadingZero"),
            ErrorKind::NegativeZero => f.write_str("NegativeZero"),
            ErrorKind::IntegerOverflow => f.write_str("IntegerOverflow"),
            ErrorKind::StringLengthOverflow => f.write_str("StringLengthOverflow"),
            ErrorKind::StringTooLong {
                declared,
                available,
            } => f
                .debug_struct("StringTooLong")
                .field("declared", declared)
                .field("available", available)
                .finish(),
            ErrorKind::UnsortedKey { key, previous } => f
                .debug_struct("UnsortedKey")
                .field("key", &BytesDebug(key))
                .field("previous", &BytesDebug(previous))
                .finish(),
            ErrorKind::DuplicateKey { key } => f
                .debug_struct("DuplicateKey")
                .field("key", &BytesDebug(key))
                .finish(),
            ErrorKind::NestingTooDeep { limit } => f
                .debug_struct("NestingTooDeep")
                .field("limit", limit)
                .finish(),
            ErrorKind::TrailingBytes { count } => f
                .debug_struct("TrailingBytes")
                .field("count", count)
                .finish(),
            ErrorKind::Nom(kind) => f.debug_tuple("Nom").field(kind).finish(),
        }
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.0.kind, self.0.offset)?;
        if !self.0.path.is_empty() {
            write!(f, " in `{}`", PathDisplay(&self.0.path))?;
        }
        if !f.alternate() || self.0.window.is_empty() {
            return Ok(());
        }

        let mut line = String::new();
        if self.0.window_start > 0 {
            line.push('…');
        }
        let mut caret_col = line.chars().count();
        let mut caret_width = 0;
        let span_end = self.0.offset + self.0.span;
        for (i, &b) in self.0.window.iter().enumerate() {
            let pos = self.0.window_start + i;
            let text = escaped(b);
            let width = text.chars().count();
            if pos < self.0.offset {
                caret_col += width;
            } else if pos < span_end {
                caret_width += width;
            }
            line.push_str(&text);
        }
        if self.0.cut_right {
            line.push('…');
        }
        write!(
            f,
            "\n\n    {line}\n    {}{}",
            " ".repeat(caret_col),
            "^".repeat(caret_width.max(1))
        )
    }
}

impl fmt::Debug for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodeError")
            .field("kind", &self.0.kind)
            .field("offset", &self.0.offset)
            .field("path", &PathDisplay(&self.0.path).to_string())
            .finish()
    }
}

impl std::error::Error for DecodeError {}

impl<'a> nom::error::ParseError<&'a [u8]> for DecodeError {
    fn from_error_kind(input: &'a [u8], kind: nom::error::ErrorKind) -> Self {
        Fail::new(ErrorKind::Nom(kind), input).resolve(input)
    }

    fn append(_: &'a [u8], _: nom::error::ErrorKind, other: Self) -> Self {
        other
    }

    /// Keep whichever alternative got further into the input.
    fn or(self, other: Self) -> Self {
        if other.0.remaining <= self.0.remaining {
            other
        } else {
            self
        }
    }
}
