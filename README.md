# Read Noi Na (อ่านหน่อยนะ)

Reads long Thai articles aloud in your terminal. It is free, works offline, and has no length limit.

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

You need Rust 1.92 or newer. The first build downloads ONNX Runtime; the finished program never uses the network.

| System | Also needed |
|---|---|
| macOS | `xcode-select --install` |
| Windows | Visual Studio Build Tools with the C++ workload |
| Linux | `sudo apt install build-essential pkg-config libasound2-dev` |

```
cargo install --path .
```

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

Put one `word=Thai reading` per line in a file and pass it with `--dict`. Both Thai and English words work.

```
Rust=รัสต์
Claude=คล็อด
```

`--show-unknown` lists words missing from the built-in dictionary. English words without a reading are spelled letter by letter.

## Options

`read-noi-na --help` lists everything. The useful extras are `--jobs` (parallel workers), `--plain` (simple progress lines), `--no-mascot` and `--stats`. `NO_COLOR` is respected.

## How it works

The text is cut at natural pauses into chunks of about 110 characters. Several workers turn chunks into speech in parallel, and the results are put back in order and queued ahead of playback.

See [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for the voice model and dictionary.
