//! Ogg demuxing with `rff-format-ogg` (Remade With Rust), in place of craft-media's Ogg reader
//! (house swap; not upstream FilmCraft). The demuxer reads the pages once; this module keeps the
//! chosen Opus or Vorbis stream's packets with what FilmCraft's Ogg source needs of each: the
//! granule position of a packet that completes a page, and whether that page ends the stream.
//! [`OpusTiming`] is upstream's RFC 7845 timing (craft-media's, MIT OR Apache-2.0, by the ArtCraft
//! team), moved here unchanged.
//!
//! rff-format-ogg checks every page's CRC: a damaged page and the packets running through it are
//! dropped, as libogg and FFmpeg drop them, and a damaged page among the stream's headers fails the
//! open. A chained file continues with the next link of the same codec.

use std::io::Cursor;

use rff_core::{CodecId, Error as RffError};
use rff_format::FormatRegistry;

use crate::{CodecError, Result};

/// The codecs FilmCraft decodes from Ogg.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Opus,
    Vorbis,
}

impl Codec {
    /// The codec's name, as probe shows it.
    pub fn name(self) -> &'static str {
        match self {
            Codec::Opus => "Opus",
            Codec::Vorbis => "Vorbis",
        }
    }
}

/// One audio packet of a stream.
#[derive(Debug, Clone)]
pub struct Packet {
    pub data: Vec<u8>,
    /// The page's granule position, on the packet that completes the page.
    pub granule: Option<i64>,
    /// The packet completes the page that ends the stream.
    pub eos: bool,
}

/// The Opus or Vorbis stream of an Ogg file.
#[derive(Debug, Clone)]
pub struct Stream {
    /// The logical stream's serial number.
    pub serial: u32,
    /// Pages of the stream in the file.
    pub pages: u32,
    pub codec: Codec,
    /// The codec headers: `OpusHead` for Opus; identification, comment and setup for Vorbis.
    pub headers: Vec<Vec<u8>>,
    pub packets: Vec<Packet>,
    /// The last granule position seen.
    pub last_granule: Option<i64>,
    /// A page ended the stream.
    pub saw_eos: bool,
}

/// A demuxed Ogg file: the first Opus or Vorbis stream (other streams are not exposed).
#[derive(Debug, Clone)]
pub struct OggFile {
    pub streams: Vec<Stream>,
    pub warnings: Vec<String>,
}

impl OggFile {
    /// Packet `i` of stream `s`.
    pub fn read_packet(&self, s: usize, i: usize) -> Result<&[u8]> {
        self.streams.get(s).and_then(|st| st.packets.get(i)).map(|p| p.data.as_slice()).ok_or_else(|| CodecError::Container("Ogg: packet out of range".into()))
    }
}

/// Whether `head` starts like an Ogg page.
pub fn sniff(head: &[u8]) -> bool {
    head.starts_with(b"OggS")
}

fn rff(e: RffError) -> CodecError {
    CodecError::Container(format!("Ogg: {e}"))
}

/// Length-prefixed (`u32` little-endian + bytes) header blobs, as rff-format-ogg packs Vorbis's.
fn unpack_headers(mut b: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(len) = b.get(..4).map(|l| u32::from_le_bytes([l[0], l[1], l[2], l[3]]) as usize) {
        let Some(h) = b.get(4..4 + len) else { break };
        out.push(h.to_vec());
        b = &b[4 + len..];
    }
    out
}

/// Where an Ogg file's pages end once a final page cut short by the end of the file is left out,
/// as craft-media and FFmpeg leave it out (`rff-format-ogg` returns such a page clamped, with the
/// granule of the whole page). Pages are stepped over by their lengths; where a page doesn't start,
/// the next `OggS` is looked for, as the demuxer resyncs after a damaged page. Only a page that
/// runs past the end of the file, with no `OggS` after its own, is cut. (SoundCraft's house reader.)
fn whole_len(b: &[u8]) -> usize {
    let next_page = |from: usize| b.get(from..).and_then(|s| s.windows(4).position(|w| w == b"OggS")).map(|i| from + i);
    let mut pos = 0usize;
    while let Some(start) = next_page(pos) {
        let page = b.get(start..).unwrap_or_default();
        let len = page.get(26).and_then(|&n| page.get(27..27 + usize::from(n))).map(|lacing| 27 + lacing.len() + lacing.iter().map(|&l| usize::from(l)).sum::<usize>());
        match len {
            Some(len) if len <= page.len() => pos = start + len,
            _ => return if next_page(start + 4).is_some() { b.len() } else { start },
        }
    }
    b.len()
}

/// Demux `bytes` (a whole Ogg file).
pub fn open(bytes: &[u8]) -> Result<OggFile> {
    let bytes = bytes.get(..whole_len(bytes)).unwrap_or(bytes);
    let mut formats = FormatRegistry::new();
    rff_format_ogg::register(&mut formats);
    let mut demux = formats.open_demuxer("ogg", Box::new(Cursor::new(bytes.to_vec()))).map_err(rff)?;
    let streams = demux.read_header().map_err(rff)?;
    let st = streams.first().ok_or_else(|| CodecError::Unsupported("Ogg: no Opus or Vorbis stream".into()))?;
    let (codec, headers) = match st.codec_id {
        CodecId::Opus => (Codec::Opus, vec![st.extradata.clone()]),
        CodecId::Vorbis => (Codec::Vorbis, unpack_headers(&st.extradata)),
        other => return Err(CodecError::Unsupported(format!("Ogg: {other:?}"))),
    };
    let mut packets = Vec::new();
    let mut warnings = Vec::new();
    let (mut last_granule, mut saw_eos) = (None, false);
    loop {
        match demux.read_packet() {
            Ok(p) => {
                if p.end_position.is_some() {
                    last_granule = p.end_position;
                }
                saw_eos |= p.flags.end_of_stream;
                packets.push(Packet { data: p.data, granule: p.end_position, eos: p.flags.end_of_stream });
            }
            Err(RffError::Eof) => break,
            Err(e) => {
                warnings.push(format!("stopped reading after {} packets: {e}", packets.len()));
                break;
            }
        }
    }
    let (serial, pages) = serial_and_pages(bytes, codec);
    Ok(OggFile { streams: vec![Stream { serial, pages, codec, headers, packets, last_granule, saw_eos }], warnings })
}

/// The serial number of the stream whose first page starts with `codec`'s identification header,
/// and how many pages carry it (walked by their lengths; where a page doesn't start, the next
/// capture pattern is looked for). For probe's report only.
fn serial_and_pages(b: &[u8], codec: Codec) -> (u32, u32) {
    let magic: &[u8] = match codec {
        Codec::Opus => b"OpusHead",
        Codec::Vorbis => b"\x01vorbis",
    };
    let (mut serial, mut pages, mut pos) = (None::<u32>, 0u32, 0usize);
    while let Some(rel) = b.get(pos..).and_then(|s| s.windows(4).position(|w| w == b"OggS")) {
        let start = pos + rel;
        let page = &b[start..];
        let Some(&n) = page.get(26) else { break };
        let Some(lacing) = page.get(27..27 + usize::from(n)) else { break };
        let len = 27 + lacing.len() + lacing.iter().map(|&l| usize::from(l)).sum::<usize>();
        let id = u32::from_le_bytes([page[14], page[15], page[16], page[17]]);
        if serial.is_none() && page[5] & 2 != 0 && page.get(27 + lacing.len()..).is_some_and(|body| body.starts_with(magic)) {
            serial = Some(id);
        }
        if serial == Some(id) {
            pages += 1;
        }
        pos = if len <= page.len() { start + len } else { start + 4 };
    }
    (serial.unwrap_or(0), pages)
}

/// Duration of an Opus packet in 48 kHz samples from its TOC (RFC 6716 §3.1); `None` if invalid.
pub fn opus_packet_samples(data: &[u8]) -> Option<u32> {
    let toc = *data.first()?;
    let frame = crate::house_audio::opus_frame_samples_48k(toc) as u32;
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => u32::from(*data.get(1)? & 0x3F),
    };
    let n = frame * frames;
    (n > 0 && n <= 5760).then_some(n)
}

/// RFC 7845 §4 timing of an Opus stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpusTiming {
    /// Samples to drop at the start (the `OpusHead` pre-skip).
    pub pre_skip: u32,
    /// Start of each packet's decoded output in output samples (48 kHz): 0 is the first sample
    /// after the pre-skip; the pre-skip samples have negative positions.
    pub starts: Vec<i64>,
    /// Decoded samples of each packet.
    pub durations: Vec<u32>,
    /// Playable samples (end trimming applied).
    pub total: i64,
}

/// Largest granule position [`OpusTiming::of`] trusts: 2^62 samples at 48 kHz is about 3 million years.
pub const MAX_OPUS_GRANULE: i64 = 1 << 62;

impl OpusTiming {
    /// Timing of the Opus stream `stream` (`pre_skip` from its `OpusHead`).
    ///
    /// A granule position outside `0..=MAX_OPUS_GRANULE` (a negative value other than -1, or an
    /// absurdly large one) is treated like a missing granule: the page's packets continue from the
    /// previous position instead of jumping to a nonsense one.
    pub fn of(stream: &Stream, pre_skip: u32) -> OpusTiming {
        let durations: Vec<u32> = stream.packets.iter().map(|p| opus_packet_samples(&p.data).unwrap_or(0)).collect();
        let n = durations.len();
        let mut ends: Vec<Option<i64>> = vec![None; n];
        let mut i = 0;
        let mut cursor: Option<i64> = None;
        let mut trimmed_end: Option<i64> = None;
        let granule_of = |k: usize| stream.packets.get(k).and_then(|p| p.granule).filter(|g| (0..=MAX_OPUS_GRANULE).contains(g));
        while i < n {
            // packets completing on the same page: i..j, the last carries the page granule
            let mut j = i;
            while j < n && granule_of(j).is_none() {
                j += 1;
            }
            if j == n {
                // trailing packets without a granule (truncated file): continue from the cursor
                let mut c = cursor.unwrap_or(0);
                for k in i..n {
                    c = c.saturating_add(i64::from(durations[k]));
                    ends[k] = Some(c);
                }
                cursor = Some(c);
                break;
            }
            let Some(g) = granule_of(j) else { break };
            let sum = durations[i..=j].iter().fold(0i64, |a, &d| a.saturating_add(i64::from(d)));
            let eos = stream.packets[j].eos;
            let end = match cursor.map(|c| c.saturating_add(sum)) {
                // end trimming on the last page (RFC 7845 §4.5): keep the forward positions
                Some(f) if eos && g < f => {
                    trimmed_end = Some(g);
                    f
                }
                Some(f) if f == g => f,
                // the only page with audio is also the last: its packets start at 0 and the
                // shortfall is trimmed at the end (RFC 7845 §4.5)
                None if eos && g < sum => {
                    trimmed_end = Some(g);
                    sum
                }
                // first page, or a discontinuity: trust the granule
                _ => g,
            };
            let mut e = end;
            for k in (i..=j).rev() {
                ends[k] = Some(e);
                e = e.saturating_sub(i64::from(durations[k]));
            }
            cursor = Some(end);
            i = j + 1;
        }
        let raw_starts: Vec<i64> = ends.iter().zip(&durations).map(|(e, &d)| e.unwrap_or(0).saturating_sub(i64::from(d))).collect();
        let base = raw_starts.first().copied().unwrap_or(0).max(0);
        let shift = base.saturating_add(i64::from(pre_skip));
        let starts: Vec<i64> = raw_starts.iter().map(|s| s.saturating_sub(shift)).collect();
        let end_all = trimmed_end.or(cursor).unwrap_or(0);
        let total = end_all.saturating_sub(shift).max(0);
        OpusTiming { pre_skip, starts, durations, total }
    }
}

/// Vorbis identification header fields (Vorbis I §4.2.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VorbisInfo {
    pub channels: u8,
    pub sample_rate: u32,
}

impl VorbisInfo {
    /// Reads the Vorbis identification header; `None` when it is not one.
    pub fn parse(h: &[u8]) -> Option<VorbisInfo> {
        if h.len() < 30 || !h.starts_with(b"\x01vorbis") {
            return None;
        }
        Some(VorbisInfo { channels: h[11], sample_rate: u32::from_le_bytes([h[12], h[13], h[14], h[15]]) })
    }
}
