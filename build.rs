use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

const REPLACEMENTS: [(&str, &str); 11] = [
    ("t͡ɕʰ", "ʨʰ"),
    ("t͡ɕ", "ʨ"),
    ("˩˩˦", "↗"),
    ("˥˩", "↘"),
    ("˦˥", "↑"),
    ("˨˩", "↓"),
    ("˧", "→"),
    ("\u{031a}", ""),
    ("\u{032f}", ""),
    ("\u{0361}", ""),
    ("g", "ɡ"),
];

fn to_symbols(ipa: &str) -> String {
    REPLACEMENTS
        .iter()
        .fold(ipa.trim_matches('/').to_string(), |text, (from, to)| {
            text.replace(from, to)
        })
}

fn link_apple_runtime() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let output = Command::new("clang")
        .arg("--print-resource-dir")
        .output()
        .expect("install the Xcode command line tools");
    let resources = String::from_utf8(output.stdout).unwrap();
    println!(
        "cargo:rustc-link-search=native={}/lib/darwin",
        resources.trim()
    );
    println!("cargo:rustc-link-lib=static=clang_rt.osx");
}

fn read(path: &str) -> String {
    fs::read_to_string(path).unwrap()
}

fn spelled_as_noun(word: &str, entry: &serde_json::Value) -> bool {
    !word.contains(char::is_lowercase) && entry.get("NOUN").is_some_and(|noun| noun.is_null())
}

fn english() -> BTreeMap<String, String> {
    let mut words = BTreeMap::new();
    for path in ["assets/us_silver.json", "assets/us_gold.json"] {
        let table: BTreeMap<String, serde_json::Value> = serde_json::from_str(&read(path)).unwrap();
        for (word, entry) in table {
            if spelled_as_noun(&word, &entry) {
                continue;
            }
            if let Some(symbols) = entry.as_str().or_else(|| entry["DEFAULT"].as_str()) {
                words.insert(word, symbols.replace('ɾ', "T").replace('ʔ', "t"));
            }
        }
    }
    for line in read("assets/english-terms.txt").lines() {
        let (word, symbols) = line.split_once('=').unwrap();
        words.insert(word.to_string(), symbols.to_string());
    }
    words
}

fn pack(out: &Path, name: &str, words: &BTreeMap<String, String>, vocab: &BTreeMap<char, u8>) {
    let mut blob: Vec<u8> = Vec::new();
    let mut index = fst::MapBuilder::memory();
    for (word, symbols) in words {
        let start = blob.len() as u64;
        for symbol in symbols.chars() {
            let id = vocab
                .get(&symbol)
                .unwrap_or_else(|| panic!("{word} uses unsupported symbol {symbol:?}"));
            blob.push(*id);
        }
        let length = blob.len() as u64 - start;
        assert!(length < 1 << 16);
        index.insert(word, start << 16 | length).unwrap();
    }
    fs::write(out.join(format!("{name}.fst")), index.into_inner().unwrap()).unwrap();
    fs::write(out.join(format!("{name}.bin")), blob).unwrap();
}

fn main() {
    link_apple_runtime();
    println!("cargo:rerun-if-changed=build.rs");
    for name in [
        "ipa.json",
        "config.json",
        "us_gold.json",
        "us_silver.json",
        "english-terms.txt",
    ] {
        println!("cargo:rerun-if-changed=assets/{name}");
    }

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let config: serde_json::Value = serde_json::from_str(&read("assets/config.json")).unwrap();
    let vocab: BTreeMap<char, u8> = config["vocab"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(symbol, id)| {
            let id = u8::try_from(id.as_u64().unwrap()).unwrap();
            (symbol.chars().next().unwrap(), id)
        })
        .collect();

    let thai: BTreeMap<String, String> = serde_json::from_str(&read("assets/ipa.json")).unwrap();
    let thai = thai
        .into_iter()
        .map(|(word, ipa)| (word, to_symbols(&ipa)))
        .collect();
    pack(&out, "lexicon", &thai, &vocab);
    pack(&out, "english", &english(), &vocab);

    let entries: String = vocab
        .iter()
        .map(|(symbol, id)| format!("({symbol:?}, {id}),"))
        .collect();
    fs::write(
        out.join("vocab.rs"),
        format!(
            "pub const VOCAB: [(char, u8); {}] = [{entries}];",
            vocab.len()
        ),
    )
    .unwrap();
}
