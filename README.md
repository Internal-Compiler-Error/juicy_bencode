# juicy_bencode
![](https://img.shields.io/docsrs/juicy_bencode) ![](https://img.shields.io/crates/v/juicy_bencode) ![](https://img.shields.io/crates/l/juicy_bencode)

A little parser for [bencode](https://www.bittorrent.org/beps/bep_0003.html#bencoding) using the Nom library. **Nom eats input 
byte by byte, and bencode is such juicy input!**

The crate provides `decode` for a whole blob, plus nom parsers for individual bencode items.

# TL; DR
You have a bencoded blob containing the torrent information for totally legal files, 

```rust
// pub enum BencodeItemView<'a> {
//     Integer(i64),
//     ByteString(&'a [u8]),
//     List(Vec<BencodeItemView<'a>>),
//     Dictionary(BTreeMap<&'a [u8], BencodeItemView<'a>>),
// }

use juicy_bencode::{decode, BencodeItemView};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // the library uses byte slices
    let text: &[u8] = &std::fs::read("totally-legal.torrent")?;
    // now you can do totally legal things with the info!
    let parsed_tree: BencodeItemView = decode(text)?;
    Ok(())
}
```

# Errors that tell you what went wrong
A `DecodeError` names the byte, the dict keys and list indices leading to it, and what was expected. `{}` prints one line, and `{:#}` also shows where:

```text
integer has a leading zero at byte 17 in `info.length`

    d4:infod6:lengthi03eee
                     ^
```

Match on `err.kind()`, which returns an `ErrorKind` such as `LeadingZero`, `UnsortedKey { key, previous }` or `UnexpectedEof { expected }`, to handle specific errors in code. Use `err.offset()` and `err.path()` to find where.

# `bencat`: pretty-print bencode from the shell
The crate ships a small `jq .`-style printer:

```sh
cargo install juicy_bencode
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

Byte strings that are UTF-8 text print as JSON strings. Anything else prints as hex, cut to 32 bytes unless you pass `--full`. Output is colored like jq when stdout is a terminal. Invalid input prints the caret report above to stderr and exits 1. On a terminal, the problem and its carets are bold red. Each stream decides for itself, so `bencat x.torrent > out.txt` still shows a red error. Use `-C` to force color on both and `-M` (or `NO_COLOR`) to turn it off.
