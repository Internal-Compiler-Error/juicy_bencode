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
