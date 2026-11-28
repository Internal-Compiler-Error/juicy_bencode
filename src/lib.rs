#![allow(unused)]
//! ![](https://img.shields.io/docsrs/juicy_bencode)
//! ![](https://img.shields.io/crates/v/juicy_bencode)
//! ![](https://img.shields.io/crates/l/juicy_bencode)
//!
//! A little parser for [bencode](https://www.bittorrent.org/beps/bep_0003.html#bencoding) using the
//! Nom library. **Nom eats input byte by byte, and bencode is such juicy input!**
//!
//! Bencode allows for 4 kinds of values:
//! 1. integers
//! 2. byte strings
//! 3. lists
//! 4. dictionaries
//!
//! Make a [`Decoder`] and call [`Decoder::decode`] for a whole blob, such as a `.torrent` file. The
//! `parse_bencode_*` methods are nom parsers for when bencode is one piece of a larger format.
//!
//! Errors are [`DecodeError`]s that name the offending byte, the dict keys and list indices
//! leading to it, and what was expected there. `{:#}` also shows the input around it:
//!
//! ```
//! use juicy_bencode::Decoder;
//!
//! let err = Decoder::new().decode(b"d4:infod6:lengthi03eee").unwrap_err();
//! assert_eq!(
//!     format!("{err:#}"),
//!     "integer has a leading zero at byte 17 in `info.length`\n\
//!      \n    d4:infod6:lengthi03eee\
//!      \n                     ^"
//! );
//! ```
//!
//! Decoding is strict by default: dict keys must be sorted and unique, integers have no leading
//! zeros or negative zero, and lists and dicts nest at most [`MAX_NESTING`] levels. Some real
//! clients send unsorted keys; [`Decoder::allow_unsorted_keys`] accepts those.
//!
//! For more information about bencode, you're encouraged to read the specification. It's less than
//! 200 words long!

mod error;

pub use error::{DecodeError, ErrorKind, Expected, PathSegment};

use error::Fail;
use nom::{Err, IResult};
use std::collections::BTreeMap;
use std::fmt;

/// How deep lists and dicts may nest. Parsing recurses per level, so without a cap a few
/// hundred kilobytes of `l`s would overflow the stack, which aborts the process.
pub const MAX_NESTING: usize = 128;

type Step<'a, T> = Result<(&'a [u8], T), Fail>;

/// Decodes bencode. [`Decoder::new`] (or `Default`) is strict and follows the specification to
/// the letter; the builder methods relax specific rules.
///
/// ```
/// use juicy_bencode::{BencodeItemView, Decoder, ErrorKind};
///
/// let strict = Decoder::new();
/// assert_eq!(strict.decode(b"i42e").unwrap(), BencodeItemView::Integer(42));
///
/// // `m` after `p`: the shape of a uTorrent extension handshake
/// let handshake = b"d1:pi6881e1:md6:ut_pexi1eee";
/// let err = strict.decode(handshake).unwrap_err();
/// assert!(matches!(err.kind(), ErrorKind::UnsortedKey { .. }));
/// assert!(Decoder::new().allow_unsorted_keys(true).decode(handshake).is_ok());
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Decoder {
    allow_unsorted_keys: bool,
}

impl Decoder {
    /// A strict decoder.
    pub const fn new() -> Decoder {
        Decoder {
            allow_unsorted_keys: false,
        }
    }

    /// Whether to accept dicts whose keys aren't in ascending byte order. The specification
    /// requires the order, but uTorrent / BitTorrent mainline peers break it in their extension
    /// handshakes. Duplicate keys are an error either way. Because dicts decode to a
    /// [`BTreeMap`], the original key order is not kept.
    pub const fn allow_unsorted_keys(self, allow: bool) -> Decoder {
        Decoder {
            allow_unsorted_keys: allow,
        }
    }

    /// Decode one complete bencode value. Unlike the `parse_bencode_*` methods, the whole input
    /// must be that value: bytes after it are an [`ErrorKind::TrailingBytes`] error.
    ///
    /// ```
    /// use juicy_bencode::{Decoder, ErrorKind};
    ///
    /// let err = Decoder::new().decode(b"d4:infod6:lengthi03eee").unwrap_err();
    /// assert_eq!(err.kind(), &ErrorKind::LeadingZero);
    /// assert_eq!(err.offset(), 17);
    /// assert_eq!(err.to_string(), "integer has a leading zero at byte 17 in `info.length`");
    /// ```
    pub fn decode<'a>(&self, input: &'a [u8]) -> Result<BencodeItemView<'a>, DecodeError> {
        let (rest, item) = self.value(input, 0).map_err(|fail| fail.resolve(input))?;
        if !rest.is_empty() {
            let count = rest.len();
            return Err(Fail::new(ErrorKind::TrailingBytes { count }, rest)
                .span(count)
                .resolve(input));
        }
        Ok(item)
    }

    /// Parse one bencode value of any kind from the front of `input`, returning it with the bytes
    /// after it.
    pub fn parse_bencode_value<'a>(
        &self,
        input: &'a [u8],
    ) -> IResult<&'a [u8], BencodeItemView<'a>, DecodeError> {
        nom_result(input, self.value(input, 0))
    }

    /// Parse out a bencode integer, conforming to bencode specification, leading 0s and negative 0
    /// are rejected. Since the bencode specification places no limit on the range of the
    /// integers, this gives out the digits (with any `-`) and leaves the conversion to the user.
    pub fn parse_bencode_num<'a>(
        &self,
        input: &'a [u8],
    ) -> IResult<&'a [u8], &'a [u8], DecodeError> {
        nom_result(input, integer(input))
    }

    /// Parse out a bencode string, note that bencode strings are not equivalent to Rust strings
    /// since bencode places no limit what encoding it uses, hence it's more appreciate to call
    /// them byte strings
    pub fn parse_bencode_string<'a>(
        &self,
        input: &'a [u8],
    ) -> IResult<&'a [u8], &'a [u8], DecodeError> {
        nom_result(input, byte_string(input))
    }

    /// Parse out bencode list, technically, bencode places not restriction on if the list items
    /// are homogeneous, meaning a list could contain both integers and strings.
    pub fn parse_bencode_list<'a>(
        &self,
        input: &'a [u8],
    ) -> IResult<&'a [u8], Vec<BencodeItemView<'a>>, DecodeError> {
        nom_result(input, self.list(input, 0))
    }

    /// Parse out a bencode dictionary. Keys must be unique, and in ascending byte order unless
    /// [`allow_unsorted_keys`](Self::allow_unsorted_keys) is set.
    pub fn parse_bencode_dict<'a>(
        &self,
        input: &'a [u8],
    ) -> IResult<&'a [u8], BTreeMap<&'a [u8], BencodeItemView<'a>>, DecodeError> {
        nom_result(input, self.dict(input, 0))
    }

    fn value<'a>(&self, input: &'a [u8], depth: usize) -> Step<'a, BencodeItemView<'a>> {
        match input.first() {
            Some(b'i') => {
                let (rest, digits) = integer(input)?;
                let int = std::str::from_utf8(digits)
                    .expect("integer() only accepts ASCII")
                    .parse()
                    .map_err(|_| {
                        Fail::new(ErrorKind::IntegerOverflow, &input[1..]).span(digits.len())
                    })?;
                Ok((rest, BencodeItemView::Integer(int)))
            }
            Some(b'0'..=b'9') => {
                byte_string(input).map(|(rest, s)| (rest, BencodeItemView::ByteString(s)))
            }
            Some(b'l') => self
                .list(input, depth)
                .map(|(rest, l)| (rest, BencodeItemView::List(l))),
            Some(b'd') => self
                .dict(input, depth)
                .map(|(rest, d)| (rest, BencodeItemView::Dictionary(d))),
            _ => Err(Fail::unexpected(input, Expected::Value).soft()),
        }
    }

    fn list<'a>(&self, input: &'a [u8], depth: usize) -> Step<'a, Vec<BencodeItemView<'a>>> {
        let Some(mut rest) = input.strip_prefix(b"l") else {
            return Err(Fail::unexpected(input, Expected::List).soft());
        };
        let depth = enter(input, depth)?;
        let mut items = Vec::new();
        loop {
            match rest.first() {
                Some(b'e') => return Ok((&rest[1..], items)),
                Some(&b) if starts_value(b) => {}
                _ => return Err(Fail::unexpected(rest, Expected::ListItemOrEnd)),
            }
            let (after, item) = self
                .value(rest, depth)
                .map_err(|fail| fail.within(PathSegment::Index(items.len())))?;
            items.push(item);
            rest = after;
        }
    }

    fn dict<'a>(
        &self,
        input: &'a [u8],
        depth: usize,
    ) -> Step<'a, BTreeMap<&'a [u8], BencodeItemView<'a>>> {
        let Some(mut rest) = input.strip_prefix(b"d") else {
            return Err(Fail::unexpected(input, Expected::Dict).soft());
        };
        let depth = enter(input, depth)?;
        let mut map = BTreeMap::new();
        let mut previous: Option<&[u8]> = None;
        loop {
            match rest.first() {
                Some(b'e') => return Ok((&rest[1..], map)),
                Some(b'0'..=b'9') => {}
                _ => return Err(Fail::unexpected(rest, Expected::KeyOrEnd)),
            }
            let (after_key, key) = byte_string(rest)?;
            let span = rest.len() - after_key.len();
            // with order unenforced, a repeat can be any earlier key, not just the previous one
            if map.contains_key(key) {
                let kind = ErrorKind::DuplicateKey { key: key.to_vec() };
                return Err(Fail::new(kind, rest).span(span));
            }
            if let Some(previous) = previous.filter(|p| !self.allow_unsorted_keys && key < *p) {
                let kind = ErrorKind::UnsortedKey {
                    key: key.to_vec(),
                    previous: previous.to_vec(),
                };
                return Err(Fail::new(kind, rest).span(span));
            }
            let (after_value, item) = self
                .value(after_key, depth)
                .map_err(|fail| fail.within(PathSegment::Key(key.to_vec())))?;
            map.insert(key, item);
            previous = Some(key);
            rest = after_value;
        }
    }
}

/// A parser that fails on the very first byte gives nom's `Err::Error`, so `alt` can try
/// something else; once it has committed to a value it gives `Err::Failure`.
fn nom_result<'a, T>(input: &'a [u8], step: Step<'a, T>) -> IResult<&'a [u8], T, DecodeError> {
    step.map_err(|fail| {
        let soft = fail.soft;
        let error = fail.resolve(input);
        if soft {
            Err::Error(error)
        } else {
            Err::Failure(error)
        }
    })
}

fn integer(input: &[u8]) -> Step<'_, &[u8]> {
    let Some(rest) = input.strip_prefix(b"i") else {
        return Err(Fail::unexpected(input, Expected::Integer).soft());
    };
    let negative = rest.first() == Some(&b'-');
    let digits = if negative { &rest[1..] } else { rest };
    let n = digits.iter().take_while(|b| b.is_ascii_digit()).count();
    if n == 0 {
        return Err(match digits.first() {
            Some(b'e') if !negative => Fail::new(ErrorKind::EmptyInteger, input).span(2),
            _ if negative => Fail::unexpected(digits, Expected::Digit),
            _ => Fail::unexpected(digits, Expected::DigitOrMinus),
        });
    }
    if digits[0] == b'0' && n > 1 {
        return Err(Fail::new(ErrorKind::LeadingZero, digits));
    }
    if digits[0] == b'0' && negative {
        return Err(Fail::new(ErrorKind::NegativeZero, rest).span(2));
    }
    let after = &digits[n..];
    if after.first() != Some(&b'e') {
        return Err(Fail::unexpected(after, Expected::DigitOrEnd));
    }
    Ok((&after[1..], &rest[..negative as usize + n]))
}

fn byte_string(input: &[u8]) -> Step<'_, &[u8]> {
    let n = input.iter().take_while(|b| b.is_ascii_digit()).count();
    if n == 0 {
        return Err(Fail::unexpected(input, Expected::ByteString).soft());
    }
    let len: usize = std::str::from_utf8(&input[..n])
        .expect("ASCII digits")
        .parse()
        .map_err(|_| Fail::new(ErrorKind::StringLengthOverflow, input).span(n))?;
    let after = &input[n..];
    if after.first() != Some(&b':') {
        return Err(Fail::unexpected(after, Expected::DigitOrColon));
    }
    let body = &after[1..];
    if body.len() < len {
        let kind = ErrorKind::StringTooLong {
            declared: len,
            available: body.len(),
        };
        return Err(Fail::new(kind, input).span(n));
    }
    Ok((&body[len..], &body[..len]))
}

fn enter(input: &[u8], depth: usize) -> Result<usize, Fail> {
    if depth >= MAX_NESTING {
        return Err(Fail::new(
            ErrorKind::NestingTooDeep { limit: MAX_NESTING },
            input,
        ));
    }
    Ok(depth + 1)
}

fn starts_value(byte: u8) -> bool {
    matches!(byte, b'i' | b'l' | b'd' | b'0'..=b'9')
}

/// Representation of bencode blobs as a tree. The lifetime is tied to the text in memory, achieving
/// *almost zero copy*. This is perhaps unsuitable for large bencode blobs since the entire blob may
/// not fit inside the memory.
///
/// See [`BencodeItem`] for an owned version of this tree.
#[derive(Ord, Clone, PartialOrd, Eq, PartialEq, Hash)]
pub enum BencodeItemView<'a> {
    // TODO: technically the specification doesn't say any limits on the integer size, need to switch
    // to an infinite size one
    /// Bencode integers are represented as i64 for now, technically this is not to specification
    /// since no range limit is specified in the bencode document.
    Integer(i64),

    /// Bencode strings are not guaranteed to be UTF-8, thus using a byte slice
    ByteString(&'a [u8]),

    /// Bencode lists, note lists may not be homogeneous
    List(Vec<BencodeItemView<'a>>),

    /// Bencode dictionary, note lists may not be homogeneous. Bencode dictionary by specification
    /// must be lexicographically sorted, BTree preserves ordering
    Dictionary(BTreeMap<&'a [u8], BencodeItemView<'a>>),
}

/// Owned version of [`BencodeItemView`], for when the parsed value must outlive the input
/// buffer. Obtained via [`BencodeItemView::into_owned`].
#[derive(Ord, Clone, PartialOrd, Eq, PartialEq, Hash)]
pub enum BencodeItem {
    /// Same as [`BencodeItemView::Integer`]
    Integer(i64),

    /// Byte string copied out of the input buffer
    ByteString(Vec<u8>),

    /// List of owned items
    List(Vec<BencodeItem>),

    /// Dictionary with owned keys and owned values
    Dictionary(BTreeMap<Vec<u8>, BencodeItem>),
}

impl<'a> BencodeItemView<'a> {
    /// Recursively copies all borrowed data, producing an owned [`BencodeItem`] that is
    /// independent of the input buffer's lifetime.
    pub fn into_owned(self) -> BencodeItem {
        match self {
            BencodeItemView::Integer(int) => BencodeItem::Integer(int),
            BencodeItemView::ByteString(bytes) => BencodeItem::ByteString(bytes.to_vec()),
            BencodeItemView::List(items) => {
                BencodeItem::List(items.into_iter().map(BencodeItemView::into_owned).collect())
            }
            BencodeItemView::Dictionary(dict) => BencodeItem::Dictionary(
                dict.into_iter()
                    .map(|(key, value)| (key.to_vec(), value.into_owned()))
                    .collect(),
            ),
        }
    }
}

impl<'a> From<BencodeItemView<'a>> for BencodeItem {
    fn from(view: BencodeItemView<'a>) -> Self {
        view.into_owned()
    }
}

// Formats a byte slice as b"..." using Rust escape sequences for non-printable/non-ASCII bytes.
pub(crate) struct BytesDebug<'a>(&'a [u8]);

impl fmt::Debug for BytesDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("b\"")?;
        for &b in self.0 {
            write!(f, "{}", std::ascii::escape_default(b))?;
        }
        f.write_str("\"")
    }
}

// Formats a BTreeMap whose keys are byte slices (or deref to one) using BytesDebug for keys.
struct DictDebug<'a, K, V>(&'a BTreeMap<K, V>);

impl<K: AsRef<[u8]>, V: fmt::Debug> fmt::Debug for DictDebug<'_, K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut m = f.debug_map();
        for (k, v) in self.0 {
            m.entry(&BytesDebug(k.as_ref()), v);
        }
        m.finish()
    }
}

impl fmt::Debug for BencodeItemView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BencodeItemView::Integer(i) => f.debug_tuple("Integer").field(i).finish(),
            BencodeItemView::ByteString(b) => {
                f.debug_tuple("ByteString").field(&BytesDebug(b)).finish()
            }
            BencodeItemView::List(l) => f.debug_tuple("List").field(l).finish(),
            BencodeItemView::Dictionary(d) => {
                f.debug_tuple("Dictionary").field(&DictDebug(d)).finish()
            }
        }
    }
}

impl fmt::Debug for BencodeItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BencodeItem::Integer(i) => f.debug_tuple("Integer").field(i).finish(),
            BencodeItem::ByteString(b) => {
                f.debug_tuple("ByteString").field(&BytesDebug(b)).finish()
            }
            BencodeItem::List(l) => f.debug_tuple("List").field(l).finish(),
            BencodeItem::Dictionary(d) => f.debug_tuple("Dictionary").field(&DictDebug(d)).finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    /// Input from the network must never panic or abort the parser.
    #[test]
    fn hostile_input_is_an_error() {
        assert!(super::Decoder::new()
            .parse_bencode_dict(b"d1:ai99999999999999999999ee")
            .is_err());
        assert!(super::Decoder::new()
            .parse_bencode_list(b"li-99999999999999999999ee")
            .is_err());
        let deep = [vec![b'l'; 200_000], vec![b'e'; 200_000]].concat();
        assert!(super::Decoder::new().parse_bencode_list(&deep).is_err());
        let ok = [vec![b'l'; 100], vec![b'e'; 100]].concat();
        assert!(
            super::Decoder::new().parse_bencode_list(&ok).is_ok(),
            "ordinary nesting is fine"
        );
        assert!(super::Decoder::new()
            .parse_bencode_dict(b"d1:ai9223372036854775807ee")
            .is_ok());
    }

    #[test]
    fn nesting_cap_is_exactly_max_nesting() {
        let lists = |n| [vec![b'l'; n], vec![b'e'; n]].concat();
        assert!(super::Decoder::new()
            .parse_bencode_list(&lists(super::MAX_NESTING))
            .is_ok());
        assert!(super::Decoder::new()
            .parse_bencode_list(&lists(super::MAX_NESTING + 1))
            .is_err());

        let dicts = |n| [b"d1:a".repeat(n - 1), b"de".to_vec(), vec![b'e'; n - 1]].concat();
        assert!(super::Decoder::new()
            .parse_bencode_dict(&dicts(super::MAX_NESTING))
            .is_ok());
        assert!(super::Decoder::new()
            .parse_bencode_dict(&dicts(super::MAX_NESTING + 1))
            .is_err());
    }

    use super::*;

    #[test]
    fn zero_is_valid_be_num() {
        let (_, parsed) = Decoder::new().parse_bencode_num(b"i0e").unwrap();
        assert_eq!(parsed, b"0");
    }

    #[test]
    fn positive_number_without_leading_zero_is_valid() {
        let (_, parsed) = Decoder::new().parse_bencode_num(b"i124223e").unwrap();
        assert_eq!(parsed, b"124223");
    }

    #[test]
    fn positive_number_with_leading_zero_is_rejected() {
        let res = Decoder::new().parse_bencode_num(b"i0001e");
        assert!(res.is_err());
    }

    #[test]
    fn negative_number_without_leading_zero_is_valid() {
        let (_, parsed) = Decoder::new().parse_bencode_num(b"i-121241e").unwrap();
        assert_eq!(parsed, b"-121241")
    }

    #[test]
    fn negative_zero_is_not_allowed() {
        let parsed = Decoder::new().parse_bencode_num(b"i-0e");
        assert!(parsed.is_err())
    }

    #[test]
    fn positive_number_with_zeroes_in_between_is_valid() {
        let (_, parsed) = Decoder::new().parse_bencode_num(b"i700454e").unwrap();
        assert_eq!(parsed, b"700454");
    }

    #[test]
    fn negative_number_with_zeroes_in_between_is_valid() {
        let (_, parsed) = Decoder::new().parse_bencode_num(b"i-6004e").unwrap();
        assert_eq!(parsed, b"-6004")
    }

    #[test]
    fn naked_numbers_are_not_bencode_numbers() {
        let parsed = Decoder::new().parse_bencode_num(b"8232");
        assert!(parsed.is_err())
    }

    #[test]
    fn negative_number_with_leading_zeroes_is_not_allowed() {
        let parsed = Decoder::new().parse_bencode_num(b"i-0001213e");
        assert!(parsed.is_err())
    }

    #[test]
    fn letters_are_not_be_numbers() {
        let parsed = Decoder::new().parse_bencode_num(b"iabcedfge");
        assert!(parsed.is_err());
    }

    #[test]
    fn naked_string_is_not_bencode_string() {
        let parsed = Decoder::new().parse_bencode_string(b"string!");
        assert!(parsed.is_err());
    }

    #[test]
    fn bencode_string_takes_exact_length() {
        let (_, parsed) = Decoder::new().parse_bencode_string(b"4:spam").unwrap();
        assert_eq!(parsed, b"spam");
    }

    #[test]
    fn strings_shorter_than_declaration_is_not_allowed() {
        let parsed = Decoder::new().parse_bencode_string(b"4:spa");
        assert!(parsed.is_err());
    }

    #[test]
    fn bencode_list_eats_all_inputs() {
        let (remaining, parsed) = Decoder::new().parse_bencode_list(b"l4:spami42ee").unwrap();

        let expected = vec![
            BencodeItemView::ByteString(b"spam"),
            BencodeItemView::Integer(42),
        ];
        assert_eq!(expected, parsed);
        assert_eq!(remaining, b"");
    }

    #[test]
    fn bencode_dict_eats_all_inputs() {
        let (remaining, parsed) = Decoder::new()
            .parse_bencode_dict(b"d3:bar4:spam3:fooi42ee")
            .unwrap();

        let mut expected = BTreeMap::new();
        expected.insert(b"bar".as_slice(), BencodeItemView::ByteString(b"spam"));
        expected.insert(b"foo".as_slice(), BencodeItemView::Integer(42));

        assert_eq!(expected, parsed);
        assert_eq!(remaining, b"");
    }

    #[test]
    fn integer_view_into_owned() {
        let view = BencodeItemView::Integer(42);
        assert_eq!(BencodeItem::Integer(42), view.into_owned());
    }

    #[test]
    fn byte_string_view_into_owned() {
        let view = BencodeItemView::ByteString(b"spam");
        assert_eq!(BencodeItem::ByteString(b"spam".to_vec()), view.into_owned());
    }

    #[test]
    fn parsed_list_views_into_owned() {
        // the list entry point yields Vec<BencodeItemView>, convert each element
        let (_, views) = Decoder::new().parse_bencode_list(b"l4:spami42ee").unwrap();
        let owned: Vec<BencodeItem> = views.into_iter().map(BencodeItemView::into_owned).collect();

        let expected = vec![
            BencodeItem::ByteString(b"spam".to_vec()),
            BencodeItem::Integer(42),
        ];
        assert_eq!(expected, owned);
    }

    #[test]
    fn parsed_dict_into_owned_via_from() {
        let (_, view) = Decoder::new()
            .parse_bencode_dict(b"d3:bar4:spam3:fooi42ee")
            .unwrap();
        // the dict entry point yields the raw BTreeMap, wrap it in the Dictionary view variant
        let owned: BencodeItem = BencodeItemView::Dictionary(view).into(); // exercises the From impl

        let mut expected = BTreeMap::new();
        expected.insert(b"bar".to_vec(), BencodeItem::ByteString(b"spam".to_vec()));
        expected.insert(b"foo".to_vec(), BencodeItem::Integer(42));
        assert_eq!(BencodeItem::Dictionary(expected), owned);
    }

    #[test]
    fn nested_structures_convert_recursively() {
        // list inside dict
        let (_, view) = Decoder::new()
            .parse_bencode_dict(b"d4:listl4:spam4:eggsee")
            .unwrap();
        let owned = BencodeItemView::Dictionary(view).into_owned();

        let mut expected = BTreeMap::new();
        expected.insert(
            b"list".to_vec(),
            BencodeItem::List(vec![
                BencodeItem::ByteString(b"spam".to_vec()),
                BencodeItem::ByteString(b"eggs".to_vec()),
            ]),
        );
        assert_eq!(BencodeItem::Dictionary(expected), owned);

        // dict inside list
        let (_, views) = Decoder::new().parse_bencode_list(b"ld3:fooi42eee").unwrap();
        let owned: Vec<BencodeItem> = views.into_iter().map(BencodeItemView::into_owned).collect();

        let mut inner = BTreeMap::new();
        inner.insert(b"foo".to_vec(), BencodeItem::Integer(42));
        assert_eq!(vec![BencodeItem::Dictionary(inner)], owned);
    }

    #[test]
    fn debug_ascii_byte_string() {
        let item = BencodeItemView::ByteString(b"spam");
        assert_eq!(format!("{:?}", item), r#"ByteString(b"spam")"#);
    }

    #[test]
    fn debug_binary_byte_string() {
        let item = BencodeItemView::ByteString(b"\xde\xad\xbe\xef");
        assert_eq!(format!("{:?}", item), r#"ByteString(b"\xde\xad\xbe\xef")"#);
    }

    #[test]
    fn debug_mixed_byte_string() {
        let item = BencodeItemView::ByteString(b"hello\x00world");
        assert_eq!(format!("{:?}", item), r#"ByteString(b"hello\x00world")"#);
    }

    #[test]
    fn debug_dict_keys_are_byte_strings() {
        let (_, parsed) = Decoder::new()
            .parse_bencode_dict(b"d3:bar4:spam3:fooi42ee")
            .unwrap();
        let s = format!("{:?}", BencodeItemView::Dictionary(parsed));
        assert!(
            s.contains(r#"b"bar""#),
            "dict key should appear as b\"bar\", got: {s}"
        );
        assert!(
            s.contains(r#"b"foo""#),
            "dict key should appear as b\"foo\", got: {s}"
        );
    }

    #[test]
    fn owned_item_outlives_input_buffer() {
        let owned = {
            let input = b"d3:fooi42ee".to_vec();
            let (_, dict) = Decoder::new().parse_bencode_dict(&input).unwrap();
            // parse_bencode_dict returns a raw BTreeMap; wrap it in the enum (free move)
            BencodeItemView::Dictionary(dict).into_owned()
        }; // input buffer dropped here; owned value must not reference it

        let mut expected = BTreeMap::new();
        expected.insert(b"foo".to_vec(), BencodeItem::Integer(42));
        assert_eq!(BencodeItem::Dictionary(expected), owned);
    }

    #[test]
    fn empty_list_is_valid() {
        let (remaining, parsed) = Decoder::new().parse_bencode_list(b"le").unwrap();
        assert!(remaining.is_empty());
        assert!(parsed.is_empty());
    }

    #[test]
    fn empty_dict_is_valid() {
        let (remaining, parsed) = Decoder::new().parse_bencode_dict(b"de").unwrap();
        assert!(remaining.is_empty());
        assert!(parsed.is_empty());
    }

    #[test]
    fn nested_empty_containers_are_valid() {
        let (remaining, parsed) = Decoder::new().parse_bencode_dict(b"d1:ale1:bdee").unwrap();
        assert!(remaining.is_empty());

        let mut expected = BTreeMap::new();
        expected.insert(&b"a"[..], BencodeItemView::List(vec![]));
        expected.insert(&b"b"[..], BencodeItemView::Dictionary(BTreeMap::new()));
        assert_eq!(expected, parsed);
    }

    fn key(k: &[u8]) -> PathSegment {
        PathSegment::Key(k.to_vec())
    }

    #[track_caller]
    fn fails(input: &[u8], kind: ErrorKind, offset: usize, path: &[PathSegment]) {
        let err = Decoder::new().decode(input).unwrap_err();
        assert_eq!(err.kind(), &kind, "kind for {:?}", BytesDebug(input));
        assert_eq!(err.offset(), offset, "offset for {:?}", BytesDebug(input));
        assert_eq!(err.path(), path, "path for {:?}", BytesDebug(input));
    }

    #[test]
    fn every_error_names_the_offending_byte_and_its_path() {
        use ErrorKind::*;
        use Expected::*;

        fails(b"", UnexpectedEof { expected: Value }, 0, &[]);
        fails(
            b"x",
            UnexpectedByte {
                found: b'x',
                expected: Value,
            },
            0,
            &[],
        );
        fails(b"ie", EmptyInteger, 0, &[]);
        fails(
            b"i-e",
            UnexpectedByte {
                found: b'e',
                expected: Digit,
            },
            2,
            &[],
        );
        fails(
            b"ix",
            UnexpectedByte {
                found: b'x',
                expected: DigitOrMinus,
            },
            1,
            &[],
        );
        fails(
            b"i12",
            UnexpectedEof {
                expected: DigitOrEnd,
            },
            3,
            &[],
        );
        fails(b"i03e", LeadingZero, 1, &[]);
        fails(b"i-03e", LeadingZero, 2, &[]);
        fails(b"i-0e", NegativeZero, 1, &[]);
        fails(b"i9223372036854775808e", IntegerOverflow, 1, &[]);
        fails(
            b"3x",
            UnexpectedByte {
                found: b'x',
                expected: DigitOrColon,
            },
            1,
            &[],
        );
        fails(b"99999999999999999999999:x", StringLengthOverflow, 0, &[]);
        fails(
            b"5:abc",
            StringTooLong {
                declared: 5,
                available: 3,
            },
            0,
            &[],
        );
        fails(
            b"li1ei2e",
            UnexpectedEof {
                expected: ListItemOrEnd,
            },
            7,
            &[],
        );
        fails(
            b"li1ex",
            UnexpectedByte {
                found: b'x',
                expected: ListItemOrEnd,
            },
            4,
            &[],
        );
        fails(
            b"di1e1:ae",
            UnexpectedByte {
                found: b'i',
                expected: KeyOrEnd,
            },
            1,
            &[],
        );
        fails(b"d1:a", UnexpectedEof { expected: Value }, 4, &[key(b"a")]);
        fails(
            b"d1:ae",
            UnexpectedByte {
                found: b'e',
                expected: Value,
            },
            4,
            &[key(b"a")],
        );
        fails(
            b"d1:b1:x1:a1:ye",
            UnsortedKey {
                key: b"a".to_vec(),
                previous: b"b".to_vec(),
            },
            7,
            &[],
        );
        fails(
            b"d1:a1:x1:a1:ye",
            DuplicateKey { key: b"a".to_vec() },
            7,
            &[],
        );
        fails(b"i1ei2e", TrailingBytes { count: 3 }, 3, &[]);
        fails(
            b"d4:infod6:lengthi03eee",
            LeadingZero,
            17,
            &[key(b"info"), key(b"length")],
        );
        fails(
            b"d13:announce-listll3:abcel3:defi-eeee",
            UnexpectedByte {
                found: b'e',
                expected: Digit,
            },
            33,
            &[
                key(b"announce-list"),
                PathSegment::Index(1),
                PathSegment::Index(1),
            ],
        );

        let deep = [vec![b'l'; MAX_NESTING + 1], vec![b'e'; MAX_NESTING + 1]].concat();
        let path = vec![PathSegment::Index(0); MAX_NESTING];
        fails(
            &deep,
            NestingTooDeep { limit: MAX_NESTING },
            MAX_NESTING,
            &path,
        );
    }

    #[test]
    fn display_is_one_line_and_alternate_shows_a_caret() {
        let err = Decoder::new()
            .decode(b"d4:infod12:piece lengthi03eee")
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            r#"integer has a leading zero at byte 24 in `info."piece length"`"#
        );
        assert_eq!(
            format!("{err:#}"),
            concat!(
                "integer has a leading zero at byte 24 in `info.\"piece length\"`\n",
                "\n",
                "    d4:infod12:piece lengthi03eee\n",
                "                            ^",
            )
        );
    }

    #[test]
    fn caret_lines_up_under_escaped_bytes_and_long_input_is_cut() {
        let err = Decoder::new().decode(b"d3:k\xff\x01i03ee").unwrap_err();
        assert_eq!(
            format!("{err:#}").lines().skip(2).collect::<Vec<_>>(),
            [r"    d3:k\xff\x01i03ee", r"                 ^"]
        );

        let long = [
            b"l".to_vec(),
            b"i1e".repeat(20),
            b"i03e".to_vec(),
            b"i1e".repeat(20),
            b"e".to_vec(),
        ]
        .concat();
        let report = format!("{:#}", Decoder::new().decode(&long).unwrap_err());
        let lines: Vec<_> = report.lines().skip(2).collect();
        assert!(
            lines[0].starts_with("    …") && lines[0].ends_with('…'),
            "{report}"
        );
        let caret = lines[1].find('^').unwrap();
        assert_eq!(lines[0].chars().nth(caret), Some('0'), "{report}");
    }

    #[test]
    fn long_paths_show_both_ends() {
        let dicts = |n| [b"d1:a".repeat(n), b"i03e".to_vec(), vec![b'e'; n]].concat();
        let msg = |n| Decoder::new().decode(&dicts(n)).unwrap_err().to_string();
        assert!(msg(7).ends_with("in `a.a.a.a.a.a.a`"), "{}", msg(7));
        assert!(msg(8).ends_with("in `a.a.a…(2 more)…a.a.a`"), "{}", msg(8));

        let deep = [vec![b'l'; MAX_NESTING + 1], vec![b'e'; MAX_NESTING + 1]].concat();
        let err = Decoder::new().decode(&deep).unwrap_err();
        assert!(
            err.to_string()
                .ends_with("in `[0][0][0]…(122 more)…[0][0][0]`"),
            "{err}"
        );
        assert_eq!(err.path().len(), MAX_NESTING);
    }

    #[test]
    fn debug_shows_bytes_and_path_as_text() {
        let err = Decoder::new()
            .decode(b"d4:infod1:b1:x1:a1:yee")
            .unwrap_err();
        assert_eq!(
            format!("{err:?}"),
            r#"DecodeError { kind: UnsortedKey { key: b"a", previous: b"b" }, offset: 14, path: "info" }"#
        );
    }

    #[test]
    fn decode_error_is_a_std_error() {
        let err: Box<dyn std::error::Error + Send + Sync + 'static> =
            Box::new(Decoder::new().decode(b"x").unwrap_err());
        assert!(err.to_string().starts_with("expected a value"));
    }

    /// The nom-style parsers give `Err::Error` when the input doesn't start their kind of value,
    /// so `alt` can move on, and `Err::Failure` once they've committed, so the real problem isn't
    /// buried under alternatives that never applied.
    #[test]
    fn nom_parsers_backtrack_only_before_committing() {
        use nom::{branch::alt, combinator::map, Parser};

        let decoder = Decoder::new();
        let mut dict_or_list = alt((
            map(
                |i| decoder.parse_bencode_dict(i),
                BencodeItemView::Dictionary,
            ),
            map(|i| decoder.parse_bencode_list(i), BencodeItemView::List),
        ));
        assert!(dict_or_list.parse(b"li1ee").is_ok());

        match dict_or_list.parse(b"d1:ai03ee") {
            Err(Err::Failure(e)) => assert_eq!(e.kind(), &ErrorKind::LeadingZero),
            other => panic!("expected a committed failure, got {other:?}"),
        }
        match Decoder::new().parse_bencode_list(b"d1:ai1ee") {
            Err(Err::Error(e)) => assert_eq!(
                e.kind(),
                &ErrorKind::UnexpectedByte {
                    found: b'd',
                    expected: Expected::List
                }
            ),
            other => panic!("expected a recoverable error, got {other:?}"),
        }
        match Decoder::new().parse_bencode_value(b"") {
            Err(Err::Error(e)) => assert_eq!(e.offset(), 0),
            other => panic!("expected a recoverable error, got {other:?}"),
        }
    }

    #[test]
    fn nom_parsers_leave_trailing_bytes_and_offsets_count_from_their_input() {
        let (rest, _) = Decoder::new().parse_bencode_value(b"i1ei2e").unwrap();
        assert_eq!(rest, b"i2e");

        let Err(Err::Failure(e)) = Decoder::new().parse_bencode_list(&b"i1eli03ee"[3..]) else {
            panic!()
        };
        assert_eq!((e.offset(), e.path()), (2, &[PathSegment::Index(0)][..]));
    }

    const LENIENT: Decoder = Decoder::new().allow_unsorted_keys(true);

    /// Shapes of extension handshakes captured from uTorrent / BitTorrent mainline peers, with
    /// binary values replaced: both the top level and `m` are unsorted.
    const UTORRENT_HANDSHAKES: [&[u8]; 2] = [
        b"d1:md6:ut_pexi1e11:ut_metadatai2ee1:pi31982ee",
        b"d1:ei0e4:ipv44:\x7f\x00\x00\x0112:complete_agoi150e1:md11:upload_onlyi3e11:lt_donthavei7e12:ut_holepunchi4e11:ut_metadatai2e6:ut_pexi1eee",
    ];

    #[test]
    fn strict_by_default() {
        assert_eq!(Decoder::default(), Decoder::new());
        for handshake in UTORRENT_HANDSHAKES {
            let err = Decoder::new().decode(handshake).unwrap_err();
            assert!(matches!(err.kind(), ErrorKind::UnsortedKey { .. }), "{err}");
        }
    }

    #[test]
    fn lenient_accepts_real_unsorted_handshakes() {
        for handshake in UTORRENT_HANDSHAKES {
            let BencodeItemView::Dictionary(top) = LENIENT.decode(handshake).unwrap() else {
                panic!()
            };
            let BencodeItemView::Dictionary(m) = &top[&b"m"[..]] else {
                panic!()
            };
            assert_eq!(m[&b"ut_metadata"[..]], BencodeItemView::Integer(2));
            assert_eq!(m[&b"ut_pex"[..]], BencodeItemView::Integer(1));
        }

        let (rest, dict) = LENIENT
            .parse_bencode_dict(b"d1:pi1e1:mdee<next message>")
            .unwrap();
        assert_eq!(rest, b"<next message>");
        assert_eq!(dict.len(), 2);
    }

    #[test]
    fn lenient_still_rejects_duplicates_even_when_not_adjacent() {
        let input = b"d1:bi1e1:ai2e1:bi3ee";
        fails_with(
            LENIENT,
            input,
            ErrorKind::DuplicateKey { key: b"b".to_vec() },
            13,
        );
        // strict trips over the order first
        fails_with(
            Decoder::new(),
            input,
            ErrorKind::UnsortedKey {
                key: b"a".to_vec(),
                previous: b"b".to_vec(),
            },
            7,
        );
        fails_with(
            LENIENT,
            b"d1:ai1e1:ai2ee",
            ErrorKind::DuplicateKey { key: b"a".to_vec() },
            7,
        );
    }

    #[test]
    fn lenient_relaxes_nothing_but_key_order() {
        fails_with(LENIENT, b"d1:bi03e1:ai1ee", ErrorKind::LeadingZero, 5);
        fails_with(LENIENT, b"d1:bi-0e1:ai1ee", ErrorKind::NegativeZero, 5);
        fails_with(
            LENIENT,
            b"d1:bi1e1:ai1eeX",
            ErrorKind::TrailingBytes { count: 1 },
            14,
        );
        let deep = [vec![b'l'; MAX_NESTING + 1], vec![b'e'; MAX_NESTING + 1]].concat();
        fails_with(
            LENIENT,
            &deep,
            ErrorKind::NestingTooDeep { limit: MAX_NESTING },
            MAX_NESTING,
        );
    }

    #[track_caller]
    fn fails_with(decoder: Decoder, input: &[u8], kind: ErrorKind, offset: usize) {
        let err = decoder.decode(input).unwrap_err();
        assert_eq!((err.kind(), err.offset()), (&kind, offset), "{err}");
    }
}
