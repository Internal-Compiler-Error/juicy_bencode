//! `bencat`: pretty-print bencode files, in the spirit of `jq .`

use juicy_bencode::{decode, BencodeItemView};
use std::io::{self, IsTerminal, Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
Pretty-print bencoded files (such as .torrent files).

Usage: bencat [OPTIONS] [FILE]...

Reads standard input when no FILE is given, or when FILE is -.

Byte strings that are UTF-8 text print as JSON strings. Anything else prints
as hex, cut to the first 32 bytes unless --full is given.

Options:
  -C, --color        Always color the output
  -M, --monochrome   Never color the output (also set by NO_COLOR)
      --full         Print binary strings in full instead of cutting them short
  -h, --help         Print this help
  -V, --version      Print the version";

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
    let mut color = None;
    let mut full = false;
    let mut paths = Vec::new();
    let mut only_paths = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            _ if only_paths => paths.push(arg),
            "--" => only_paths = true,
            "-C" | "--color" => color = Some(true),
            "-M" | "--monochrome" => color = Some(false),
            "--full" => full = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("bencat {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ if arg.starts_with('-') && arg != "-" => {
                eprintln!("bencat: unknown option {arg}\n\n{USAGE}");
                return ExitCode::from(2);
            }
            _ => paths.push(arg),
        }
    }
    if paths.is_empty() {
        paths.push("-".to_string());
    }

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
        let item = match decode(&input) {
            Ok(item) => item,
            Err(e) => {
                let _ = out.flush();
                let _ = write_error(&mut io::stderr().lock(), &err_style, name, &e);
                failed = true;
                continue;
            }
        };
        let written = write_item(&mut out, &style, &item, 0).and_then(|()| writeln!(out));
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
