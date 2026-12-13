# Read Noi Na (อ่านหน่อยนะ)

Reads long Thai articles aloud in your terminal, and speaks the English words in them with an English voice. It is free, works offline after the first run, and has no length limit.

```
╭ Read Noi Na ─────────────────────────────────── article.txt ╮
│      \|/                Reading to you                      │
│   .(_)(_).    \         Chunk     42 of 310                 │
│  (_ o  o _)   ) )       Speech    41x real time             │
│  (_  ()  _)   /         Workers   ■ ■ 2 of 2 busy           │
│   '(_)(_)'              Ready     16 of 16 chunks ahead     │
│     d  b                                                    │
│ 12:04 ████████▒▒▒▒▒░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░~1:28:30   │
│ space pause   ←/→ skip   q quit                             │
╰─────────────────────────────────────────────────────────────╯
```

## Build

You need Rust 1.92 or newer. The first build downloads ONNX Runtime.

| System | Also needed |
|---|---|
| macOS | `xcode-select --install` |
| Windows | Visual Studio Build Tools with the C++ workload |
| Linux | `sudo apt install build-essential pkg-config libasound2-dev libssl-dev` |

```
cargo install --path .
```

## First run

The voice models are not in this repository or in the program. The first run downloads them from Hugging Face (about 127 MB), checks them, and keeps them here:

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/read-noi-na/models` |
| Windows | `%LOCALAPPDATA%\read-noi-na\models` |
| Linux | `~/.local/share/read-noi-na/models` |

After that the program never uses the network. For a computer without internet, copy this folder from one that has it. To download again, delete the folder.

## Use

```
read-noi-na article.txt
read-noi-na article.txt --speed 1.2
read-noi-na article.txt --from 40
read-noi-na article.txt --save speech.wav
read-noi-na article.txt --save speech.wav --no-play
```

Read the clipboard:

| System | Command |
|---|---|
| macOS | `pbpaste \| read-noi-na` |
| Linux | `wl-paste \| read-noi-na` or `xclip -o -selection clipboard \| read-noi-na` |
| Windows | Save to a file first, then pass its path |

PowerShell can damage piped Thai text, so a file path is safest on Windows. To pipe anyway, run `$OutputEncoding = [Text.Encoding]::UTF8` first, then `Get-Content -Raw -Encoding utf8 article.txt | read-noi-na`.

| Key | Action |
|---|---|
| Space | Pause or resume |
| ← / → | Previous or next chunk |
| Q | Quit, and print the chunk to continue from |

While saving, the first Q stops the sound and lets the file finish. The second cancels it.

Accepted input: `.txt` and `.md` in UTF-8, UTF-16 or Windows-874.

## Fix a pronunciation

Put one `word=reading` per line in a file and pass it with `--dict`. Both Thai and English words work. A Thai reading uses the Thai voice, and an English respelling uses the English voice.

```
Rust=รัสต์
Claude=คล็อด
Kubernetes=koo ber net eez
```

`--show-unknown` lists words missing from the built-in dictionary. Unknown English names are sounded out from their spelling; only acronyms such as API are read letter by letter.

A file made by `translate-noi-na --readings` contains Thai readings, so passing it with `--dict` makes those words use the Thai voice again. Leave it out to hear them in English.

## Options

`read-noi-na --help` lists everything. The useful extras are `--jobs` (parallel workers), `--plain` (simple progress lines), `--no-mascot` and `--stats`. `NO_COLOR` is respected.

## How it works

The text is cut at natural pauses into chunks of about 110 characters. Several workers turn chunks into speech in parallel, and the results are put back in order and queued ahead of playback.

Inside a chunk, Thai and English are spoken by separate models with a short pause at each switch. The English model loads only when the first English word appears. Recent English phrases are kept in a 32 MB cache, so repeated terms are not rendered twice.

See [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for the voice model and dictionary.
