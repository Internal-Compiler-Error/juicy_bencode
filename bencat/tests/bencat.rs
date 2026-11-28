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

    let colored = "\x1b[39m1\x1b[0m\n";
    assert_eq!(stdout(&bencat(&["--color"], b"i1e")), colored);
    assert_eq!(stdout(&bencat(&["--color=always"], b"i1e")), colored);
    assert_eq!(stdout(&bencat(&["--color=never", "-C"], b"i1e")), colored);
    assert_eq!(stdout(&bencat(&["--color=always", "-M"], b"i1e")), "1\n");
    assert_eq!(stdout(&bencat(&["--color=auto"], b"i1e")), "1\n");
}

#[test]
fn color_flag_does_not_swallow_a_following_path() {
    let out = bencat(&["--color", ".x"], b"d1:xi1ee");
    assert_eq!(stdout(&out), "\x1b[39m1\x1b[0m\n", "{}", stderr(&out));
}

#[test]
fn short_flags_combine() {
    assert_eq!(stdout(&bencat(&["-rM", ".k"], b"d1:k2:hie")), "hi\n");
}

#[test]
fn after_double_dash_everything_is_a_file() {
    let out = bencat(&["--", ".info.name"], b"");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).starts_with("bencat: .info.name: "),
        "{}",
        stderr(&out)
    );

    let out = bencat(&[".k", "--", "-"], b"d1:ki7ee");
    assert_eq!(stdout(&out), "7\n", "{}", stderr(&out));
}

#[test]
fn typos_get_a_suggestion() {
    let out = bencat(&["--ful"], b"");
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("a similar argument exists: '--full'"),
        "{}",
        stderr(&out)
    );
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

const TORRENT: &[u8] = b"d8:announce3:url4:infod5:filesld6:lengthi12e4:pathl6:disc 15:a.txteed6:lengthi0e4:pathl5:emptyeee4:name5:album12:piece lengthi16384e6:pieces4:\xde\xad\xbe\xefe8:url-listlee";

fn stderr(output: &Output) -> &str {
    std::str::from_utf8(&output.stderr).unwrap()
}

#[test]
fn paths_select_like_jq() {
    let cases: &[(&str, &str)] = &[
        (".", "{\n  \"announce\": \"url\",\n"),
        (".info.name", "\"album\"\n"),
        (".info.\"piece length\"", "16384\n"),
        (".info.files[0].path", "[\n  \"disc 1\",\n  \"a.txt\"\n]\n"),
        (".info.files[-1].path[0]", "\"empty\"\n"),
        (".info.pieces", "<4 bytes dead beef>\n"),
        (".url-list", "[]\n"),
    ];
    for (path, expected) in cases {
        let out = bencat(&[path], TORRENT);
        assert!(out.status.success(), "{path}: {}", stderr(&out));
        assert!(
            stdout(&out).starts_with(expected),
            "{path}: {}",
            stdout(&out)
        );
    }
}

#[test]
fn raw_output_prints_strings_as_is() {
    assert_eq!(stdout(&bencat(&["-r", ".info.name"], TORRENT)), "album\n");
    assert_eq!(
        bencat(&["-r", ".info.pieces"], TORRENT).stdout,
        b"\xde\xad\xbe\xef"
    );
    assert_eq!(
        stdout(&bencat(&["-r", ".info.\"piece length\""], TORRENT)),
        "16384\n"
    );
    assert_eq!(stdout(&bencat(&["-r", "."], b"5:a\"b\nc")), "a\"b\nc\n");
}

#[test]
fn path_misses_explain_what_is_there() {
    let cases: &[(&str, &str)] = &[
        (".info.nme", "bencat: <stdin>: no key `nme` in `.info` (did you mean `.info.name`?)\n"),
        (
            ".info.xyzzy",
            "bencat: <stdin>: no key `xyzzy` in `.info` (its keys are: files, name, \"piece length\", pieces)\n",
        ),
        (".info.files[2]", "bencat: <stdin>: no [2] in `.info.files` (it has 2 items)\n"),
        (".url-list[0]", "bencat: <stdin>: no [0] in `.url-list` (it is empty)\n"),
        (
            ".info.name.x",
            "bencat: <stdin>: `.info.name` is a string, not a dict, so `.info.name.x` doesn't exist\n",
        ),
        (
            ".[0]",
            "bencat: <stdin>: `.` is a dict, not a list, so `.[0]` doesn't exist\n",
        ),
    ];
    for (path, expected) in cases {
        let out = bencat(&[path], TORRENT);
        assert_eq!(out.status.code(), Some(1), "{path}");
        assert!(out.stdout.is_empty(), "{path}");
        assert_eq!(stderr(&out), *expected, "{path}");
    }
}

#[test]
fn bad_path_syntax_points_at_the_problem() {
    let out = bencat(&[".info[0"], TORRENT);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        stderr(&out),
        "bencat: invalid path: expected `]`, the path ended\n\n    .info[0\n           ^\n"
    );
    let out = bencat(&[".info name"], TORRENT);
    assert!(
        stderr(&out).contains("quote keys with spaces"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn dot_slash_is_a_file_not_a_path() {
    let out = bencat(&["./no-such.torrent"], b"");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).starts_with("bencat: ./no-such.torrent: "),
        "{}",
        stderr(&out)
    );
}

#[test]
fn lenient_accepts_unsorted_keys_but_not_duplicates() {
    let handshake = b"d1:md6:ut_pexi1e11:ut_metadatai2ee1:pi31982ee";
    let strict = bencat(&[], handshake);
    assert_eq!(strict.status.code(), Some(1));
    assert!(stderr(&strict).contains("keys must be in ascending order"));

    let lenient = bencat(&["--lenient", ".m.ut_metadata"], handshake);
    assert_eq!(stdout(&lenient), "2\n");

    let duplicate = bencat(&["--lenient"], b"d1:bi1e1:ai2e1:bi3ee");
    assert!(stderr(&duplicate).contains("dict key \"b\" appears more than once"));
}

#[test]
fn unknown_option_is_a_usage_error() {
    let out = bencat(&["--bogus"], b"");
    assert_eq!(out.status.code(), Some(2));
    assert!(std::str::from_utf8(&out.stderr)
        .unwrap()
        .contains("Usage: bencat"));
}
