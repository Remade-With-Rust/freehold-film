# filmcraft-codecs

The L2 container and codec hub connects media sources to FilmCraft's software and registered
hardware decoders. It provides container openers, GOP-aware video seeking, packet audio decoding
and standalone audio imports. See the crate-level API documentation in `src/lib.rs` and
[`docs/architecture.md`](../../docs/architecture.md) for the source and decoder interfaces.

## House audio decoders (Remade With Rust swap)

On the `house/remade-with-rust` branch symphonia is gone. MP3 (`rusty_mp3`), FLAC (`rusty_flac`,
native, in Ogg, MP4 `dfLa` and Matroska), Vorbis (`rusty_vorbis`) and the AAC object types
craft-audio's AAC-LC decoder doesn't take (`rusty_aac`) are decoded by the Remade With Rust codecs;
ALAC by craft-audio's decoder (there is no house ALAC decoder yet); AIFF and AIFF-C by a reader in
`src/house_audio.rs`. They follow symphonia's conventions (planar `f32`, MP3 trimmed by its
LAME/Xing tag, the same frame counts), so a file decodes to the same samples within 1.7e-7. Two
deliberate differences: surround Vorbis comes out in WAV order, as FilmCraft's Opus does, and an
AIFF's sound data ends at its `SSND` chunk (symphonia read 8 bytes past it).

## Audio failure handling (#2798)

Decoder construction, packet decoding and reset calls are guarded against unwinding. On targets
built with `panic = "unwind"`, a panic becomes a `CodecError::Decode` asking the caller to reopen
the media. A packet decoder that panicked is quarantined (`house_audio::Quarantined`): later decode
calls fail, and reset never calls into its potentially damaged state.
Because `PacketDecoder::reset` has no error return, a panic during reset is logged and reported
by the next decode. A newly constructed decoder can be used to retry.

Standalone imports guard the whole attempt, including format probing, packet reading and
decoder construction. A decoder panic aborts the import even if earlier packets decoded;
partially decoded samples are not returned as a successful source. Ordinary returned errors
retain the existing behavior: packet decoding returns an error without quarantining the
decoder, and standalone imports skip corrupt packets.

The default `wasm32-unknown-unknown` target uses `panic = "abort"`, so decoder panics cannot be
caught or converted to `CodecError::Decode` there. The guard handles Rust unwinding; it cannot
recover from a process abort or an allocation failure that aborts. It does not replace input
validation or repair bugs inside a dependency.

## Tests

`src/audio_panic_tests.rs` wraps a PCM decoder in a fault injector behind the house decoder
trait, with per-instance synthetic decode/reset failures.
The tests check errors after a successful packet, no reuse after panic (including reset),
fresh-decoder recovery, ordinary-error recovery, constructor failure, and rejection of partial
standalone imports. AIFF truncations and header mutations run under `catch_unwind`; all fixtures
are generated in memory. Existing MP3, AIFF, FLAC and Vorbis tests cover the normal
audio paths with FFmpeg used only as an external fixture generator/oracle.

```sh
cargo test -p filmcraft-codecs --lib audio::panic_tests
FILMCRAFT_REQUIRE_ORACLES=1 cargo test -p filmcraft-codecs
cargo xtask ci
```
