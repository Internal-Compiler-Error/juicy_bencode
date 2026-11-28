//! `bencat`: pretty-print bencode files, in the spirit of `jq .`

use juicy_bencode::{BencodeItemView, Decoder};
use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Read, Write};
use std::process::ExitCode;

const PATH_HELP: &str = "\
PATH picks out part of the value, like a jq path. It is the first argument
if that starts with `.` (but not `./` or `../`, which are files):
  .                    the whole value (the default)
  .info.name           dict keys; bare keys may contain letters, digits, _ and -
  .info.\"piece length\" quote other keys; \\\" \\\\ \\n \\t \\r \\xNN escape
  .announce-list[0]    list items, counting from 0; [-1] is the last

Reads standard input when no FILE is given, or when FILE is -.

Byte strings that are UTF-8 text print as JSON strings. Anything else prints
as hex, cut to the first 32 bytes unless --full is given.";

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum When {
    Auto,
    Always,
    Never,
}

/// Pretty-print bencoded files (such as .torrent files).
#[derive(clap::Parser)]
#[command(
    version,
    override_usage = "bencat [OPTIONS] [PATH] [FILE]...",
    after_help = PATH_HELP
)]
struct Args {
    /// An optional jq-style PATH, then the files to read
    #[arg(value_name = "PATH_OR_FILE")]
    args: Vec<String>,

    /// Files given after `--`, never read as a PATH
    #[arg(last = true, hide = true)]
    files_after_dashdash: Vec<String>,

    /// Print a selected string as-is: text with a newline, binary as the exact bytes
    #[arg(short, long = "raw-output")]
    raw: bool,

    /// Accept dicts whose keys are not in sorted order
    #[arg(long)]
    lenient: bool,

    /// Print binary strings in full instead of cutting them short
    #[arg(long)]
    full: bool,

    /// When to color output and error reports [default: auto, which also honors NO_COLOR]
    // require_equals, or `--color .info.name` would read the path as WHEN
    #[arg(
        long,
        value_name = "WHEN",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "always"
    )]
    color: Option<When>,

    /// Always color, the same as --color=always
    #[arg(short = 'C')]
    color_always: bool,

    /// Never color, the same as --color=never; wins over -C
    #[arg(short = 'M', long)]
    monochrome: bool,
}

const SHORT_BINARY: usize = 32;

struct Style {
    color: bool,
    full: bool,
}

impl Style {
    fn paint(&self, out: &mut impl Write, code: &str, text: &str) -> io::Result<()> {
        if self.color {
            write!(out, "\x1b[{code}m{text}\x1b[0m")
        } else {
            out.write_all(text.as_bytes())
        }
    }
}

// the same colors `jq` uses by default
const PUNCT: &str = "1;39";
const KEY: &str = "34;1";
const STRING: &str = "32";
const NUMBER: &str = "39";
const BINARY: &str = "35";
const NOTE: &str = "2";

/// Text unless it isn't UTF-8 or holds control characters other than tab and newlines, which in
/// practice means a hash or other binary blob.
fn as_text(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    let binary = text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'));
    (!binary).then_some(text)
}

fn json_string(text: &str) -> String {
    let mut s = String::with_capacity(text.len() + 2);
    s.push('"');
    for c in text.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            _ => s.push(c),
        }
    }
    s.push('"');
    s
}

fn write_bytes(out: &mut impl Write, style: &Style, bytes: &[u8], code: &str) -> io::Result<()> {
    if let Some(text) = as_text(bytes) {
        return style.paint(out, code, &json_string(text));
    }
    let shown = if style.full {
        bytes
    } else {
        &bytes[..bytes.len().min(SHORT_BINARY)]
    };
    let hex: Vec<String> = shown
        .chunks(2)
        .map(|pair| pair.iter().map(|b| format!("{b:02x}")).collect())
        .collect();
    let s = if bytes.len() == 1 { "" } else { "s" };
    style.paint(out, NOTE, &format!("<{} byte{s} ", bytes.len()))?;
    style.paint(out, BINARY, &hex.join(" "))?;
    if shown.len() < bytes.len() {
        style.paint(out, NOTE, " …")?;
    }
    style.paint(out, NOTE, ">")
}

fn indent(out: &mut impl Write, level: usize) -> io::Result<()> {
    write!(out, "{:width$}", "", width = level * 2)
}

fn write_item(
    out: &mut impl Write,
    style: &Style,
    item: &BencodeItemView<'_>,
    level: usize,
) -> io::Result<()> {
    match item {
        BencodeItemView::Integer(n) => style.paint(out, NUMBER, &n.to_string()),
        BencodeItemView::ByteString(bytes) => write_bytes(out, style, bytes, STRING),
        BencodeItemView::List(items) if items.is_empty() => style.paint(out, PUNCT, "[]"),
        BencodeItemView::List(items) => {
            style.paint(out, PUNCT, "[")?;
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    style.paint(out, PUNCT, ",")?;
                }
                writeln!(out)?;
                indent(out, level + 1)?;
                write_item(out, style, item, level + 1)?;
            }
            writeln!(out)?;
            indent(out, level)?;
            style.paint(out, PUNCT, "]")
        }
        BencodeItemView::Dictionary(dict) if dict.is_empty() => style.paint(out, PUNCT, "{}"),
        BencodeItemView::Dictionary(dict) => {
            style.paint(out, PUNCT, "{")?;
            for (i, (key, value)) in dict.iter().enumerate() {
                if i > 0 {
                    style.paint(out, PUNCT, ",")?;
                }
                writeln!(out)?;
                indent(out, level + 1)?;
                write_bytes(out, style, key, KEY)?;
                style.paint(out, PUNCT, ":")?;
                out.write_all(b" ")?;
                write_item(out, style, value, level + 1)?;
            }
            writeln!(out)?;
            indent(out, level)?;
            style.paint(out, PUNCT, "}")
        }
    }
}

const ERROR: &str = "1;31";

/// The library's `{:#}` report, with the problem and its carets in bold red. The report's
/// shape (message line first, caret line last) is pinned by the library's tests.
fn write_error(
    err: &mut impl Write,
    style: &Style,
    name: &str,
    e: &juicy_bencode::DecodeError,
) -> io::Result<()> {
    let report = format!("{e:#}");
    let mut lines = report.lines();
    let first = lines.next().unwrap_or_default();
    let kind = e.kind().to_string();
    let (problem, location) = first.split_at(kind.len().min(first.len()));
    write!(err, "bencat: {name}: ")?;
    style.paint(err, ERROR, problem)?;
    writeln!(err, "{location}")?;

    let rest: Vec<&str> = lines.collect();
    if let Some((carets, middle)) = rest.split_last() {
        for line in middle {
            writeln!(err, "{line}")?;
        }
        let marks = carets.trim_start();
        write!(err, "{}", &carets[..carets.len() - marks.len()])?;
        style.paint(err, ERROR, marks)?;
        writeln!(err)?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(Vec<u8>),
    Index(i64),
}

/// A path that doesn't parse: what's wrong, and at which character.
struct PathSyntaxError {
    message: String,
    column: usize,
}

fn is_bare(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

/// `.`, `.key`, `."quoted key"`, `[n]`, `[-n]`, and chains of them.
fn parse_path(path: &str) -> Result<Vec<Step>, PathSyntaxError> {
    let b = path.as_bytes();
    let fail = |at: usize, message: String| {
        Err(PathSyntaxError {
            message,
            column: path[..at].chars().count(),
        })
    };
    let found = |at: usize| match path[at..].chars().next() {
        Some(c) => format!("found `{c}`"),
        None => "the path ended".to_string(),
    };
    if b.first() != Some(&b'.') {
        return fail(0, "a path starts with `.`".to_string());
    }
    if path == "." {
        return Ok(Vec::new());
    }
    let mut steps = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'.' => {
                i += 1;
                match b.get(i) {
                    Some(b'[') => {}
                    Some(b'"') => {
                        let start = i;
                        let mut key = Vec::new();
                        i += 1;
                        loop {
                            match b.get(i) {
                                None => return fail(start, "this quoted key never ends".to_string()),
                                Some(b'"') => break,
                                Some(b'\\') => {
                                    let (byte, len) = match b.get(i + 1) {
                                        Some(b'"') => (b'"', 2),
                                        Some(b'\\') => (b'\\', 2),
                                        Some(b'n') => (b'\n', 2),
                                        Some(b't') => (b'\t', 2),
                                        Some(b'r') => (b'\r', 2),
                                        Some(b'x') => match path
                                            .get(i + 2..i + 4)
                                            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                                        {
                                            Some(byte) => (byte, 4),
                                            None => {
                                                return fail(
                                                    i,
                                                    "`\\x` needs two hex digits".to_string(),
                                                )
                                            }
                                        },
                                        _ => {
                                            return fail(
                                                i,
                                                "unknown escape; use \\\" \\\\ \\n \\t \\r or \\xNN"
                                                    .to_string(),
                                            )
                                        }
                                    };
                                    key.push(byte);
                                    i += len;
                                }
                                Some(&byte) => {
                                    key.push(byte);
                                    i += 1;
                                }
                            }
                        }
                        i += 1;
                        steps.push(Step::Key(key));
                    }
                    Some(&c) if is_bare(c) => {
                        let start = i;
                        while i < b.len() && is_bare(b[i]) {
                            i += 1;
                        }
                        steps.push(Step::Key(b[start..i].to_vec()));
                    }
                    _ => {
                        return fail(
                            i,
                            format!(
                                "expected a key after `.`, {}; quote keys with other characters",
                                found(i)
                            ),
                        )
                    }
                }
            }
            b'[' => {
                i += 1;
                let digits_start = i;
                if b.get(i) == Some(&b'-') {
                    i += 1;
                }
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                let digits = &path[digits_start..i];
                let Ok(index) = digits.parse() else {
                    let message = if digits.bytes().any(|b| b.is_ascii_digit()) {
                        "this list index is too large".to_string()
                    } else {
                        format!("expected a list index, {}", found(digits_start))
                    };
                    return fail(digits_start, message);
                };
                if b.get(i) != Some(&b']') {
                    return fail(i, format!("expected `]`, {}", found(i)));
                }
                i += 1;
                steps.push(Step::Index(index));
            }
            b' ' => {
                return fail(
                    i,
                    "expected `.` or `[`, found a space; quote keys with spaces, like .\"piece length\""
                        .to_string(),
                )
            }
            _ => return fail(i, format!("expected `.` or `[`, {}", found(i))),
        }
    }
    Ok(steps)
}

fn key_text(key: &[u8]) -> String {
    if !key.is_empty() && key.iter().all(|&b| is_bare(b)) {
        return String::from_utf8_lossy(key).into_owned();
    }
    let mut s = String::from("\"");
    for &b in key {
        match b {
            b'"' => s.push_str("\\\""),
            b'\\' => s.push_str("\\\\"),
            b'\n' => s.push_str("\\n"),
            b'\t' => s.push_str("\\t"),
            b'\r' => s.push_str("\\r"),
            0x20..=0x7e => s.push(b as char),
            _ => s.push_str(&format!("\\x{b:02x}")),
        }
    }
    s.push('"');
    s
}

/// The path in the syntax `parse_path` reads, so it can be pasted back.
fn path_text(steps: &[Step]) -> String {
    let text: String = steps
        .iter()
        .map(|step| match step {
            Step::Key(key) => format!(".{}", key_text(key)),
            Step::Index(i) => format!("[{i}]"),
        })
        .collect();
    if text.starts_with('.') {
        text
    } else {
        format!(".{text}")
    }
}

fn describe(item: &BencodeItemView<'_>) -> &'static str {
    match item {
        BencodeItemView::Integer(_) => "an integer",
        BencodeItemView::ByteString(_) => "a string",
        BencodeItemView::List(_) => "a list",
        BencodeItemView::Dictionary(_) => "a dict",
    }
}

fn edit_distance(a: &[u8], b: &[u8]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, &ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != cb))
                .min(row[j] + 1)
                .min(above + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// A path step that doesn't match the data. `problem` is the part painted red.
struct PathMiss {
    problem: String,
    hint: String,
}

fn missing_key_hint(
    here: &[Step],
    key: &[u8],
    dict: &BTreeMap<&[u8], BencodeItemView<'_>>,
) -> String {
    let close = dict
        .keys()
        .map(|k| (edit_distance(key, k), *k))
        .filter(|&(d, _)| d <= 2)
        .min();
    if let Some((_, k)) = close {
        let mut fixed = here.to_vec();
        fixed.push(Step::Key(k.to_vec()));
        return format!(" (did you mean `{}`?)", path_text(&fixed));
    }
    if dict.is_empty() {
        return " (it is empty)".to_string();
    }
    const SHOWN: usize = 12;
    let mut keys: Vec<String> = dict.keys().take(SHOWN).map(|k| key_text(k)).collect();
    if dict.len() > SHOWN {
        keys.push(format!("… {} more", dict.len() - SHOWN));
    }
    format!(" (its keys are: {})", keys.join(", "))
}

fn select<'v, 'a>(
    item: &'v BencodeItemView<'a>,
    steps: &[Step],
) -> Result<&'v BencodeItemView<'a>, PathMiss> {
    let mut current = item;
    for (n, step) in steps.iter().enumerate() {
        let here = &steps[..n];
        current = match (step, current) {
            (Step::Key(key), BencodeItemView::Dictionary(dict)) => {
                dict.get(key.as_slice()).ok_or_else(|| PathMiss {
                    problem: format!("no key `{}` in `{}`", key_text(key), path_text(here)),
                    hint: missing_key_hint(here, key, dict),
                })?
            }
            (Step::Index(i), BencodeItemView::List(items)) => {
                let len = items.len() as i64;
                let at = if *i < 0 { len + i } else { *i };
                usize::try_from(at)
                    .ok()
                    .and_then(|at| items.get(at))
                    .ok_or_else(|| PathMiss {
                        problem: format!("no [{i}] in `{}`", path_text(here)),
                        hint: match len {
                            0 => " (it is empty)".to_string(),
                            1 => " (it has 1 item)".to_string(),
                            _ => format!(" (it has {len} items)"),
                        },
                    })?
            }
            (step, other) => {
                let wanted = match step {
                    Step::Key(_) => "a dict",
                    Step::Index(_) => "a list",
                };
                return Err(PathMiss {
                    problem: format!("`{}` is {}, not {wanted}", path_text(here), describe(other)),
                    hint: format!(", so `{}` doesn't exist", path_text(&steps[..=n])),
                });
            }
        };
    }
    Ok(current)
}

/// An argument that is a path rather than a file: starts with `.`, but `./x` and `../x` are files.
fn looks_like_path(arg: &str) -> bool {
    arg.starts_with('.') && !arg.starts_with("./") && !arg.starts_with("../")
}

fn read(path: &str) -> io::Result<Vec<u8>> {
    if path == "-" {
        let mut buf = Vec::new();
        io::stdin().lock().read_to_end(&mut buf)?;
        Ok(buf)
    } else {
        std::fs::read(path)
    }
}

fn main() -> ExitCode {
    let args = <Args as clap::Parser>::parse();
    let mut positional = args.args.into_iter().peekable();
    let filter = positional.next_if(|arg| looks_like_path(arg));
    let mut paths: Vec<String> = positional.chain(args.files_after_dashdash).collect();
    if paths.is_empty() {
        paths.push("-".to_string());
    }
    let (full, raw, lenient) = (args.full, args.raw, args.lenient);
    let color = if args.monochrome {
        Some(false)
    } else if args.color_always {
        Some(true)
    } else {
        match args.color {
            Some(When::Always) => Some(true),
            Some(When::Never) => Some(false),
            Some(When::Auto) | None => None,
        }
    };

    let stdout = io::stdout();
    let no_color_env = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    // each stream decides for itself: `bencat x > out.txt` still gets red errors on screen
    let auto = |is_tty: bool| color.unwrap_or(is_tty && !no_color_env);
    let style = Style {
        color: auto(stdout.is_terminal()),
        full,
    };
    let err_style = Style {
        color: auto(io::stderr().is_terminal()),
        full,
    };

    let steps = match filter.as_deref().map(parse_path).transpose() {
        Ok(steps) => steps.unwrap_or_default(),
        Err(e) => {
            let filter = filter.unwrap_or_default();
            let mut err = io::stderr().lock();
            let _ = write!(err, "bencat: invalid path: ");
            let _ = err_style.paint(&mut err, ERROR, &e.message);
            let _ = write!(err, "\n\n    {filter}\n    {:width$}", "", width = e.column);
            let _ = err_style.paint(&mut err, ERROR, "^");
            let _ = writeln!(err);
            return ExitCode::from(2);
        }
    };
    let decoder = Decoder::new().allow_unsorted_keys(lenient);
    let mut out = io::BufWriter::new(stdout.lock());

    let mut failed = false;
    for path in &paths {
        let name = if path == "-" { "<stdin>" } else { path };
        let input = match read(path) {
            Ok(input) => input,
            Err(e) => {
                eprintln!("bencat: {name}: {e}");
                failed = true;
                continue;
            }
        };
        let item = match decoder.decode(&input) {
            Ok(item) => item,
            Err(e) => {
                let _ = out.flush();
                let _ = write_error(&mut io::stderr().lock(), &err_style, name, &e);
                failed = true;
                continue;
            }
        };
        let selected = match select(&item, &steps) {
            Ok(selected) => selected,
            Err(miss) => {
                let _ = out.flush();
                let mut err = io::stderr().lock();
                let _ = write!(err, "bencat: {name}: ");
                let _ = err_style.paint(&mut err, ERROR, &miss.problem);
                let _ = writeln!(err, "{}", miss.hint);
                failed = true;
                continue;
            }
        };
        let written = match selected {
            BencodeItemView::ByteString(bytes) if raw => match as_text(bytes) {
                Some(text) => writeln!(out, "{text}"),
                None => out.write_all(bytes),
            },
            _ => write_item(&mut out, &style, selected, 0).and_then(|()| writeln!(out)),
        };
        match written {
            Ok(()) => {}
            // `bencat big.torrent | head` closes the pipe early; that's not an error
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("bencat: writing output: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    match out.flush() {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => {
            eprintln!("bencat: writing output: {e}");
            ExitCode::FAILURE
        }
        _ if failed => ExitCode::FAILURE,
        _ => ExitCode::SUCCESS,
    }
}
