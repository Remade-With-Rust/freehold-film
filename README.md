[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![release](https://img.shields.io/github/v/tag/Remade-With-Rust/freehold-film)](https://github.com/Remade-With-Rust/freehold-film/tags)
[![pure Rust](https://img.shields.io/badge/pure-Rust-b7410e.svg)](#release-status)
[![remade with rust](https://img.shields.io/badge/remade--with--rust-portfolio-orange.svg)](https://github.com/remade-with-rust)

### In The Wild
> [MATA Network](https://mata.network) ships Freehold Film as part of its default creative toolkit, providing sovereign resources in a distributed cloud.

Freehold tools run locally and keep files on the user's machine: no account and no upload. Freehold Film runs as a desktop app, and an agent can drive it over its CLI and its MCP server.

MATA builds Freehold into its tooling. **Download:** Windows and Apple silicon Mac builds, with SHA-256 checksums, are on [mata.network/freehold/#film](https://mata.network/freehold/#film) and on this repo's [Releases](https://github.com/Remade-With-Rust/freehold-film/releases) page.

# Freehold Film

## Video editing for trailers and product films.

Freehold Film is a timeline video editor. It is written in pure Rust. It saves `.free-film` and works with MOV video, PNG, TIFF, TGA and EXR image sequences, and WAV, FLAC, MP3, AAC and Ogg audio.

## On Remade With Rust crates

Round -6 moved Film's JPEG and AAC crates and the rff crates behind its Ogg demuxers. The JPEG gate ran 2,512 files (a 2,411-file list, 7 real photos, 94 DCT images from 6 real PDFs): no file lost, no panic. **The losses are in the table too.**

| component | replaced | gated on | result | trade-off |
|---|---|---|---|---|
| `rusty_jpeg` 0.4.14 | rusty_jpeg 0.4.7 | 2,512 JPEGs | damaged JPEGs go where they went with 0.4.7; 8-bit arithmetic JPEGs open; 12 damaged copies 0.4.7 refused now decode in rusty_jpeg, 7 of them closer to the source (up to +3.4 dB) | a segment that ends early is filled grey where 0.4.7 decoded zero bits: **one damaged file drops from 36.49 to 20.57 dB**. 3 of the 12 newly decoded files are worse (-0.05 to -1.4 dB). Cut files and other repairs still go to zune-jpeg; 12-bit and wide lossless stay with it |
| `rusty_aac` 2.3.0 | rusty_aac 2.1.6 | Film's export glue at 96-640 kbps and 5.1; decoder against FFmpeg 8.0.1 on 10 streams | Film's default export (320 kbps stereo, 288 mono, 5.1): equal or better (mono +1.5 dB, pure tones +0.6 dB, 5.1 byte-identical); decoder bit-identical to 2.1.6 and within 3.6e-7 of FFmpeg | the encoder's 20 kHz cutoff costs waveform SNR on white-noise bursts at 192 and 256 kbps stereo (19.13 to 16.52 dB, 22.48 to 17.40 dB) |
| `rff-core`, `rff-format`, `rff-format-ogg` 0.9.1 | 0.6.3 | no separate gate; rff-format-ogg's source is unchanged since 0.6.3 | Ogg demux on the current rff family | — |

Still on craft-libs, because no house crate covers them yet: AC-3/E-AC-3, MP1/MP2 and ALAC decoding, surround Opus, and the containers.

## Release status

- **Alpha:** expect rough edges and keep copies of important files. Release builds are not code-signed yet, so Windows SmartScreen and macOS Gatekeeper warn on first launch.
- **Permissive licence:** MIT OR Apache-2.0.
- **Pure Rust:** the app, its CLI and every house crate in the table are written in Rust.
- **Signed releases:** every release is a signed `freehold-film-*` tag. This one is `freehold-film-v0.20.1-6`.
- **Built and tested:** `build-freehold -Test` on the tag's commit: 5,004 passed, 1 failed, 50 ignored. The one failure, a playback timing test, passed 3 of 3 when rerun alone with the build's settings (it failed under load from a parallel job).
- **Binary scan:** `scan-binary` found no third-party brand names or links in either program; `brandkit check` 0 findings.
- **Supply chain:** `cargo audit` on the release lock: 0 vulnerabilities.
- **Gated before it moved:** before each crate move, the old build and the new one ran side by side on the same files. Anything the new crate lost is in the table above, with the fallback that was kept or the reason none was.

## Drive it from an agent

Every Freehold CLI has the same shape:

```sh
freehold-film-cli commands [FILTER]            # every command, its id and its parameters
freehold-film-cli describe <command-id>        # one command's full parameter schema
freehold-film-cli run --in trailer.free-film --cmd '<command-id>={...}'
freehold-film-cli script steps.jsonl --in trailer.free-film --save trailer.free-film
freehold-film-cli mcp                          # MCP server on stdio, headless
```

Commands are the API: the menu items are thin wrappers over the same command ids. Read `commands` first rather than guessing ids. A headless session's work is lost when the process exits unless you save.

**MCP.** `freehold-film-cli mcp` serves Film's commands on stdio, headless by default. With `--bridge` it connects as a client to the running app's control port, so a person watches the timeline change. Check `freehold-film-cli mcp --help` for file-access roots.

## Build from a tag

Build from the latest `freehold-*` tag. Its `Cargo.toml` takes the craft-libs crates from folders beside it (the `[patch."https://github.com/storytold/craft-libs"]` section, and `[patch.crates-io]` for vendored crates): `../craft-libs-b72cb4d` (tag `freehold-craft-libs-b72cb4d-1`). Each is a tag of [freehold-craft-libs](https://github.com/Remade-With-Rust/freehold-craft-libs); check them out beside the tool before you build.

```sh
git clone https://github.com/Remade-With-Rust/freehold-film
git -C freehold-film checkout freehold-film-v0.20.1-6
git clone https://github.com/Remade-With-Rust/freehold-craft-libs craft-libs-b72cb4d
git -C craft-libs-b72cb4d checkout freehold-craft-libs-b72cb4d-1
cd freehold-film
cargo build --release --locked
```

Official releases also set the optional `CRAFT_FONTS_DIR` build input to a craft-fonts checkout; NOTICE lists the fonts that embeds. LICENSE-MIT, LICENSE-APACHE and NOTICE are on the tag.

## The Remade With Rust ecosystem

<!-- ORG BOILERPLATE — keep identical across repos -->

**Remade With Rust** is an initiative by **[Mata Network](https://www.mata.network/)**
to rebuild essential C and C++ tools in Rust — for the memory safety, the
predictable performance, and the freedom of a permissive license. Each project
keeps the wire protocols and file formats people already use, in Rust code
you can depend on.

We build the core in the open, test it against real files, and open-source it
so the community can extend it. No copyleft. No surprises. Just the tools we rely on, made faster and
safer.

| Project | What it is |
|---|---|
| 🎬 **[remade_ffmpeg_rs](https://github.com/Remade-With-Rust/remade_ffmpeg_rs)** | **Our FFmpeg alternative.** Drop-in `ffmpeg` and `ffprobe` binaries — demux → decode → filter → encode → mux, rebuilt as composable Rust crates with **zero GPL/LGPL**. Apache-2.0. `rusty_h264` is its H.264 codec. |
| 🧠 **[FFAI](https://github.com/Remade-With-Rust/FFAI)** | **Our sister project: media *for* AI.** "The AI media toolkit, remade with rust." Embedded ASR + TTS (**Mercury**), OCR (**Carmenta**) and vision-language captioning (**Argus**) behind an ffmpeg-style, swap-by-name architecture — no Python, no CUDA. MIT OR Apache-2.0. |
| 🌐 **[Mata Network](https://www.mata.network/)** | **The home page.** *"Stop sacrificing your privacy for convenience."* Sovereign, self-hostable privacy infrastructure — wallet & identity, password manager, contact manager, and a browser extension that stops information leaking as you browse. Remade With Rust is its open-source arm. |

→ All projects: **[github.com/Remade-With-Rust](https://github.com/Remade-With-Rust)**

<!-- /ORG BOILERPLATE -->

## License

MIT OR Apache-2.0, at your option ([LICENSE-MIT](https://github.com/Remade-With-Rust/freehold-film/blob/freehold-film-v0.20.1-6/LICENSE-MIT), [LICENSE-APACHE](https://github.com/Remade-With-Rust/freehold-film/blob/freehold-film-v0.20.1-6/LICENSE-APACHE)).

Copyright notices for all code in this app, including code it builds on, are kept unchanged in the licence files and [NOTICE](https://github.com/Remade-With-Rust/freehold-film/blob/freehold-film-v0.20.1-6/NOTICE) on every release tag. Other projects' names and logos were removed from this build.

Third-party material bundled with the program is listed in [NOTICE](NOTICE), with the per-item list in ATTRIBUTION.md. The licence files are on the tag.

## About Mata Network

Freehold Film is part of the [remade-with-rust](https://github.com/remade-with-rust)
portfolio from [Mata Network](https://www.mata.network/): the default creative
toolkit for MATA's sovereign, distributed cloud.
