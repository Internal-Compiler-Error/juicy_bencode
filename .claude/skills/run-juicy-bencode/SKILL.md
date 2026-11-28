---
name: run-juicy-bencode
description: Build, test, and drive the juicy_bencode Rust library (nom-based bencode parser) and its bencat pretty-printer CLI. Use when asked to run, build, test, try, smoke-test, or poke juicy_bencode or bencat — decode or pretty-print a bencode string or .torrent file, check how a parser or output change behaves on real input, or confirm hostile input errors instead of panicking.
---

juicy_bencode is a library crate plus one binary, `bencat` (`src/bin/bencat.rs`),
a `jq .`-style pretty-printer. Drive the library through
`.claude/skills/run-juicy-bencode/bdecode`, a wrapper around a small binary
crate (`driver/`) that path-depends on the working tree. It feeds bytes to
the public parsers and prints the `Debug` tree. Every edit to `src/lib.rs` is
picked up on the next call, because cargo rebuilds incrementally.

All paths are relative to the crate root (the directory with `Cargo.toml`).

## Prerequisites

You need a Rust toolchain with cargo. This skill was verified with
rustc/cargo 1.100 (Homebrew, macOS). There are no system libraries; the only
dependency is `nom 8`.

## Build and test

```bash
cargo build
cargo test
```

The suite has 38 unit tests in `src/lib.rs` and 2 doc-tests (`decode` and
the crate docs). `tests/bencat.rs` runs the built `bencat` binary (7 tests)
and pins its exact output.
`every_error_names_the_offending_byte_and_its_path` lists every `ErrorKind`
with its exact offset and path. Add a row there when you add a kind or change
where one points.

## Run (agent path): `bdecode`

```bash
.claude/skills/run-juicy-bencode/bdecode 'd3:bar4:spam3:fooi42ee'
# ok: Dictionary({b"bar": ByteString(b"spam"), b"foo": Integer(42)})
```

| Form | What it does |
|---|---|
| `bdecode '<literal>'` | Runs `decode`, which must consume the whole input. |
| `bdecode --file path.torrent` | Decodes a file. |
| `printf 'd1:k3:\x00\xffae' \| bdecode -` | Reads stdin. Use this for binary or non-UTF-8 bytes. |
| `--as value\|dict\|list\|str\|num` | Runs one nom-style `parse_bencode_*` parser instead. It leaves trailing bytes and labels each error as nom `Error` (can backtrack) or `Failure` (committed). |
| `--owned` | Converts through `into_owned()` and prints `BencodeItem` instead of the borrowed view. |
| `--pretty` | Prints with `{:#?}`, one node per line. |
| `bdecode --hostile` | Runs built-in adversarial cases through `decode` under `catch_unwind`: i64 overflow, 200k-deep lists/dicts, huge declared string lengths, leading zero, `-0`, unterminated input, unsorted and duplicate keys, trailing bytes. Prints PASS with the one-line error, or FAIL, per case, and exits 1 if any case panics or is accepted. |

Exit codes: `0` means parsed, `2` a parse error, `3` bytes left over after
the value, and `64` a usage error.

On failure it prints the `{:#}` report, then the `Debug` form. This is the
fastest way to see what a change to error reporting looks like:

```bash
.claude/skills/run-juicy-bencode/bdecode 'd4:infod6:lengthi03eee'
# err: integer has a leading zero at byte 17 in `info.length`
#
#     d4:infod6:lengthi03eee
#                      ^
# debug: DecodeError { kind: LeadingZero, offset: 17, path: "info.length" }
.claude/skills/run-juicy-bencode/bdecode 'i1ei2e'                     # exit 3, TrailingBytes { count: 3 }
.claude/skills/run-juicy-bencode/bdecode --as value 'i1ei2e'          # exit 3, ok: Integer(1), trailing: 3 bytes
```

To get a realistic `.torrent` without network access, write one with Python.
The `--file` form above was verified on exactly this:

```bash
python3 - /tmp/sample.torrent <<'EOF'
import sys,hashlib
def enc(x):
    if isinstance(x,int): return b"i%de"%x
    if isinstance(x,bytes): return b"%d:%s"%(len(x),x)
    if isinstance(x,str): return enc(x.encode())
    if isinstance(x,list): return b"l"+b"".join(map(enc,x))+b"e"
    if isinstance(x,dict): return b"d"+b"".join(enc(k)+enc(v) for k,v in sorted((k.encode(),v) for k,v in x.items()))+b"e"
t={"announce":"http://tracker.example/announce","info":{"name":"hello.txt","length":12,"piece length":16384,"pieces":hashlib.sha1(b"hello world\n").digest()}}
open(sys.argv[1],"wb").write(enc(t))
EOF
.claude/skills/run-juicy-bencode/bdecode --file /tmp/sample.torrent
```

If you add a new public function, add a `--as` arm for it in
`driver/src/main.rs`.

## Run: `bencat`

```bash
cargo run -q --bin bencat -- /tmp/sample.torrent        # or pipe: printf 'li1ee' | cargo run -q --bin bencat
cargo run -q --bin bencat -- -C /tmp/sample.torrent | cat -v   # see the ANSI color codes
cargo run -q --bin bencat -- --full /tmp/sample.torrent        # binary strings in full, not cut to 32 bytes
```

It takes any number of files, with `-` meaning stdin. If one file is
missing or invalid it reports it on stderr, carries on with the rest, and
exits 1. Unknown options exit 2.

- **Colour is decided separately for stdout (the value) and stderr (error
  reports)**, each by whether that stream is a terminal. Tests and `| cat -v`
  need `-C`, which forces both. An explicit `-C` overrides `NO_COLOR`, and
  `-M` overrides `-C`. To check the per-stream decision, give the command a
  real tty with `script`:
  `script -q /dev/null sh -c './target/debug/bencat /tmp/bad.torrent > /dev/null' | cat -v`
  should show `^[[1;31m` on the error.
- **Error colouring re-paints the library's `{:#}` report** (`write_error` in
  `src/bin/bencat.rs`). The first `kind().to_string().len()` bytes of the
  first line are the problem, and the last line holds the carets. If you change
  that layout in `src/error.rs`, update `write_error` too. The exact-output
  tests in both places will fail if you forget.
- **Text or hex is decided by UTF-8 validity plus "no control characters
  besides tab, CR, LF".** A short binary string can happen to be valid UTF-8
  (`\xde\xad` is U+07AD) and then prints as text. 20-byte hashes in practice
  print as hex.
- **`bencat` is strict because `decode` is.** A torrent with unsorted keys
  is refused with the caret report, not printed. When writing test input by
  hand, sort the dict keys and count the string lengths. Both bit me while
  writing `tests/bencat.rs`.
- **`bencat big | head` must stay quiet.** A closed pipe exits 0 with no
  message. Check with a file bigger than the 8 KiB output buffer.

## Gotchas

- **Internals are hand-written, not nom combinators.** Bencode is decided by
  its first byte, so `value`/`integer`/`byte_string`/`list`/`dict` in
  `src/lib.rs` return a private `Fail`, and the public functions convert it to
  `DecodeError`. A `Fail` records `at`, the bytes left to the end of input, not
  an offset. Every slice is a suffix of the original, so `resolve(input)`
  computes the offset at the outermost call. Don't slice off the end of
  `input` inside the parsers, or offsets go wrong.
- **Paths are built while the error unwinds.** `Fail::within` pushes the
  innermost segment first, and `resolve` reverses the order. `within` also clears
  `soft`: anything inside a container is a committed nom `Failure`. Only a
  wrong *first* byte at a public entry point gives a recoverable nom `Error`,
  so `alt((parse_bencode_dict, parse_bencode_list))` works without masking
  real errors.
- **`DecodeError::offset` is relative to the slice passed in.** Calling
  `parse_bencode_list(&buf[3..])` gives offsets from `buf[3]`.
- **Nesting is capped at exactly `MAX_NESTING` (128) levels.** Depth is
  passed down as a parameter. `list`/`dict` match their `l`/`d` byte
  *before* `enter`, or the cap ends up one short.
- **`decode` is strict by design.** Unsorted and duplicate dict keys are
  errors (`UnsortedKey`, `DuplicateKey`), as are bytes after the value.
- **`{}` must stay one line.** It goes into logs and error chains. The
  snippet and caret appear only with `{:#}`. The caret column counts `\xNN`
  escapes as 4 columns and `…` as 1. If you change the escaping, check it with
  a binary key (`printf 'd3:k\xff\x01i03ee' | bdecode -`).
- **The `juicy_bencode` entry at the crate root is a symlink to the crate
  itself** (untracked). Tools that follow symlinks (`find -L`, `fd -L`,
  `rg -L`) will loop; leave following off.
- **zsh doesn't word-split variables**, so `D="cargo run …"; $D args` fails
  with "no such file or directory". That is why `bdecode` is a script; call
  it by path.

## Troubleshooting

- `(eval): no such file or directory: cargo run -q --manifest-path …`: you
  put the command in a shell variable under zsh. Call `bdecode` directly.
- The first `bdecode` call takes a few seconds (~3 s here) because it
  compiles nom and the driver into `driver/target/`. After that, calls are
  instant.
