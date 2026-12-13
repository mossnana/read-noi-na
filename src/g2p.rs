use crate::english::English;
use crate::{normalize, syllable};
use anyhow::{Context, Result, bail};
use fst::Map;
use nlpo3::tokenizer::{newmm::NewmmTokenizer, tokenizer_trait::Tokenizer};
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

include!(concat!(env!("OUT_DIR"), "/vocab.rs"));
static INDEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lexicon.fst"));
static SOUNDS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lexicon.bin"));

static ENGLISH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z]+(?:(?:['’._]|[,.;:!?]?\s+)[A-Za-z]+)*").unwrap());

pub struct Table {
    index: Map<&'static [u8]>,
    sounds: &'static [u8],
}

impl Table {
    pub fn new(index: &'static [u8], sounds: &'static [u8]) -> Result<Self> {
        Ok(Self {
            index: Map::new(index)?,
            sounds,
        })
    }

    pub fn get(&self, word: &str) -> Option<&'static [u8]> {
        let packed = self.index.get(word)?;
        let start = (packed >> 16) as usize;
        Some(&self.sounds[start..start + (packed & 0xffff) as usize])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Language {
    Thai,
    English,
}

pub struct Piece {
    pub language: Language,
    pub words: Vec<Word>,
}

pub struct Word {
    pub text: String,
    pub sounds: Vec<u8>,
    pub known: bool,
}

pub struct Lexicon {
    table: Table,
    english: English,
    tokenizer: NewmmTokenizer,
    thai_readings: HashMap<String, Vec<u8>>,
    latin_readings: Option<(Regex, HashMap<String, String>)>,
}

pub fn encode(symbols: &str) -> Vec<u8> {
    symbols
        .chars()
        .filter_map(|symbol| {
            VOCAB
                .binary_search_by_key(&symbol, |(candidate, _)| *candidate)
                .ok()
                .map(|at| VOCAB[at].1)
        })
        .collect()
}

pub fn decode(sounds: &[u8]) -> String {
    sounds
        .iter()
        .filter_map(|id| VOCAB.iter().find(|(_, other)| other == id))
        .map(|(symbol, _)| symbol)
        .collect()
}

pub fn parse_readings(text: &str) -> Result<Vec<(String, String)>> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (word, reading) = line
                .split_once('=')
                .with_context(|| format!("expected word=reading, found: {line}"))?;
            let (word, reading) = (word.trim(), reading.trim());
            if word.is_empty() || reading.is_empty() {
                bail!("expected word=reading, found: {line}");
            }
            Ok((word.to_string(), reading.to_string()))
        })
        .collect()
}

impl Lexicon {
    pub fn new(readings: &[(String, String)]) -> Result<Self> {
        let table = Table::new(INDEX, SOUNDS)?;
        let words = table.index.stream().into_str_keys()?;
        let mut lexicon = Self {
            table,
            english: English::new()?,
            tokenizer: NewmmTokenizer::from_word_list(words),
            thai_readings: HashMap::new(),
            latin_readings: None,
        };
        let (latin, thai): (Vec<_>, Vec<_>) = readings.iter().partition(|(word, reading)| {
            word.chars()
                .chain(reading.chars())
                .any(|c| c.is_ascii_alphanumeric())
        });
        for (word, reading) in thai {
            let sounds = join(&lexicon.thai(&normalize::normalize(reading)));
            lexicon.thai_readings.insert(word.clone(), sounds);
            lexicon.tokenizer.add_word(&[word]);
        }
        if !latin.is_empty() {
            let mut keys: Vec<String> = latin.iter().map(|(word, _)| regex::escape(word)).collect();
            keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
            let source = format!(
                r"(?i)(?-u:\b{{start-half}})({})(?-u:\b{{end-half}})",
                keys.join("|")
            );
            let table = latin
                .iter()
                .map(|(word, reading)| (word.to_lowercase(), reading.clone()))
                .collect();
            lexicon.latin_readings = Some((Regex::new(&source)?, table));
        }
        Ok(lexicon)
    }

    pub fn segment(&self, text: &str) -> Vec<String> {
        if text.is_empty() {
            return Vec::new();
        }
        self.tokenizer
            .segment(text, false, false)
            .unwrap_or_else(|_| vec![text.to_string()])
    }

    fn lookup(&self, word: &str) -> Option<&[u8]> {
        if let Some(sounds) = self.thai_readings.get(word) {
            return Some(sounds);
        }
        self.table.get(word)
    }

    fn expand_repeats(&self, text: &str) -> String {
        if !text.contains('ๆ') {
            return text.to_string();
        }
        let mut words: Vec<String> = Vec::new();
        for token in self.segment(text) {
            if !token.contains('ๆ') || self.lookup(&token).is_some() {
                words.push(token);
                continue;
            }
            for c in token.chars() {
                if c != 'ๆ' {
                    words.push(c.to_string());
                    continue;
                }
                while words.last().is_some_and(|word| word.trim().is_empty()) {
                    words.pop();
                }
                if let Some(previous) = words.last().cloned() {
                    words.push(previous);
                }
            }
        }
        words.concat()
    }

    pub fn pieces(&self, text: &str) -> Vec<Piece> {
        let text = normalize::clean(text);
        let text = match &self.latin_readings {
            Some((pattern, table)) => pattern
                .replace_all(&text, |found: &regex::Captures| {
                    table[&found[1].to_lowercase()].clone()
                })
                .into_owned(),
            None => text,
        };
        let text = normalize::normalize(&self.expand_repeats(&text));
        let mut pieces = Vec::new();
        let mut at = 0;
        for found in ENGLISH.find_iter(&text) {
            pieces.push((Language::Thai, self.thai(&text[at..found.start()])));
            pieces.push((Language::English, self.english.words(found.as_str())));
            at = found.end();
        }
        pieces.push((Language::Thai, self.thai(&text[at..])));
        pieces
            .into_iter()
            .filter(|(_, words)| words.iter().any(|word| !word.sounds.is_empty()))
            .map(|(language, words)| Piece { language, words })
            .collect()
    }

    fn thai(&self, text: &str) -> Vec<Word> {
        self.segment(text)
            .into_iter()
            .filter(|token| token.chars().any(char::is_alphanumeric))
            .map(|token| {
                let found = self.lookup(&token).map(<[u8]>::to_vec);
                let known = found.is_some();
                let sounds = found.unwrap_or_else(|| self.guess(&token));
                Word {
                    text: token,
                    sounds,
                    known,
                }
            })
            .collect()
    }

    fn guess(&self, word: &str) -> Vec<u8> {
        if let Some(symbols) = syllable::read(word) {
            return encode(&symbols);
        }
        let mut sounds: Vec<u8> = Vec::new();
        let mut rest = word;
        while let Some(first) = rest.chars().next() {
            let ends: Vec<usize> = rest
                .char_indices()
                .map(|(at, c)| at + c.len_utf8())
                .take(24)
                .collect();
            let piece = ends.iter().rev().find_map(|end| {
                let candidate = &rest[..*end];
                self.lookup(candidate)
                    .map(<[u8]>::to_vec)
                    .or_else(|| syllable::read(candidate).map(|symbols| encode(&symbols)))
                    .map(|found| (*end, found))
            });
            let (end, found) = piece.unwrap_or((first.len_utf8(), Vec::new()));
            if !found.is_empty() {
                if !sounds.is_empty() {
                    sounds.extend(encode("."));
                }
                sounds.extend(found);
            }
            rest = &rest[end..];
        }
        sounds
    }
}

pub fn join(words: &[Word]) -> Vec<u8> {
    let space = encode(" ");
    words
        .iter()
        .filter(|word| !word.sounds.is_empty())
        .map(|word| word.sounds.as_slice())
        .collect::<Vec<_>>()
        .join(space.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn words(lexicon: &Lexicon, text: &str) -> Vec<Word> {
        lexicon
            .pieces(text)
            .into_iter()
            .flat_map(|piece| piece.words)
            .collect()
    }

    fn lexicon() -> Lexicon {
        Lexicon::new(&[]).unwrap()
    }

    #[test]
    fn matches_the_python_reference() {
        let lexicon = lexicon();
        let cases: Vec<Value> = serde_json::from_str(
            &std::fs::read_to_string("tests/fixtures/reference.json").unwrap(),
        )
        .unwrap();
        let spells_english = |case: &Value| {
            case["text"]
                .as_str()
                .unwrap()
                .contains(|c: char| c.is_ascii_alphabetic())
        };
        let cases: Vec<Value> = cases.into_iter().filter(|c| !spells_english(c)).collect();
        assert!(cases.len() > 100);
        let mut mismatches = 0;
        for case in &cases {
            let expected: Vec<&str> = case["phonemes"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let actual: Vec<String> = words(&lexicon, case["text"].as_str().unwrap())
                .iter()
                .filter(|word| word.known)
                .map(|word| decode(&word.sounds))
                .collect();
            if actual.join(".").replace(' ', ".") != expected.join(".").replace(' ', ".") {
                mismatches += 1;
                let at = actual
                    .iter()
                    .zip(&expected)
                    .position(|(a, b)| a != b)
                    .unwrap_or(actual.len().min(expected.len()));
                println!(
                    "{}\n  ours {:?}\n  ref  {:?}",
                    case["text"],
                    &actual[at..(at + 6).min(actual.len())],
                    &expected[at..(at + 6).min(expected.len())]
                );
            }
        }
        println!("{mismatches} of {} differ", cases.len());
        assert!(mismatches * 10 <= cases.len());
    }

    #[test]
    fn syllable_reader_agrees_with_the_dictionary() {
        let lexicon = lexicon();
        let (mut short, mut short_right, mut all, mut all_right) = (0, 0, 0, 0);
        for word in lexicon.table.index.stream().into_str_keys().unwrap() {
            if word.contains([' ', 'ๆ', 'ฯ', '.']) {
                continue;
            }
            let expected = decode(lexicon.lookup(&word).unwrap());
            let right = usize::from(syllable::read(&word).as_deref() == Some(&expected));
            all += 1;
            all_right += right;
            if !expected.contains('.') {
                short += 1;
                short_right += right;
                if right == 0 && short % 40 == 0 {
                    println!("{word} {expected} {:?}", syllable::read(&word));
                }
            }
        }
        println!("one syllable {short_right}/{short}, all {all_right}/{all}");
        assert!(short_right * 100 >= short * 80);
    }

    #[test]
    fn repeats_words_and_applies_readings() {
        let plain = lexicon();
        let spoken = |lexicon: &Lexicon, text: &str| decode(&join(&words(lexicon, text)));
        assert_eq!(spoken(&plain, "ต่างกันมาก ๆ"), spoken(&plain, "ต่างกันมากมาก"));
        let readings = parse_readings("Rust=รัสต์\nสมชัยโย = สมชาย\n").unwrap();
        let custom = Lexicon::new(&readings).unwrap();
        assert_eq!(spoken(&custom, "ภาษาrust"), spoken(&plain, "ภาษารัสต์"));
        assert_eq!(spoken(&custom, "trusty"), spoken(&plain, "trusty"));
        let respelled = Lexicon::new(&parse_readings("Kubernetes=koo ber net eez").unwrap());
        assert_eq!(
            spoken(&respelled.unwrap(), "ใช้ Kubernetes"),
            spoken(&plain, "ใช้ koo ber net eez")
        );
        assert_eq!(spoken(&custom, "สมชัยโย"), spoken(&plain, "สมชาย"));
        assert!(parse_readings("broken").is_err());
    }

    #[test]
    fn ignores_text_without_speech() {
        assert!(lexicon().pieces("*** --- !!! 🎉").is_empty());
        assert!(lexicon().pieces("").is_empty());
    }

    #[test]
    fn separates_languages_and_keeps_phrases_whole() {
        let lexicon = lexicon();
        let split = |text: &str| -> Vec<(Language, usize)> {
            lexicon
                .pieces(text)
                .iter()
                .map(|piece| (piece.language, piece.words.len()))
                .collect()
        };
        let languages = |text: &str| -> Vec<Language> {
            split(text)
                .into_iter()
                .map(|(language, _)| language)
                .collect()
        };
        use Language::{English, Thai};
        assert_eq!(split("Domain-Driven Design"), [(English, 3)]);
        assert_eq!(
            languages("ใช้ Domain Driven Design กับทีม"),
            [Thai, English, Thai]
        );
        assert_eq!(languages("Service ที่ดี"), [English, Thai]);
        assert_eq!(languages("ภาษาไทยล้วน 30% ราคา 5 USD"), [Thai]);
        assert_eq!(languages("ใช้serviceนี้"), [Thai, English, Thai]);
    }
}
