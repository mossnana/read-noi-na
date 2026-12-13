use anyhow::{Context, Result, bail};
use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_874};
use regex::{Captures, Regex};
use std::fs;
use std::io::{IsTerminal, Read, stdin};
use std::path::Path;

pub fn read(path: Option<&Path>) -> Result<String> {
    let mut bytes = Vec::new();
    match path.filter(|p| *p != Path::new("-")) {
        Some(path) => {
            bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        }
        None => {
            if stdin().is_terminal() {
                bail!("give a text file, or pipe text in: pbpaste | read-noi-na");
            }
            stdin().read_to_end(&mut bytes)?;
        }
    }
    let text = decode(&bytes)?.replace("\r\n", "\n").replace('\r', "\n");
    let markdown = path.and_then(Path::extension).is_some_and(|extension| {
        ["md", "markdown"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    });
    let text = if markdown {
        strip_markdown(&text)
    } else {
        text
    };
    if !text.chars().any(char::is_alphanumeric) {
        bail!("there is no readable text in the input");
    }
    Ok(text)
}

fn decode(bytes: &[u8]) -> Result<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        return Ok(UTF_16LE.decode_without_bom_handling(rest).0.into_owned());
    }
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        return Ok(UTF_16BE.decode_without_bom_handling(rest).0.into_owned());
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_string());
    }
    let (text, _, broken) = WINDOWS_874.decode(bytes);
    if broken || bytes.contains(&0) {
        bail!("the input is not UTF-8, UTF-16 or Windows-874 text");
    }
    Ok(text.into_owned())
}

fn strip_markdown(text: &str) -> String {
    let fence = Regex::new(r"(?ms)^\s*(?:```|~~~).*?^\s*(?:```|~~~)\s*$").unwrap();
    let image = Regex::new(r"!\[([^\]]*)\]\([^)]*\)").unwrap();
    let link = Regex::new(r"\[([^\]]+)\]\([^)]*\)").unwrap();
    let html = Regex::new(r"</?[A-Za-z][^>]*>|<!--(?s:.*?)-->").unwrap();
    let rule = Regex::new(r"(?m)^\s*(?:[-*_]\s*){3,}$|^\s*\|?[\s:|-]*-{3}[\s:|-]*$").unwrap();
    let prefix =
        Regex::new(r"(?m)^[ \t]*(?:#{1,6}[ \t]+|>[ \t]?|[-*+][ \t]+(?:\[[ xX]\][ \t]+)?)+")
            .unwrap();
    let marks = Regex::new(r"\*{1,3}|~~|`+|__").unwrap();
    let text = fence.replace_all(text, "");
    let text = image.replace_all(&text, |found: &Captures| found[1].to_string());
    let text = link.replace_all(&text, |found: &Captures| found[1].to_string());
    let text = html.replace_all(&text, "");
    let text = rule.replace_all(&text, "");
    let text = prefix.replace_all(&text, "");
    marks.replace_all(&text, "").replace('|', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "ภาษาไทย น้ำ";

    #[test]
    fn decodes_every_supported_encoding() {
        let wide = |big: bool| -> Vec<u8> {
            let mark = if big { [0xfe, 0xff] } else { [0xff, 0xfe] };
            let units = TEXT.encode_utf16().flat_map(|unit| {
                if big {
                    unit.to_be_bytes()
                } else {
                    unit.to_le_bytes()
                }
            });
            mark.into_iter().chain(units).collect()
        };
        assert_eq!(decode(TEXT.as_bytes()).unwrap(), TEXT);
        assert_eq!(decode(format!("\u{feff}{TEXT}").as_bytes()).unwrap(), TEXT);
        assert_eq!(decode(&wide(false)).unwrap(), TEXT);
        assert_eq!(decode(&wide(true)).unwrap(), TEXT);
        assert_eq!(decode(&WINDOWS_874.encode(TEXT).0).unwrap(), TEXT);
        assert!(decode(&[0xff, 0x00, 0x01]).is_err());
    }

    #[test]
    fn strips_markdown_but_keeps_words() {
        let source =
            "# หัวข้อ\n\n- **หนา** และ [ลิงก์](http://a.b)\n\n```\ncode\n```\n> อ้างอิง\n\n---\n";
        let stripped = strip_markdown(source);
        let words: Vec<&str> = stripped.split_whitespace().collect();
        assert_eq!(words, ["หัวข้อ", "หนา", "และ", "ลิงก์", "อ้างอิง"]);
    }
}
