use crate::g2p::{Table, Word, decode, encode};
use anyhow::Result;
use regex::Regex;
use std::sync::LazyLock;

static INDEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/english.fst"));
static SOUNDS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/english.bin"));
static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([A-Za-z]+(?:'[A-Za-z]+)*)([,.;:!?]\s)?").unwrap());

const PRIMARY: char = 'ˈ';
const SECONDARY: char = 'ˌ';
const SHORTEST_PART: usize = 3;
const SHORTEST_SHOUT: usize = 3;
const SHORTEST_SHOUTED_WORD: usize = 5;
const LONGEST_ACRONYM: usize = 3;
const VOWEL_SOUNDS: &str = "AIOWYiuæɑəɛɪɔʊʌɜɐᵻ";
const FLAP_SOUNDS: &str = "AIOWYiuæɑəɛɪɹʊʌ";

const SPELLINGS: &[(&str, &str)] = &[
    ("augh", "ɔ"),
    ("eigh", "A"),
    ("ough", "O"),
    ("ssion", "ʃᵊn"),
    ("tion", "ʃᵊn"),
    ("sion", "ʒᵊn"),
    ("cious", "ʃəs"),
    ("tious", "ʃəs"),
    ("ture", "ʧəɹ"),
    ("tch", "ʧ"),
    ("dge", "ʤ"),
    ("igh", "I"),
    ("sch", "sk"),
    ("air", "ɛɹ"),
    ("ear", "ɪɹ"),
    ("eer", "ɪɹ"),
    ("our", "ɔɹ"),
    ("ous", "əs"),
    ("ch", "ʧ"),
    ("ck", "k"),
    ("gh", "ɡ"),
    ("gn", "n"),
    ("kn", "n"),
    ("ng", "ŋ"),
    ("ph", "f"),
    ("qu", "kw"),
    ("sh", "ʃ"),
    ("th", "θ"),
    ("wh", "w"),
    ("wr", "ɹ"),
    ("zh", "ʒ"),
    ("ai", "A"),
    ("ar", "ɑɹ"),
    ("au", "ɔ"),
    ("aw", "ɔ"),
    ("ay", "A"),
    ("ea", "i"),
    ("ee", "i"),
    ("ei", "A"),
    ("er", "əɹ"),
    ("eu", "ju"),
    ("ew", "ju"),
    ("ey", "i"),
    ("ie", "i"),
    ("ir", "ɜɹ"),
    ("oa", "O"),
    ("oi", "Y"),
    ("oo", "u"),
    ("or", "ɔɹ"),
    ("ou", "W"),
    ("ow", "O"),
    ("oy", "Y"),
    ("ue", "u"),
    ("ui", "u"),
    ("ur", "ɜɹ"),
    ("a", "æ"),
    ("b", "b"),
    ("c", "k"),
    ("d", "d"),
    ("e", "ɛ"),
    ("f", "f"),
    ("g", "ɡ"),
    ("h", "h"),
    ("i", "ɪ"),
    ("j", "ʤ"),
    ("k", "k"),
    ("l", "l"),
    ("m", "m"),
    ("n", "n"),
    ("o", "ɑ"),
    ("p", "p"),
    ("q", "k"),
    ("r", "ɹ"),
    ("s", "s"),
    ("t", "t"),
    ("u", "ʌ"),
    ("v", "v"),
    ("w", "w"),
    ("x", "ks"),
    ("y", "i"),
    ("z", "z"),
];

struct Token<'a> {
    word: &'a str,
    mark: &'a str,
    spaced: bool,
}

pub struct English {
    table: Table,
}

fn is_vowel(letter: u8) -> bool {
    b"aeiouy".contains(&letter)
}

fn shouted(word: &str) -> bool {
    !word.contains(char::is_lowercase)
}

fn with_s(stem: &str) -> String {
    let ending = match stem.chars().next_back() {
        Some('p' | 't' | 'k' | 'f' | 'θ') => "s",
        Some('s' | 'z' | 'ʃ' | 'ʒ' | 'ʧ' | 'ʤ') => "ᵻz",
        _ => "z",
    };
    format!("{stem}{ending}")
}

fn flapped(stem: &str) -> Option<String> {
    let shorter = stem.strip_suffix('t')?;
    let before = shorter.chars().next_back()?;
    FLAP_SOUNDS.contains(before).then(|| format!("{shorter}T"))
}

fn with_ed(stem: &str) -> String {
    match stem.chars().next_back() {
        Some('p' | 'k' | 'f' | 'θ' | 'ʃ' | 's' | 'ʧ') => format!("{stem}t"),
        Some('d' | 't') => format!("{}ᵻd", flapped(stem).as_deref().unwrap_or(stem)),
        _ => format!("{stem}d"),
    }
}

fn with_ing(stem: &str) -> String {
    format!("{}ɪŋ", flapped(stem).as_deref().unwrap_or(stem))
}

fn camel_parts(word: &str) -> Vec<&str> {
    let letters = word.as_bytes();
    let mut cuts = vec![0];
    for at in 1..letters.len() {
        let rises = letters[at - 1].is_ascii_lowercase() && letters[at].is_ascii_uppercase();
        let falls = letters[at - 1].is_ascii_uppercase()
            && letters[at].is_ascii_uppercase()
            && letters.get(at + 1).is_some_and(u8::is_ascii_lowercase)
            && &word[at + 1..] != "s";
        if rises || falls {
            cuts.push(at);
        }
    }
    cuts.push(word.len());
    cuts.windows(2).map(|cut| &word[cut[0]..cut[1]]).collect()
}

fn spelling_sound(rest: &str, word: &str, at: usize) -> (usize, &'static str) {
    let letters = word.as_bytes();
    let next = letters.get(at + 1).copied();
    let soft = matches!(next, Some(b'e' | b'i' | b'y'));
    let silent_e = letters.len() == at + 3
        && letters[at + 2] == b'e'
        && next.is_some_and(|letter| !is_vowel(letter));
    match letters[at] {
        b'e' if at > 1 && next.is_none() && word[..at].bytes().any(is_vowel) => return (1, ""),
        b'c' if soft => return (1, "s"),
        b'g' if soft => return (1, "ʤ"),
        b'y' if at == 0 => return (1, "j"),
        b'x' if at == 0 => return (1, "z"),
        b'a' if silent_e => return (1, "A"),
        b'i' | b'y' if silent_e => return (1, "I"),
        b'o' if silent_e => return (1, "O"),
        b'u' if silent_e => return (1, "u"),
        b'a' if next.is_none() => return (1, "ə"),
        b'i' if next.is_none() => return (1, "i"),
        b'o' if next.is_none() => return (1, "O"),
        b'u' if next.is_none() => return (1, "u"),
        letter if next == Some(letter) && !is_vowel(letter) => return (1, ""),
        _ => {}
    }
    SPELLINGS
        .iter()
        .find(|(spelling, _)| rest.starts_with(spelling))
        .map_or((1, ""), |(spelling, sound)| (spelling.len(), *sound))
}

fn sound_out(word: &str) -> String {
    let word: String = word
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_lowercase)
        .collect();
    let mut sounds = String::new();
    let mut at = 0;
    while at < word.len() {
        let (length, sound) = spelling_sound(&word[at..], &word, at);
        sounds.push_str(sound);
        at += length;
    }
    if let Some(first) = sounds.find(|sound| VOWEL_SOUNDS.contains(sound)) {
        sounds.insert(first, PRIMARY);
    }
    sounds
}

impl English {
    pub fn new() -> Result<Self> {
        Ok(Self {
            table: Table::new(INDEX, SOUNDS)?,
        })
    }

    fn entry(&self, word: &str) -> Option<String> {
        let exact = self.table.get(word).map(decode);
        exact.or_else(|| {
            let lower = word.to_lowercase();
            let mut capitalised = lower.clone();
            capitalised.get_mut(..1)?.make_ascii_uppercase();
            [lower, capitalised]
                .iter()
                .find_map(|form| self.table.get(form))
                .map(decode)
        })
    }

    fn letters(&self, word: &str) -> String {
        let names: String = word
            .chars()
            .filter_map(|letter| self.table.get(&letter.to_ascii_uppercase().to_string()))
            .map(decode)
            .collect::<String>()
            .replace(PRIMARY, &SECONDARY.to_string());
        match names.rsplit_once(SECONDARY) {
            Some((before, last)) => format!("{before}{PRIMARY}{last}"),
            None => names,
        }
    }

    fn compound(&self, word: &str) -> Option<String> {
        let lower = word.to_lowercase();
        (SHORTEST_PART..(lower.len() + 1).saturating_sub(SHORTEST_PART))
            .filter(|at| lower.is_char_boundary(*at))
            .filter_map(|at| {
                let (first, second) = lower.split_at(at);
                let sounds = (self.entry(first)?, self.entry(second)?);
                Some(((first.len().min(second.len()), second.len()), sounds))
            })
            .max_by_key(|(balance, _)| *balance)
            .map(|(_, (first, second))| {
                format!("{first}{}", second.replace(PRIMARY, &SECONDARY.to_string()))
            })
    }

    fn stem(&self, candidates: &[Option<String>]) -> Option<String> {
        let usable = || candidates.iter().flatten().filter(|stem| stem.len() > 1);
        usable()
            .find_map(|stem| self.entry(stem))
            .or_else(|| usable().find_map(|stem| self.compound(stem)))
    }

    fn inflected(&self, word: &str) -> Option<String> {
        let lower = word.to_lowercase();
        if let Some(owner) = lower.strip_suffix("'s") {
            return self.known(&word[..owner.len()]).map(|stem| with_s(&stem));
        }
        if let Some(stem) = lower.strip_suffix('s').filter(|s| !s.ends_with('s')) {
            let singular = self.stem(&[
                Some(stem.to_string()),
                stem.strip_suffix('e').map(str::to_string),
                stem.strip_suffix("ie").map(|stem| format!("{stem}y")),
            ]);
            if let Some(found) = singular {
                return Some(with_s(&found));
            }
        }
        let present = |stem: &str| {
            self.stem(&[
                Some(format!("{stem}e")),
                Some(stem.to_string()),
                undoubled(stem).map(str::to_string),
            ])
        };
        if let Some(found) = lower.strip_suffix("ed").and_then(present) {
            return Some(with_ed(&found));
        }
        lower
            .strip_suffix("ing")
            .and_then(present)
            .map(|found| with_ing(&found))
    }

    fn known(&self, word: &str) -> Option<String> {
        if word.len() == 1 {
            return Some(self.letters(word));
        }
        if shouted(word) && word.len() <= LONGEST_ACRONYM {
            let exact = self.table.get(word).map(decode);
            return Some(exact.unwrap_or_else(|| self.letters(word)));
        }
        if let Some(stem) = word
            .strip_suffix('s')
            .filter(|stem| stem.len() > 1 && shouted(stem))
        {
            return self.known(stem).map(|stem| with_s(&stem));
        }
        if let Some(sounds) = self.entry(word) {
            return Some(sounds);
        }
        let parts = camel_parts(word);
        if parts.len() > 1 {
            let sounds: Vec<String> = parts.iter().map(|part| self.read(part).0).collect();
            let known = parts.iter().all(|part| self.read(part).1);
            return known.then(|| sounds.join(" "));
        }
        self.inflected(word).or_else(|| self.compound(word))
    }

    fn read(&self, word: &str) -> (String, bool) {
        if let Some(sounds) = self.known(word) {
            return (sounds, true);
        }
        if !word.to_lowercase().bytes().any(is_vowel) {
            return (self.letters(word), true);
        }
        let sounds: Vec<String> = camel_parts(word)
            .into_iter()
            .map(|part| self.known(part).unwrap_or_else(|| sound_out(part)))
            .collect();
        (sounds.join(" "), false)
    }

    pub fn words(&self, text: &str) -> Vec<Word> {
        let text = text.replace(['’', '‘'], "'");
        let tokens: Vec<Token> = TOKEN
            .captures_iter(&text)
            .map(|found| {
                let word = found.get(1).unwrap();
                Token {
                    word: word.as_str(),
                    mark: found.get(2).map_or("", |mark| mark.as_str().trim_end()),
                    spaced: text[word.end()..].starts_with(char::is_whitespace),
                }
            })
            .collect();
        let shouting = tokens.len() >= SHORTEST_SHOUT
            && tokens.iter().all(|token| shouted(token.word))
            && tokens.iter().any(|token| {
                token.word.len() >= SHORTEST_SHOUTED_WORD && self.entry(token.word).is_some()
            });
        let mut words: Vec<Word> = Vec::with_capacity(tokens.len());
        let mut next_starts_with_vowel = false;
        for (at, token) in tokens.iter().enumerate().rev() {
            let lower = token.word.to_lowercase();
            let word = if shouting && self.table.get(&lower).is_some() {
                &lower
            } else {
                token.word
            };
            let next = tokens.get(at + 1).map(|next| next.word);
            let opens = at == 0 || tokens[at - 1].mark.ends_with(['.', '!', '?', ':']);
            let article = token.spaced
                && (word == "a"
                    || word == "A" && opens && next.is_some_and(|w| w.len() > 1 && !shouted(w)));
            let (mut sounds, known) = match lower.as_str() {
                "a" if article => ("ɐ".to_string(), true),
                "the" if next.is_some() && !next_starts_with_vowel => ("ðə".to_string(), true),
                "to" if next.is_some() && !next_starts_with_vowel => ("tə".to_string(), true),
                _ => self.read(word),
            };
            next_starts_with_vowel = sounds
                .chars()
                .find(|sound| ![PRIMARY, SECONDARY].contains(sound))
                .is_some_and(|sound| VOWEL_SOUNDS.contains(sound));
            sounds.push_str(token.mark);
            words.push(Word {
                text: token.word.to_string(),
                sounds: encode(&sounds),
                known,
            });
        }
        words.reverse();
        words
    }
}

fn undoubled(stem: &str) -> Option<&str> {
    let letters = stem.as_bytes();
    let last = *letters.last()?;
    (letters.len() > 2 && letters[letters.len() - 2] == last && !is_vowel(last))
        .then(|| &stem[..stem.len() - 1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::g2p::join;

    fn say(text: &str) -> String {
        decode(&join(&English::new().unwrap().words(text)))
    }

    #[test]
    fn reads_words_from_the_dictionary() {
        assert_eq!(say("coupling"), "kˈʌplɪŋ");
        assert_eq!(say("Kubernetes"), "kˌubəɹnˈɛTiz");
        assert_eq!(say("Node.js"), format!("{} {}", say("node"), say("JS")));
        assert_eq!(say("service, database"), "sˈɜɹvəs, dˈæTəbˌAs");
        assert_eq!(say("a service"), "ɐ sˈɜɹvəs");
        assert_eq!(say("A_ten_G"), "ˈA tˈɛn ʤˈi");
        assert!(say("Service A calls").contains(" ˈA "));
        assert_eq!(say("the API"), "ði ˌApˌiˈI");
        assert_eq!(say("the service"), "ðə sˈɜɹvəs");
    }

    #[test]
    fn spells_only_acronyms() {
        assert_eq!(say("US IT ID"), [say("US"), say("IT"), say("ID")].join(" "));
        assert_eq!(say("IT"), "ˌItˈi");
        assert_eq!(say("API"), "ˌApˌiˈI");
        assert_eq!(say("APIs"), "ˌApˌiˈIz");
        assert_eq!(say("SQL"), "sˈikwəl");
        assert_eq!(say("REST"), say("rest"));
        assert_eq!(say("JSON"), say("json"));
        assert_eq!(say("THE HARD PARTS"), say("the hard parts"));
        assert_eq!(
            say("HTTPServer"),
            format!("{} {}", say("HTTP"), say("server"))
        );
    }

    #[test]
    fn builds_endings_and_compounds() {
        assert_eq!(say("services"), "sˈɜɹvəsᵻz");
        assert_eq!(say("microservices"), "mˈIkɹOsˌɜɹvəsᵻz");
        assert_eq!(
            say("userService"),
            format!("{} {}", say("user"), say("service"))
        );
        assert_eq!(say("namespace"), "nˈAmspˌAs");
        assert_eq!(say("autoscaling"), "ˈɔTOskˌAlɪŋ");
        assert!(say("backend").starts_with("bˈæk"));
        assert!(say("refactoring").ends_with("ɪŋ"));
        assert_eq!(with_ed("ɹˈAt"), "ɹˈATᵻd");
        assert_eq!(with_ing("kˈʌpᵊl"), "kˈʌpᵊlɪŋ");
    }

    #[test]
    fn sounds_out_unknown_names() {
        let english = English::new().unwrap();
        let words = english.words("Zorbinate");
        assert!(!words[0].known);
        assert_eq!(decode(&words[0].sounds), "zˈɔɹbɪnAt");
        assert!(
            english
                .words("Rust service API")
                .iter()
                .all(|word| word.known)
        );
    }
}
