//! Agent driver for juicy_bencode: feed it bencode, it prints what `decode` (default) or one of the
//! nom-style parsers (--as) makes of it, and on failure the `{:#}` error report plus its Debug.
//!
//!   bdecode [--as any|value|dict|list|str|num] [--owned] [--pretty] [--lenient] <bencode literal>
//!   bdecode [...] --file <path>      (e.g. a .torrent)
//!   bdecode [...] -                  (read stdin)
//!   bdecode --hostile                (built-in adversarial cases; exits 1 if any panics or parses)
//!
//! Exit codes: 0 parsed with no trailing bytes, 2 parse error, 3 bytes left over after the value, 64 usage.

use juicy_bencode::*;
use std::io::Read;
use std::process::exit;

fn show_value(v: BencodeItemView<'_>, owned: bool, pretty: bool) -> String {
    match (owned, pretty) {
        (true, true) => format!("{:#?}", v.into_owned()),
        (true, false) => format!("{:?}", v.into_owned()),
        (false, true) => format!("{v:#?}"),
        (false, false) => format!("{v:?}"),
    }
}

fn show_error(e: &DecodeError, nom_flavor: &str) -> i32 {
    println!("err{nom_flavor}: {e:#}");
    println!("debug: {e:?}");
    if matches!(e.kind(), ErrorKind::TrailingBytes { .. }) { 3 } else { 2 }
}

fn run(d: Decoder, kind: &str, owned: bool, pretty: bool, input: &[u8]) -> i32 {
    macro_rules! report {
        ($res:expr, $fmt:expr) => {
            match $res {
                Ok((rest, v)) => {
                    println!("ok: {}", $fmt(v));
                    if rest.is_empty() {
                        0
                    } else {
                        println!("trailing: {} bytes: {:?}", rest.len(), String::from_utf8_lossy(&rest[..rest.len().min(64)]));
                        3
                    }
                }
                Err(nom::Err::Error(e)) => show_error(&e, " (nom Error, alt may backtrack)"),
                Err(nom::Err::Failure(e)) => show_error(&e, " (nom Failure)"),
                Err(nom::Err::Incomplete(_)) => unreachable!("complete parsers"),
            }
        };
    }
    match kind {
        "any" => match d.decode(input) {
            Ok(v) => {
                println!("ok: {}", show_value(v, owned, pretty));
                0
            }
            Err(e) => show_error(&e, ""),
        },
        "value" => report!(d.parse_bencode_value(input), |v| show_value(v, owned, pretty)),
        "dict" => report!(d.parse_bencode_dict(input), |d| show_value(BencodeItemView::Dictionary(d), owned, pretty)),
        "list" => report!(d.parse_bencode_list(input), |l| show_value(BencodeItemView::List(l), owned, pretty)),
        "str" => report!(d.parse_bencode_string(input), |s: &[u8]| format!("{:?}", String::from_utf8_lossy(s))),
        "num" => report!(d.parse_bencode_num(input), |n: &[u8]| String::from_utf8_lossy(n).into_owned()),
        _ => {
            eprintln!("unknown --as {kind}");
            64
        }
    }
}

fn hostile() -> i32 {
    let deep_list = [vec![b'l'; 200_000], vec![b'e'; 200_000]].concat();
    let deep_dict: Vec<u8> = [b"d1:a".repeat(200_000), vec![b'e'; 200_000]].concat();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("int past i64 in dict", b"d1:ai99999999999999999999ee".to_vec()),
        ("int past i64 in list", b"li-99999999999999999999ee".to_vec()),
        ("200k nested lists", deep_list),
        ("200k nested dicts", deep_dict),
        ("string length past input", b"d1:a999999999:xe".to_vec()),
        ("string length past usize", b"99999999999999999999999:x".to_vec()),
        ("unterminated dict", b"d1:a".to_vec()),
        ("leading zero int", b"li03ee".to_vec()),
        ("negative zero", b"li-0ee".to_vec()),
        ("unsorted keys", b"d1:bi1e1:ai2ee".to_vec()),
        ("duplicate keys", b"d1:ai1e1:ai2ee".to_vec()),
        ("trailing bytes", b"i1ei2e".to_vec()),
    ];
    let mut bad = 0;
    for (name, input) in cases {
        match std::panic::catch_unwind(|| Decoder::new().decode(&input).map(|_| ())) {
            Ok(Err(e)) => println!("PASS  {name}: {e}"),
            Ok(Ok(())) => { println!("FAIL  {name}: accepted"); bad += 1 }
            Err(_) => { println!("FAIL  {name}: PANIC"); bad += 1 }
        }
    }
    if bad == 0 { 0 } else { 1 }
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let (mut kind, mut owned, mut pretty, mut input) = ("any".to_string(), false, false, None::<Vec<u8>>);
    let mut decoder = Decoder::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--as" => kind = args.next().unwrap_or_default(),
            "--owned" => owned = true,
            "--lenient" => decoder = decoder.allow_unsorted_keys(true),
            "--pretty" => pretty = true,
            "--hostile" => exit(hostile()),
            "--file" => input = Some(std::fs::read(args.next().expect("--file needs a path")).expect("read file")),
            "-" => {
                let mut buf = Vec::new();
                std::io::stdin().read_to_end(&mut buf).unwrap();
                input = Some(buf);
            }
            lit => input = Some(lit.as_bytes().to_vec()),
        }
    }
    let Some(input) = input else {
        eprintln!("usage: bdecode [--as any|value|dict|list|str|num] [--owned] [--pretty] [--lenient] (<literal> | --file <path> | -) | --hostile");
        exit(64)
    };
    exit(run(decoder, &kind, owned, pretty, &input));
}
