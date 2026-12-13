# Third-party material

| Material | Files | Source | Licence |
|---|---|---|---|
| MakHam Paradee Thai voice model | `assets/model.onnx`, `assets/config.json` | [pythainlp/MakHamTTS](https://huggingface.co/pythainlp/MakHamTTS) | Apache-2.0 |
| Thai pronunciation dictionary | `assets/ipa.json` | [awslabs/FastThaiG2P](https://github.com/awslabs/FastThaiG2P), Copyright Amazon.com, Inc. or its affiliates | Apache-2.0 |
| Text normalisation tables and rules | `src/tables.rs`, `src/normalize.rs`, adapted and changed | [awslabs/FastThaiG2P](https://github.com/awslabs/FastThaiG2P) | Apache-2.0 |
| ONNX Runtime | Linked into the program | [microsoft/onnxruntime](https://github.com/microsoft/onnxruntime) | MIT |

Part of the pronunciation dictionary was derived from Wiktionary, whose text is published under CC BY-SA. Check those terms before distributing this program publicly.

Rust libraries are listed in `Cargo.lock`, each under its own licence.
