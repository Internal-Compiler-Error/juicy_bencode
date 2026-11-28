---
name: run-juicy-bencode
description: Build, test, and drive the juicy_bencode Rust library (nom-based bencode parser). Use when asked to run, build, test, try, smoke-test, or poke juicy_bencode — decode a bencode string or .torrent file, check how a parser change behaves on real input, or confirm hostile input errors instead of panicking.
---

juicy_bencode is a library crate with no binary. Drive it through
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

The suite has 29 unit tests in `src/lib.rs`. There are no doc-tests or
integration tests.

## Run (agent path): `bdecode`

```bash
.claude/skills/run-juicy-bencode/bdecode 'd3:bar4:spam3:fooi42ee'
# ok: Dictionary({b"bar": ByteString(b"spam"), b"foo": Integer(42)})
```

| Form | What it does |
|---|---|
| `bdecode '<literal>'` | Parses the literal. The parser is picked by the first byte: `d` dict, `l` list, `i` num, a digit string. |
| `bdecode --file path.torrent` | Parses a file. |
| `printf 'd1:k3:\x00\xffae' \| bdecode -` | Reads stdin. Use this for binary or non-UTF-8 bytes. |
| `--as dict\|list\|str\|num` | Forces one public parser, e.g. `parse_bencode_dict`. |
| `--owned` | Converts through `into_owned()` and prints `BencodeItem` instead of the borrowed view. |
| `--pretty` | Prints with `{:#?}`, one node per line. |
| `bdecode --hostile` | Runs built-in adversarial cases (i64 overflow, 200k-deep lists/dicts, a huge declared string length, leading zero, `-0`, unterminated input) under `catch_unwind`. Prints PASS/FAIL per case and exits 1 if any case panics or is accepted. |

Exit codes: `0` means parsed with no trailing bytes, `2` a parse error
(prints `err: <nom error>`), `3` parsed but bytes are left over (prints
`trailing: N bytes`), and `64` a usage error.

Example of the error and trailing-bytes output:

```bash
.claude/skills/run-juicy-bencode/bdecode 'd1:ai1eeJUNK'   # exit 3, trailing: 4 bytes: "JUNK"
.claude/skills/run-juicy-bencode/bdecode 'li03ee'         # exit 2, err: Error(Error { input: "i03ee", code: Tag })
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

## Gotchas

- **The README's TL;DR is wrong.** `parse_bencode_dict(text)?` does not
  give you a `BencodeItemView`. Every parser returns nom's
  `IResult<&[u8], T>`, i.e. `(remaining, value)`, and the dict parser's value
  is a raw `BTreeMap`, not wrapped in `BencodeItemView::Dictionary`. Callers
  must check that `remaining` is empty; otherwise trailing garbage is
  silently accepted (bdecode's exit 3).
- **There is no public "parse any value" entry point.** `bencode_value` is
  private, which is why bdecode dispatches on the first byte itself.
- **Nested errors lose their cause.** An i64 overflow deep inside a dict
  surfaces as `Error { input: "1:ai9999…", code: Tag }` at the *outer* key,
  not as `TooLarge`. `alt`/`many0` backtrack the recoverable `Err::Error`. Only
  the nesting cap uses `Err::Failure`, so it is the only error that keeps its
  position and its `TooLarge` code.
- **Nesting is capped at exactly `MAX_NESTING` (128) levels.** 129 fail
  with `Failure(... code: TooLarge)`. The list and dict parsers must match
  their `l`/`d` tag *before* `Nesting::enter`: `alt` probes for a list or
  dict at every value, including on the closing `e`, so taking a level before
  the tag matches makes the cap one short. `nesting_cap_is_exactly_max_nesting`
  guards this.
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
