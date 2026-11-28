use std::io::Write;
use std::process::{Command, Output, Stdio};

fn bencat(args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bencat"))
        .args(args)
        .env_remove("NO_COLOR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    child.wait_with_output().unwrap()
}

fn stdout(output: &Output) -> &str {
    std::str::from_utf8(&output.stdout).unwrap()
}

#[test]
fn pretty_prints_like_jq() {
    let out = bencat(&[], b"d4:infod5:filesld6:lengthi12e4:pathl5:a.txteee4:name3:dir12:piece lengthi16384ee4:nonele3:numi-3e1:xdee");
    assert!(out.status.success());
    assert_eq!(
        stdout(&out),
        r#"{
  "info": {
    "files": [
      {
        "length": 12,
        "path": [
          "a.txt"
        ]
      }
    ],
    "name": "dir",
    "piece length": 16384
  },
  "none": [],
  "num": -3,
  "x": {}
}
"#
    );
}

#[test]
fn binary_strings_print_as_hex_cut_to_32_bytes_unless_full() {
    let mut input = b"d1:k2:\x00\x016:pieces40:".to_vec();
    input.extend((0..40u8).map(|b| b | 0x80));
    input.push(b'e');

    let short = bencat(&[], &input);
    assert_eq!(
        stdout(&short),
        "{\n  \"k\": <2 bytes 0001>,\n  \"pieces\": <40 bytes 8081 8283 8485 8687 8889 8a8b 8c8d 8e8f 9091 9293 9495 9697 9899 9a9b 9c9d 9e9f …>\n}\n"
    );

    let full = bencat(&["--full"], &input);
    assert!(
        stdout(&full).contains("9e9f a0a1 a2a3 a4a5 a6a7>"),
        "{}",
        stdout(&full)
    );
}

#[test]
fn text_escapes_like_json() {
    let out = bencat(&[], b"10:a\"b\\c\nd\te\r");
    assert_eq!(stdout(&out), "\"a\\\"b\\\\c\\nd\\te\\r\"\n");
}

#[test]
fn colors_only_when_asked_since_stdout_is_a_pipe() {
    assert_eq!(stdout(&bencat(&[], b"i1e")), "1\n");
    assert_eq!(stdout(&bencat(&["-C"], b"i1e")), "\x1b[39m1\x1b[0m\n");
    assert_eq!(stdout(&bencat(&["-C", "-M"], b"i1e")), "1\n");
}

#[test]
fn decode_errors_show_the_caret_report_and_fail() {
    let out = bencat(&[], b"d4:infod6:lengthi03eee");
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(
        std::str::from_utf8(&out.stderr).unwrap(),
        "bencat: <stdin>: integer has a leading zero at byte 17 in `info.length`\n\
         \n    d4:infod6:lengthi03eee\
         \n                     ^\n"
    );
}

#[test]
fn color_flag_paints_the_problem_and_carets_red() {
    let out = bencat(&["-C"], b"d4:infod6:lengthi03eee");
    assert_eq!(
        std::str::from_utf8(&out.stderr).unwrap(),
        "bencat: <stdin>: \x1b[1;31minteger has a leading zero\x1b[0m at byte 17 in `info.length`\n\
         \n    d4:infod6:lengthi03eee\
         \n                     \x1b[1;31m^\x1b[0m\n"
    );

    let no_snippet = bencat(&["-C"], b"");
    assert_eq!(
        std::str::from_utf8(&no_snippet.stderr).unwrap(),
        "bencat: <stdin>: \x1b[1;31munexpected end of input, expected a value (`i`, `l`, `d` or a string length)\x1b[0m at byte 0\n"
    );

    let wide = bencat(&["-C"], b"d1:b1:x1:a1:ye");
    let stderr = String::from_utf8(wide.stderr).unwrap();
    assert!(
        stderr.ends_with("\n           \x1b[1;31m^^^\x1b[0m\n"),
        "{stderr:?}"
    );
}

#[test]
fn keeps_going_after_a_bad_file_but_exits_nonzero() {
    let out = bencat(&["/nonexistent/x.torrent", "-"], b"i7e");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "7\n");
    assert!(std::str::from_utf8(&out.stderr)
        .unwrap()
        .starts_with("bencat: /nonexistent/x.torrent: "));
}

#[test]
fn unknown_option_is_a_usage_error() {
    let out = bencat(&["--bogus"], b"");
    assert_eq!(out.status.code(), Some(2));
    assert!(std::str::from_utf8(&out.stderr)
        .unwrap()
        .contains("Usage: bencat"));
}
