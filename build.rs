use std::collections::BTreeMap;
use std::path::PathBuf;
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

fn main() {
    link_apple_runtime();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/ipa.json");
    println!("cargo:rerun-if-changed=assets/config.json");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string("assets/config.json").unwrap()).unwrap();
    let vocab: BTreeMap<char, u8> = config["vocab"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(symbol, id)| {
            let id = u8::try_from(id.as_u64().unwrap()).unwrap();
            (symbol.chars().next().unwrap(), id)
        })
        .collect();

    let words: BTreeMap<String, String> =
        serde_json::from_str(&fs::read_to_string("assets/ipa.json").unwrap()).unwrap();
    let mut blob: Vec<u8> = Vec::new();
    let mut index = fst::MapBuilder::memory();
    for (word, ipa) in &words {
        let start = blob.len() as u64;
        for symbol in to_symbols(ipa).chars() {
            let id = vocab
                .get(&symbol)
                .unwrap_or_else(|| panic!("{word} uses unsupported symbol {symbol:?}"));
            blob.push(*id);
        }
        let length = blob.len() as u64 - start;
        assert!(length < 1 << 16);
        index.insert(word, start << 16 | length).unwrap();
    }

    fs::write(out.join("lexicon.fst"), index.into_inner().unwrap()).unwrap();
    fs::write(out.join("lexicon.bin"), blob).unwrap();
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
