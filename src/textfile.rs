//! The text of a file for the preview: which characters its bytes stand for is not written
//! anywhere, so it is taken from the bytes and the extension.

/// What DOS showed for the bytes from 0x80 on (code page 437): the frames and blocks of an NFO.
const DOS_HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

/// And for the control codes.
const DOS_LOW: &str = " ☺☻♥♦♣♠•◘○◙♂♀♪♫☼►◄↕‼¶§▬↨↑↓→←∟↔▲▼";

/// Windows-1252 from 0x80 to 0x9F; the rest is Latin-1.
const WINDOWS: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";

/// Texts with pictures made of DOS characters, 80 columns wide.
pub fn is_dos_art(ext: &str) -> bool {
    matches!(ext, "nfo" | "diz")
}

/// `bytes` may end in the middle of the file. UTF-8 and UTF-16 (with its mark) are told by the
/// bytes; else an NFO is DOS text and everything else Windows / Latin-1.
pub fn decode(bytes: &[u8], ext: &str) -> String {
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => {
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            match std::str::from_utf8(bytes) {
                Ok(t) => t.to_string(),
                // Only the last character is cut off.
                Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
                Err(_) if is_dos_art(ext) => dos(bytes),
                Err(_) => bytes.iter().map(|&b| if (0x80..0xA0).contains(&b) { WINDOWS.chars().nth(b as usize - 0x80).unwrap_or('·') } else { b as char }).collect(),
            }
        }
    };
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| unit([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

fn dos(bytes: &[u8]) -> String {
    // What follows the end mark (Ctrl-Z) is about the file: SAUCE.
    let end = bytes.iter().position(|b| *b == 0x1A).unwrap_or(bytes.len());
    let (low, high): (Vec<char>, Vec<char>) = (DOS_LOW.chars().collect(), DOS_HIGH.chars().collect());
    bytes[..end]
        .iter()
        .map(|&b| match b {
            b'\t' | b'\n' | b'\r' => b as char,
            0..=0x1F => low[b as usize],
            0x7F => '⌂',
            0x80.. => high[b as usize - 0x80],
            _ => b as char,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters() {
        assert_eq!((DOS_HIGH.chars().count(), DOS_LOW.chars().count(), WINDOWS.chars().count()), (128, 32, 32));
        // DOS frame and block, umlauts from Windows, UTF-8 as it is.
        assert_eq!(decode(b"\xC9\xCD\xBB \xDB\xB0\r\n\x01", "nfo"), "╔═╗ █░\n☺");
        assert_eq!(decode(b"Gr\xFC\xDFe \x80 \x84x\x93", "txt"), "Grüße € „x“");
        assert_eq!(decode("Grüße ╔".as_bytes(), "txt"), "Grüße ╔");
        assert_eq!(decode("Grüße ╔".as_bytes(), "nfo"), "Grüße ╔");
        assert_eq!(decode(b"\xEF\xBB\xBFa", "txt"), "a");
        assert_eq!(decode(b"\xFF\xFEa\0\xFC\0", "txt"), "aü");
        assert_eq!(decode(b"\xFE\xFF\0a", "txt"), "a");
        // Cut off in the middle of "ß".
        assert_eq!(decode(&"Maß".as_bytes()[..3], "txt"), "Ma");
        assert_eq!(decode(b"\xDB\x1ASAUCE00", "nfo"), "█");
        assert_eq!(decode(b"", "nfo"), "");
    }
}
