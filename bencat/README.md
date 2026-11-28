# bencat
A `jq`-style pretty-printer and query tool for bencode, such as `.torrent` files, built on [juicy_bencode](https://crates.io/crates/juicy_bencode).

```sh
cargo install bencat
bencat some.torrent           # or: curl … | bencat
```

```text
{
  "announce": "http://tracker.example/announce",
  "info": {
    "length": 12,
    "name": "hello.txt",
    "piece length": 16384,
    "pieces": <20 bytes 2259 6363 b3de 40b0 6f98 1fb8 5d82 312e 8c0e d511>
  }
}
```

Pick out part of the value with a jq-style path as the first argument. `-r` prints a string as-is:

```sh
bencat .info.name some.torrent              # "album"
bencat -r '.info.files[0].path[-1]' x.torrent
bencat '.info."piece length"' x.torrent
bencat --lenient captured-handshake.bin     # accept unsorted keys, as uTorrent sends
```

A path that doesn't match says what is there, e.g. ``no key `nme` in `.info` (did you mean `.info.name`?)``. Paths in messages use the same syntax, so you can paste them back. Bare keys may contain `-` (`.announce-list`), unlike in jq. A first argument starting with `./` or `../` is a file, not a path.

Byte strings that are UTF-8 text print as JSON strings. Anything else prints as hex, cut to 32 bytes unless you pass `--full`. Output is colored like jq when stdout is a terminal. Invalid input prints a report with a caret under the problem to stderr and exits 1. On a terminal, the problem and its carets are bold red. Each stream decides for itself, so `bencat x.torrent > out.txt` still shows a red error. Use `-C` (or `--color=always`) to force color on both and `-M` (`--color=never`, or `NO_COLOR`) to turn it off. Short flags combine, as in `-rC`.
