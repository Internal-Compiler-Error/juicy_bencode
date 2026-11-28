//! Agent driver for juicy_bencode: feed it bencode, it prints what each public parser makes of it.
//!
//!   bdecode [--as dict|list|str|num|any] [--owned] [--pretty] <bencode literal>
//!   bdecode [...] --file <path>      (e.g. a .torrent)
//!   bdecode [...] -                  (read stdin)
//!   bdecode --hostile                (built-in adversarial cases; exits 1 if any panics or parses)
//!
//! Exit codes: 0 parsed with no trailing bytes, 2 parse error, 3 parsed but bytes left over, 64 usage.

use juicy_bencode::*;
use std::io::Read;
use std::process::exit;

fn show_rest(rest: &[u8]) -> i32 {
    if rest.is_empty() {
        0
    } else {
        println!("trailing: {} bytes: {:?}", rest.len(), String::from_utf8_lossy(&rest[..rest.len().min(64)]));
        3
    }
}

fn run(kind: &str, owned: bool, pretty: bool, input: &[u8]) -> i32 {
    let fmt = |s: String, alt: String| if pretty { alt } else { s };
    macro_rules! report {
        ($res:expr, $fmt:expr) => {
            match $res {
                Ok((rest, v)) => {
                    println!("ok: {}", $fmt(v));
                    show_rest(rest)
                }
                Err(e) => {
                    println!("err: {:?}", e.map_input(|i: &[u8]| String::from_utf8_lossy(&i[..i.len().min(32)]).into_owned()));
                    2
                }
            }
        };
    }
    match kind {
        "dict" => report!(parse_bencode_dict(input), |d| {
            let v = BencodeItemView::Dictionary(d);
            if owned { let o = v.into_owned(); fmt(format!("{:?}", o), format!("{:#?}", o)) } else { fmt(format!("{:?}", v), format!("{:#?}", v)) }
        }),
        "list" => report!(parse_bencode_list(input), |l| {
            let v = BencodeItemView::List(l);
            if owned { let o = v.into_owned(); fmt(format!("{:?}", o), format!("{:#?}", o)) } else { fmt(format!("{:?}", v), format!("{:#?}", v)) }
        }),
        "str" => report!(parse_bencode_string(input), |s: &[u8]| format!("{:?}", String::from_utf8_lossy(s))),
        "num" => report!(parse_bencode_num(input), |n: &[u8]| String::from_utf8_lossy(n).into_owned()),
        // there's no public single-value entry point, so dispatch on the leading byte
        "any" => match input.first() {
            Some(b'd') => run("dict", owned, pretty, input),
            Some(b'l') => run("list", owned, pretty, input),
            Some(b'i') => run("num", owned, pretty, input),
            Some(b'0'..=b'9') => run("str", owned, pretty, input),
            _ => {
                println!("err: input does not start with d/l/i/digit");
                2
            }
        },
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
        ("unterminated dict", b"d1:a".to_vec()),
        ("leading zero int", b"li03ee".to_vec()),
        ("negative zero", b"li-0ee".to_vec()),
    ];
    let mut bad = 0;
    for (name, input) in cases {
        let r = std::panic::catch_unwind(|| {
            let d = parse_bencode_dict(&input).is_err();
            let l = parse_bencode_list(&input).is_err();
            match input[0] {
                b'd' => d,
                _ => l,
            }
        });
        match r {
            Ok(true) => println!("PASS  {name}: rejected"),
            Ok(false) => { println!("FAIL  {name}: accepted"); bad += 1 }
            Err(_) => { println!("FAIL  {name}: PANIC"); bad += 1 }
        }
    }
    if bad == 0 { 0 } else { 1 }
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let (mut kind, mut owned, mut pretty, mut input) = ("any".to_string(), false, false, None::<Vec<u8>>);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--as" => kind = args.next().unwrap_or_default(),
            "--owned" => owned = true,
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
        eprintln!("usage: bdecode [--as dict|list|str|num|any] [--owned] [--pretty] (<literal> | --file <path> | -) | --hostile");
        exit(64)
    };
    exit(run(&kind, owned, pretty, &input));
}
