//! Audio decoding with the Remade With Rust codecs, in place of symphonia (house code, Remade With
//! Rust swap; not upstream FilmCraft):
//!
//! * MP3 (MPEG-1/2/2.5 Layer III): `rusty_mp3`, packets and whole files (a file is trimmed by its
//!   LAME/Xing tag, the gapless trim symphonia applied with `enable_gapless`);
//! * FLAC: `rusty_flac`, packets (MP4 `dfLa`, Matroska) and whole files, native or in Ogg;
//! * Vorbis: `rusty_vorbis`, packets (Ogg, Matroska), handed out per packet as the Vorbis I spec
//!   (and symphonia, and FFmpeg) count them, so they line up with container timestamps;
//! * AAC object types FilmCraft's own decoder doesn't take: `rusty_aac`;
//! * ALAC: craft-audio's decoder (upstream's port of Apple's reference). There is no house ALAC
//!   decoder yet; it is the one format here not on a Remade With Rust codec;
//! * AIFF and AIFF-C (PCM, `sowt`, `twos`, `fl32`/`fl64`, A-law and µ-law): read here.
//!
//! Every decoder produces planar `f32` at full scale, as symphonia's did, and non-finite samples
//! become 0. A decoder that panics is quarantined (see [`Quarantined`]): it is never called again
//! until its owner makes a new one.

use crate::{CodecError, Result};

/// The compressed codecs [`crate::audio::PacketDecoder::new`] takes (it used to take a symphonia
/// codec type).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    /// MPEG audio Layer III.
    Mp3,
    /// FLAC frames; `extra` is the 34-byte STREAMINFO body.
    Flac,
    /// Vorbis packets; `extra` is the identification header followed by the setup header, or
    /// the three headers in Xiph lacing.
    Vorbis,
    /// ALAC; `extra` is the magic cookie (`alac` box body or ALACSpecificConfig).
    Alac,
    /// AAC of any object type; `extra` is the AudioSpecificConfig.
    Aac,
}

/// One packet decoder.
pub(crate) trait HouseDecoder: Send {
    /// Decode one packet into planar channels.
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<Vec<f32>>>;
    /// Forget the stream state (after a seek).
    fn reset(&mut self);
}

fn finite(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

fn planar_from_interleaved(s: &[f32], ch: usize) -> Vec<Vec<f32>> {
    let ch = ch.max(1);
    let mut out = vec![Vec::with_capacity(s.len() / ch); ch];
    for frame in s.chunks_exact(ch) {
        for (o, &x) in out.iter_mut().zip(frame) {
            o.push(finite(x));
        }
    }
    out
}

pub(crate) fn audio_panic(operation: &str) -> CodecError {
    CodecError::Decode(format!("audio decoder panicked while {operation}; reopen the media to retry"))
}

/// A decoder that unwound may have partially changed its state. Keep it quarantined, including
/// across seeks, until its owner creates a fresh decoder. Ordinary decode errors remain retryable.
pub(crate) struct Quarantined {
    pub(crate) dec: Box<dyn HouseDecoder>,
    pub(crate) failed: bool,
}

impl Quarantined {
    pub(crate) fn new(dec: Box<dyn HouseDecoder>) -> Self {
        Self { dec, failed: false }
    }

    pub(crate) fn decode(&mut self, data: &[u8]) -> Result<Vec<Vec<f32>>> {
        if self.failed {
            return Err(CodecError::Decode("audio decoder is unavailable after a panic; reopen the media to retry".into()));
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dec.decode(data))) {
            Ok(r) => r,
            Err(_) => {
                self.failed = true;
                Err(audio_panic("decoding a packet"))
            }
        }
    }

    pub(crate) fn reset(&mut self) {
        if self.failed {
            return;
        }
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dec.reset())).is_err() {
            self.failed = true;
            log::error!("{}", audio_panic("resetting"));
        }
    }
}

/// A decoder for `codec`, configured by `extra` (see [`AudioCodec`]).
pub(crate) fn packet_decoder(codec: AudioCodec, extra: Option<&[u8]>) -> Result<Box<dyn HouseDecoder>> {
    let extra = extra.unwrap_or_default();
    Ok(match codec {
        AudioCodec::Mp3 => Box::new(Mp3Packets::default()),
        AudioCodec::Flac => Box::new(FlacPackets::new(extra)?),
        AudioCodec::Vorbis => Box::new(VorbisPackets::new(extra)?),
        AudioCodec::Alac => Box::new(AlacPackets::new(extra)?),
        AudioCodec::Aac => Box::new(AacPackets::new(extra)?),
    })
}

// ---------------------------------------------------------------------------------------------
// MP3

#[derive(Default)]
struct Mp3Packets {
    dec: rusty_mp3::Mp3Decoder,
}

fn drain_mp3(dec: &mut rusty_mp3::Mp3Decoder, mut f: impl FnMut(&[f32], usize) -> Result<()>) -> Result<usize> {
    let mut frames = 0;
    loop {
        match dec.next_frame() {
            Ok(a) => {
                frames += 1;
                f(&a.samples, usize::from(a.channels))?;
            }
            Err(rusty_mp3::Error::Again | rusty_mp3::Error::Eof) => return Ok(frames),
            Err(e) => return Err(CodecError::Decode(format!("MP3: {e}"))),
        }
    }
}

impl HouseDecoder for Mp3Packets {
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<Vec<f32>>> {
        self.dec.push(packet);
        // A demuxer hands over whole frames, one packet each. rusty_mp3 1.2 frames raw bytes the
        // way rff-format-mp3 does and holds a frame until the header after it arrives; marking the
        // end of the data after each packet takes the packet's frame now (as the last frame of the
        // data), so a packet decodes to its own samples, in step with its timestamp, as with 1.0.
        self.dec.flush();
        let mut out: Vec<Vec<f32>> = Vec::new();
        let n = drain_mp3(&mut self.dec, |s, ch| {
            let p = planar_from_interleaved(s, ch);
            if out.is_empty() {
                out = p;
            } else if out.len() == p.len() {
                for (o, c) in out.iter_mut().zip(p) {
                    o.extend(c);
                }
            }
            Ok(())
        })?;
        if n == 0 && !packet.is_empty() {
            return Err(CodecError::Decode("MP3: no frame decoded from the packet".into()));
        }
        Ok(out)
    }
    fn reset(&mut self) {
        self.dec = rusty_mp3::Mp3Decoder::new();
    }
}

// ---------------------------------------------------------------------------------------------
// FLAC

/// FLAC frames, each decoded behind a copy of the stream's STREAMINFO.
struct FlacPackets {
    prefix: Vec<u8>,
    scratch: Vec<u8>,
    chans: Vec<Vec<i32>>,
    scale: f32,
}

fn flac_scale(bits: u32) -> f32 {
    1.0 / (1u64 << (bits.clamp(1, 32) - 1)) as f32
}

/// Bits per sample from a 34-byte STREAMINFO body.
fn streaminfo_bits(si: &[u8]) -> Option<u32> {
    Some(((u32::from(*si.get(12)?) & 1) << 4 | u32::from(*si.get(13)?) >> 4) + 1)
}

impl FlacPackets {
    fn new(streaminfo: &[u8]) -> Result<Self> {
        let si = streaminfo.get(..34).ok_or_else(|| CodecError::Unsupported("FLAC: no STREAMINFO".into()))?;
        let bits = streaminfo_bits(si).unwrap_or(16);
        Ok(Self { prefix: [&b"fLaC\x80\0\0\x22"[..], si].concat(), scratch: Vec::new(), chans: Vec::new(), scale: flac_scale(bits) })
    }
}

impl HouseDecoder for FlacPackets {
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<Vec<f32>>> {
        self.scratch.clear();
        self.scratch.extend_from_slice(&self.prefix);
        self.scratch.extend_from_slice(packet);
        let chans = &mut self.chans;
        let n = rusty_flac::Decoder::new(&self.scratch)
            .and_then(|mut d| {
                chans.resize_with(d.streaminfo().channels as usize, Vec::new);
                chans.iter_mut().for_each(Vec::clear);
                d.next_frame(chans)
            })
            .map_err(|e| CodecError::Decode(format!("FLAC: {e}")))?;
        let n = n.ok_or_else(|| CodecError::Decode("FLAC: no frame in the packet".into()))?;
        let scale = self.scale;
        Ok(self.chans.iter().map(|c| c.iter().take(n).map(|&x| x as f32 * scale).collect()).collect())
    }
    fn reset(&mut self) {}
}

/// A whole FLAC stream starting at `b[0]` (`fLaC`), as symphonia read it: frames that fail their
/// checks are skipped and decoding carries on from the next frame header. (sample rate, bits per
/// sample, planar samples).
pub(crate) fn decode_flac_file(b: &[u8]) -> Result<(u32, u32, Vec<Vec<f32>>)> {
    let mut dec = rusty_flac::Decoder::new(b).map_err(|e| CodecError::Unsupported(format!("FLAC: {e}")))?;
    let info = dec.streaminfo().clone();
    let scale = flac_scale(info.bits_per_sample);
    let mut sink = Sink::default();
    let mut chans: Vec<Vec<i32>> = vec![Vec::new(); info.channels as usize];
    loop {
        chans.iter_mut().for_each(Vec::clear);
        match dec.next_frame(&mut chans) {
            Ok(Some(n)) => sink.planar_i32(&chans, n, scale)?,
            Ok(None) => break,
            Err(_) if sink.frames == 0 => break,
            Err(_) => {
                recover_flac(b, &info, &mut sink)?;
                break;
            }
        }
    }
    Ok((info.sample_rate, info.bits_per_sample, sink.into_planar()))
}

/// After a frame that fails its checks, skip it and decode the frames after it, each found by its
/// header (sync code and CRC-8) and decoded on its own behind a copy of STREAMINFO; a candidate
/// that is really frame data merges into the frame before it. (SoundCraft's house reader.)
fn recover_flac(data: &[u8], info: &rusty_flac::StreamInfo, sink: &mut Sink) -> Result<()> {
    let (Some(start), Some(streaminfo)) = (flac_audio_start(data, 0), data.get(8..42)) else { return Ok(()) };
    let prefix = [&b"fLaC\x80\0\0\x22"[..], streaminfo].concat();
    let fixed = (info.min_block_size == info.max_block_size).then_some(u64::from(info.max_block_size));
    let region = data.get(start..).unwrap_or_default();
    let starts: Vec<(usize, u64)> = (0..region.len().saturating_sub(1))
        .filter(|&p| region.get(p) == Some(&0xFF) && region.get(p + 1).is_some_and(|&x| x & 0xFE == 0xF8))
        .filter_map(|p| flac_frame_position(region.get(p..)?, fixed).map(|at| (p, at)))
        .collect();
    let decoded = sink.frames as u64;
    let mut i = starts.iter().position(|&(_, at)| at >= decoded).unwrap_or(starts.len());
    let scale = flac_scale(info.bits_per_sample);
    let mut chans: Vec<Vec<i32>> = Vec::new();
    let mut frame = Vec::new();
    while let Some(&(p, _)) = starts.get(i) {
        let mut next = i + 1;
        loop {
            let end = starts.get(next).map_or(region.len(), |&(q, _)| q);
            frame.clear();
            frame.extend_from_slice(&prefix);
            frame.extend_from_slice(region.get(p..end).unwrap_or_default());
            let result = rusty_flac::Decoder::new(&frame).and_then(|mut d| {
                chans.resize_with(d.streaminfo().channels as usize, Vec::new);
                chans.iter_mut().for_each(Vec::clear);
                d.next_frame(&mut chans)
            });
            match result {
                Ok(Some(n)) => {
                    sink.planar_i32(&chans, n, scale)?;
                    i = next;
                    break;
                }
                Err(_) if next < starts.len() && next - i < 8 => next += 1,
                Ok(None) => {
                    i = next;
                    break;
                }
                Err(_) => {
                    i += 1;
                    break;
                }
            }
        }
    }
    Ok(())
}

/// The first sample of the FLAC frame whose header starts `b`, if the header is valid.
fn flac_frame_position(b: &[u8], fixed: Option<u64>) -> Option<u64> {
    let (b1, b2, b3) = (*b.get(1)?, *b.get(2)?, *b.get(3)?);
    if b2 >> 4 == 0 || b2 & 0xF == 15 || b3 >> 4 > 10 || (b3 >> 1) & 7 == 3 || b3 & 1 != 0 {
        return None;
    }
    let first = *b.get(4)?;
    let extra = first.leading_ones() as usize;
    if extra == 1 || extra > 7 {
        return None;
    }
    let mut number = u64::from(first & (0x7F >> extra.max(1)));
    let mut p = 5;
    for _ in 1..extra.max(1) {
        let x = *b.get(p)?;
        if x & 0xC0 != 0x80 {
            return None;
        }
        number = number << 6 | u64::from(x & 0x3F);
        p += 1;
    }
    p += match b2 >> 4 {
        6 => 1,
        7 => 2,
        _ => 0,
    };
    p += match b2 & 0xF {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };
    let crc = b.get(..p)?.iter().fold(0u8, |c, &x| (0..8).fold(c ^ x, |c, _| if c & 0x80 != 0 { c << 1 ^ 0x07 } else { c << 1 }));
    if *b.get(p)? != crc {
        return None;
    }
    Some(if b1 & 1 == 1 { number } else { number.saturating_mul(fixed.unwrap_or(4096)) })
}

fn be_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn be_u16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

/// Where the audio frames of the FLAC stream at `at` start: after its last metadata block.
fn flac_audio_start(b: &[u8], at: usize) -> Option<usize> {
    let mut pos = at.checked_add(4)?;
    loop {
        let head = be_u32(b, pos)?;
        pos = pos.checked_add(4 + (head & 0x00ff_ffff) as usize)?;
        if head >> 31 == 1 {
            return Some(pos);
        }
    }
}

/// FLAC in Ogg (the FLAC-to-Ogg mapping): the first packet carries `\x7FFLAC`, the mapping
/// version, the header count and `fLaC` with STREAMINFO; the metadata packets follow; every
/// packet after them is one FLAC frame. (sample rate, bits per sample, planar samples).
pub(crate) fn decode_ogg_flac(b: &[u8]) -> Result<(u32, u32, Vec<Vec<f32>>)> {
    let packets = ogg_packets(b);
    let first = packets.first().ok_or_else(|| CodecError::Unsupported("Ogg: no packets".into()))?;
    if first.get(..5) != Some(b"\x7FFLAC".as_slice()) || first.get(9..13) != Some(b"fLaC".as_slice()) {
        return Err(CodecError::Unsupported("Ogg: not FLAC".into()));
    }
    let si = first.get(17..51).ok_or_else(|| CodecError::Decode("Ogg FLAC: STREAMINFO cut short".into()))?;
    let rate = (u32::from(si[10]) << 12) | (u32::from(si[11]) << 4) | (u32::from(si[12]) >> 4);
    let bits = streaminfo_bits(si).unwrap_or(16);
    let mut dec = FlacPackets::new(si)?;
    let mut sink = Sink::default();
    // metadata packets start with a block header; audio packets with a frame sync code
    for p in packets.iter().skip(1).filter(|p| p.first() == Some(&0xFF) && p.get(1).is_some_and(|&x| x & 0xFE == 0xF8)) {
        if let Ok(chans) = dec.decode(p) {
            let n = chans.first().map_or(0, Vec::len);
            sink.planar_f32(chans, n)?;
        }
    }
    Ok((rate, bits, sink.into_planar()))
}

/// The packets of the first logical stream of an Ogg file, put together across pages. A page
/// that fails its CRC is skipped (and the packet running through it dropped), as libogg does.
pub(crate) fn ogg_packets(b: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut cur: Vec<u8> = Vec::new();
    let mut serial = None;
    let mut pos = 0usize;
    while let Some(rel) = b.get(pos..).and_then(|s| s.windows(4).position(|w| w == b"OggS")) {
        let start = pos + rel;
        let page = &b[start..];
        let Some(&nseg) = page.get(26) else { break };
        let Some(lacing) = page.get(27..27 + usize::from(nseg)) else { break };
        let body_len: usize = lacing.iter().map(|&l| usize::from(l)).sum();
        let len = 27 + lacing.len() + body_len;
        let Some(whole) = page.get(..len) else { break };
        if !ogg_crc_ok(whole) {
            cur.clear();
            pos = start + 4;
            continue;
        }
        let id = u32::from_le_bytes([page[14], page[15], page[16], page[17]]);
        if *serial.get_or_insert(id) != id {
            pos = start + len;
            continue;
        }
        if page[5] & 1 == 0 {
            cur.clear(); // not a continuation: anything pending was cut off
        }
        let mut at = 27 + lacing.len();
        for &l in lacing {
            cur.extend_from_slice(&whole[at..at + usize::from(l)]);
            at += usize::from(l);
            if l < 255 {
                out.push(std::mem::take(&mut cur));
            }
        }
        pos = start + len;
    }
    out
}

fn ogg_crc_ok(page: &[u8]) -> bool {
    let Some(stored) = page.get(22..26).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])) else { return false };
    let mut crc = 0u32;
    for (i, &x) in page.iter().enumerate() {
        let x = if (22..26).contains(&i) { 0 } else { x };
        crc ^= u32::from(x) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 { (crc << 1) ^ 0x04C1_1DB7 } else { crc << 1 };
        }
    }
    crc == stored
}

// ---------------------------------------------------------------------------------------------
// Vorbis

/// `rusty_vorbis`, handing out `(previous blocksize + blocksize) / 4` frames per packet (nothing
/// for the first one after a reset), as symphonia's and FFmpeg's decoders do: rusty_vorbis hands a
/// long block's fully overlapped tail out one packet early when a short block follows, so its
/// output is held back here until the spec's count is due. Channels come out in WAV order, as
/// FilmCraft's Opus does (Vorbis I §4.3.9 order → L R C LFE back… side…).
struct VorbisPackets {
    dec: rusty_vorbis::decode::Decoder,
    pending: Vec<Vec<f32>>,
    prev: Option<usize>,
    order: Option<&'static [usize]>,
}

/// The three Vorbis headers from `extra`: Xiph lacing (`2`, then two lengths), the three headers
/// as length-prefixed blobs, or identification + setup back to back (what FilmCraft passed
/// symphonia; a minimal comment header is filled in).
fn vorbis_headers(extra: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    if extra.first() == Some(&2) && extra.get(1..7) != Some(b"vorbis".as_slice()) {
        let mut p = 1;
        let mut lens = [0usize; 2];
        for l in &mut lens {
            loop {
                let x = *extra.get(p)?;
                p += 1;
                *l += usize::from(x);
                if x < 255 {
                    break;
                }
            }
        }
        let a = extra.get(p..p + lens[0])?.to_vec();
        let b = extra.get(p + lens[0]..p + lens[0] + lens[1])?.to_vec();
        let c = extra.get(p + lens[0] + lens[1]..)?.to_vec();
        return Some((a, b, c));
    }
    if extra.get(..7) == Some(b"\x01vorbis".as_slice()) && extra.len() >= 30 {
        let ident = extra[..30].to_vec();
        let rest = &extra[30..];
        if rest.get(..7) == Some(b"\x03vorbis".as_slice()) {
            // ident + comment + setup: find the setup header
            let at = rest.windows(7).position(|w| w == b"\x05vorbis")?;
            return Some((ident, rest[..at].to_vec(), rest[at..].to_vec()));
        }
        let comment = b"\x03vorbis\x00\x00\x00\x00\x00\x00\x00\x00\x01".to_vec();
        return Some((ident, comment, rest.to_vec()));
    }
    None
}

impl VorbisPackets {
    fn new(extra: &[u8]) -> Result<Self> {
        let (ident, comment, setup) = vorbis_headers(extra).ok_or_else(|| CodecError::Unsupported("Vorbis: missing header packets".into()))?;
        let dec = rusty_vorbis::decode::Decoder::new(&ident, &comment, &setup).map_err(|e| CodecError::Unsupported(format!("Vorbis: {e}")))?;
        let ch = dec.channels();
        Ok(Self { pending: vec![Vec::new(); ch], prev: None, order: crate::audio::vorbis_order(ch), dec })
    }
}

impl HouseDecoder for VorbisPackets {
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<Vec<f32>>> {
        if packet.is_empty() {
            return Ok(vec![Vec::new(); self.pending.len()]);
        }
        let n = self.dec.decode(packet).map_err(|e| CodecError::Decode(format!("Vorbis: {e}")))?;
        let bs = self.dec.packet_blocksize(packet).map_err(|e| CodecError::Decode(format!("Vorbis: {e}")))?;
        for (c, p) in self.pending.iter_mut().enumerate() {
            p.extend(self.dec.channel(c).iter().take(n).map(|&x| finite(x)));
        }
        let due = match self.prev.replace(bs) {
            None => 0,
            Some(prev) => (prev + bs) / 4,
        };
        let take = due.min(self.pending.first().map_or(0, Vec::len));
        let out: Vec<Vec<f32>> = self.pending.iter_mut().map(|p| p.drain(..take).collect()).collect();
        Ok(crate::audio::reorder_channels(out, self.order))
    }
    fn reset(&mut self) {
        self.dec.reset();
        self.pending.iter_mut().for_each(Vec::clear);
        self.prev = None;
    }
}

// ---------------------------------------------------------------------------------------------
// ALAC (craft-audio: no house decoder yet)

struct AlacPackets {
    dec: craft_audio::alac::Decoder,
    cookie: Vec<u8>,
    scale: f32,
}

impl AlacPackets {
    fn new(cookie: &[u8]) -> Result<Self> {
        let dec = craft_audio::alac::Decoder::new(cookie).map_err(|e| CodecError::Unsupported(format!("ALAC: {e}")))?;
        let scale = flac_scale(dec.bit_depth());
        Ok(Self { dec, cookie: cookie.to_vec(), scale })
    }
}

impl HouseDecoder for AlacPackets {
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<Vec<f32>>> {
        let chans = self.dec.decode(packet).map_err(|e| CodecError::Decode(format!("ALAC: {e}")))?;
        let scale = self.scale;
        Ok(chans.iter().map(|c| c.iter().map(|&x| x as f32 * scale).collect()).collect())
    }
    fn reset(&mut self) {
        if let Ok(d) = craft_audio::alac::Decoder::new(&self.cookie) {
            self.dec = d;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// AAC (object types FilmCraft's own AAC-LC decoder doesn't take)

struct AacPackets {
    dec: rusty_aac::AacDecoder,
    asc: Vec<u8>,
}

impl AacPackets {
    fn new(asc: &[u8]) -> Result<Self> {
        let dec = rusty_aac::AacDecoder::with_config_bytes(asc).map_err(|e| CodecError::Unsupported(format!("AAC: {e}")))?;
        Ok(Self { dec, asc: asc.to_vec() })
    }
}

impl HouseDecoder for AacPackets {
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<Vec<f32>>> {
        match self.dec.decode(packet, None) {
            Ok(f) => Ok(planar_from_interleaved(&f.samples, usize::from(f.channels))),
            Err(rusty_aac::Error::Again) => Ok(Vec::new()),
            Err(e) => Err(CodecError::Decode(format!("AAC: {e}"))),
        }
    }
    fn reset(&mut self) {
        if let Ok(d) = rusty_aac::AacDecoder::with_config_bytes(&self.asc) {
            self.dec = d;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Whole files

/// Decoded audio as it arrives, planar, after dropping `skip` leading frames and keeping at most
/// `room` more (the gapless trims), within the decoded-sample budget.
#[derive(Default)]
struct Sink {
    planar: Vec<Vec<f32>>,
    frames: usize,
    skip: u64,
    room: Option<u64>,
}

impl Sink {
    fn take(&mut self, n: usize, ch: usize) -> Result<Option<(usize, usize)>> {
        if ch == 0 {
            return Ok(None);
        }
        if self.planar.is_empty() {
            self.planar = vec![Vec::new(); ch];
        }
        if self.planar.len() != ch {
            return Ok(None);
        }
        let n = n as u64;
        let lo = self.skip.min(n);
        self.skip -= lo;
        let mut hi = n;
        if let Some(room) = self.room.as_mut() {
            hi = lo + (*room).min(n - lo);
            *room -= hi - lo;
        }
        let add = (hi - lo) as usize;
        crate::audio::check_decoded_budget(self.frames.saturating_mul(ch), add.saturating_mul(ch))?;
        self.frames += add;
        Ok((hi > lo).then_some((lo as usize, hi as usize)))
    }

    fn interleaved(&mut self, s: &[f32], ch: usize) -> Result<()> {
        let n = s.len() / ch.max(1);
        let Some((lo, hi)) = self.take(n, ch)? else { return Ok(()) };
        let Some(block) = s.get(lo * ch..hi * ch) else { return Ok(()) };
        for (c, dst) in self.planar.iter_mut().enumerate().take(ch) {
            dst.extend(block.iter().skip(c).step_by(ch).map(|&x| finite(x)));
        }
        Ok(())
    }

    fn planar_i32(&mut self, chans: &[Vec<i32>], n: usize, scale: f32) -> Result<()> {
        let Some((lo, hi)) = self.take(n, chans.len())? else { return Ok(()) };
        for (dst, src) in self.planar.iter_mut().zip(chans) {
            if let Some(src) = src.get(lo..hi) {
                dst.extend(src.iter().map(|&x| x as f32 * scale));
            }
        }
        Ok(())
    }

    fn planar_f32(&mut self, chans: Vec<Vec<f32>>, n: usize) -> Result<()> {
        let Some((lo, hi)) = self.take(n, chans.len())? else { return Ok(()) };
        for (dst, src) in self.planar.iter_mut().zip(chans) {
            if let Some(src) = src.get(lo..hi) {
                dst.extend_from_slice(src);
            }
        }
        Ok(())
    }

    fn into_planar(self) -> Vec<Vec<f32>> {
        self.planar
    }
}

/// An MPEG audio frame header.
struct Mpeg {
    layer: u8,
    sample_rate: u32,
    has_crc: bool,
    frame_len: usize,
    spf: u64,
    side_info: usize,
}

fn mpeg_header(b: &[u8]) -> Option<Mpeg> {
    let h = be_u32(b, 0)?;
    if h >> 21 != 0x7ff {
        return None;
    }
    let version = (h >> 19) & 3;
    let layer = match (h >> 17) & 3 {
        1 => 3,
        2 => 2,
        3 => 1,
        _ => return None,
    };
    let (bitrate, rate) = ((h >> 12) & 0xf, (h >> 10) & 3);
    if version == 1 || bitrate == 0 || bitrate == 15 || rate == 3 {
        return None;
    }
    let mpeg1 = version == 3;
    let sample_rate = [44_100, 48_000, 32_000][rate as usize] >> if mpeg1 { 0 } else if version == 2 { 1 } else { 2 };
    let mono = (h >> 6) & 3 == 3;
    let padding = ((h >> 9) & 1) as usize;
    const L3_V1: [usize; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const L3_V2: [usize; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let kbps = *if mpeg1 { &L3_V1 } else { &L3_V2 }.get(bitrate as usize)?;
    let frame_len = if mpeg1 { 144_000 * kbps / sample_rate as usize } else { 72_000 * kbps / sample_rate as usize } + padding;
    Some(Mpeg {
        layer,
        sample_rate,
        has_crc: (h >> 16) & 1 == 0,
        frame_len,
        spf: if mpeg1 { 1152 } else { 576 },
        side_info: match (mpeg1, mono) {
            (true, true) => 17,
            (true, false) => 32,
            (false, true) => 9,
            (false, false) => 17,
        },
    })
}

struct Xing {
    frames: Option<u32>,
    delay: u32,
    padding: u32,
}

/// What a Xing/Info frame says, read as symphonia reads it (with its LAME extension).
fn xing(frame: &[u8], h: &Mpeg) -> Option<Xing> {
    if h.layer != 3 {
        return None;
    }
    let at = 4 + h.side_info;
    if frame.len() < at + 8 || !matches!(frame.get(at..at + 4), Some(b"Xing" | b"Info")) {
        return None;
    }
    if frame.get(4..at)?.iter().any(|&x| x != 0) {
        return None;
    }
    let flags = be_u32(frame, at + 4)?;
    let mut p = at + 8;
    let frames = if flags & 1 != 0 {
        p += 4;
        Some(be_u32(frame, p - 4)?)
    } else {
        None
    };
    for (bit, len) in [(2, 4), (4, 100), (8, 4)] {
        if flags & bit != 0 {
            p += len;
            frame.get(..p)?;
        }
    }
    let (mut delay, mut padding) = (0, 0);
    if let Some(lame) = frame.get(p..p + 24) {
        let trim = u32::from(*lame.get(21)?) << 16 | u32::from(*lame.get(22)?) << 8 | u32::from(*lame.get(23)?);
        let known = matches!(lame.get(..4), Some(b"LAME" | b"Lavf" | b"Lavc"));
        let (d, pad) = if known { (529 + (trim >> 12), (trim & 0xfff).saturating_sub(529)) } else { (0, 0) };
        let crc_ok = if frame.len() >= p + 36 && (h.has_crc || lame.get(..4) == Some(b"LAME")) {
            be_u16(frame, p + 34) == Some(crc16_arc(frame.get(..p + 34)?))
        } else {
            true
        };
        if crc_ok {
            (delay, padding) = (d, pad);
        }
    }
    Some(Xing { frames, delay, padding })
}

fn vbri_frames(frame: &[u8], h: &Mpeg) -> Option<u32> {
    (h.layer == 3 && frame.get(36..40) == Some(b"VBRI") && be_u16(frame, 40) == Some(1)).then(|| be_u32(frame, 50)).flatten()
}

fn crc16_arc(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |crc, &b| (0..8).fold(crc ^ u16::from(b), |c, _| if c & 1 != 0 { (c >> 1) ^ 0xa001 } else { c >> 1 }))
}

/// The first Layer III frame at or after `from`: a valid header followed by another valid header
/// (or the end of the data).
fn first_mp3_frame(b: &[u8], from: usize) -> Option<(usize, Mpeg)> {
    let mut p = from;
    while p + 4 <= b.len() {
        if let Some(h) = mpeg_header(&b[p..]).filter(|h| h.layer == 3 && h.frame_len > 4) {
            let next = p + h.frame_len;
            if next >= b.len() || mpeg_header(&b[next..]).is_some_and(|n| n.layer == 3 && n.sample_rate == h.sample_rate) {
                return Some((p, h));
            }
        }
        p += 1;
    }
    None
}

/// A whole MP3 file (after any ID3v2 tag) decoded by `rusty_mp3`, trimmed as symphonia trimmed it
/// with gapless on: a leading Xing/Info or VBRI frame is dropped, then the LAME tag's encoder delay
/// and padding, keeping the frame count the tag gives. (sample rate, planar samples).
pub(crate) fn decode_mp3_file(b: &[u8], id3: usize, gapless: bool) -> Result<(u32, Vec<Vec<f32>>)> {
    let (at, h) = first_mp3_frame(b, id3).ok_or_else(|| CodecError::Unsupported("MP3: no frame found".into()))?;
    let s = &b[at..];
    let frame = s.get(..h.frame_len.min(s.len())).unwrap_or_default();
    let (skip, keep) = match (xing(frame, &h), vbri_frames(frame, &h)) {
        (Some(x), _) => {
            let total = x.frames.map(|n| u64::from(n).saturating_mul(h.spf));
            let (delay, padding) = if gapless { (x.delay, x.padding) } else { (0, 0) };
            let keep = total.and_then(|t| t.checked_sub(u64::from(delay) + u64::from(padding)));
            (h.spf + u64::from(delay), if gapless { keep } else { None })
        }
        (None, Some(n)) => (h.spf, gapless.then(|| u64::from(n).saturating_mul(h.spf))),
        (None, None) => (0, None),
    };
    let mut sink = Sink { skip, room: keep, ..Sink::default() };
    let mut dec = rusty_mp3::Mp3Decoder::new();
    for chunk in s.chunks(64 * 1024) {
        dec.push(chunk);
        drain_mp3(&mut dec, |x, ch| sink.interleaved(x, ch))?;
    }
    dec.flush();
    drain_mp3(&mut dec, |x, ch| sink.interleaved(x, ch))?;
    Ok((h.sample_rate, sink.into_planar()))
}

/// What an AIFF / AIFF-C file holds, and its decoded samples.
pub(crate) struct Aiff {
    pub rate: u32,
    /// The codec name symphonia gave (`PCM_S16BE`, `PCM_ALAW`, …), as shown in media info.
    pub codec: &'static str,
    pub bits_per_sample: Option<u32>,
    pub samples: Vec<Vec<f32>>,
}

/// 80-bit IEEE 754 extended (AIFF's sample rate) as an integer, truncated as symphonia did.
fn extended_to_u32(b: &[u8]) -> u32 {
    let exp = (i32::from(b[0] & 0x7F) << 8 | i32::from(b[1])) - 16383;
    let mant = u64::from_be_bytes([b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9]]);
    if mant == 0 || !(0..=63).contains(&exp) {
        return 0;
    }
    let v = (mant as f64) * 2f64.powi(exp - 63);
    if b[0] & 0x80 != 0 { 0 } else { v.min(u32::MAX as f64) as u32 }
}

fn alaw(x: u8) -> i16 {
    let a = x ^ 0x55;
    let mut t = i16::from(a & 0x0F) << 4;
    let seg = (a & 0x70) >> 4;
    match seg {
        0 => t += 8,
        1 => t += 0x108,
        _ => {
            t += 0x108;
            t <<= seg - 1;
        }
    }
    if a & 0x80 != 0 { t } else { -t }
}

fn mulaw(x: u8) -> i16 {
    let u = !x;
    let mut t = (i16::from(u & 0x0F) << 3) + 0x84;
    t <<= (u & 0x70) >> 4;
    if u & 0x80 != 0 { 0x84 - t } else { t - 0x84 }
}

/// Packetization of AIFF sample data: symphonia read PCM in packets, and so does this reader, so a
/// damaged packet only costs its own frames.
const AIFF_PACKET_FRAMES: usize = 1152;

/// A PCM packet of AIFF sample data.
pub(crate) struct AiffPcm {
    kind: AiffKind,
    channels: usize,
}

#[derive(Clone, Copy)]
enum AiffKind {
    /// Signed big-endian integers of this many bytes.
    Be(usize),
    /// Signed little-endian 16-bit (`sowt`).
    Le16,
    F32,
    F64,
    Alaw,
    Mulaw,
}

impl AiffKind {
    fn width(self) -> usize {
        match self {
            AiffKind::Be(n) => n,
            AiffKind::Le16 => 2,
            AiffKind::F32 => 4,
            AiffKind::F64 => 8,
            AiffKind::Alaw | AiffKind::Mulaw => 1,
        }
    }
}

impl HouseDecoder for AiffPcm {
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<Vec<f32>>> {
        let w = self.kind.width();
        let ch = self.channels.max(1);
        let frames = packet.len() / (w * ch);
        let mut out = vec![Vec::with_capacity(frames); ch];
        for f in packet.chunks_exact(w * ch) {
            for (c, s) in f.chunks_exact(w).enumerate() {
                let v = match self.kind {
                    AiffKind::Be(1) => f32::from(s[0] as i8) / 128.0,
                    AiffKind::Be(2) => f32::from(i16::from_be_bytes([s[0], s[1]])) / 32768.0,
                    AiffKind::Be(3) => (i32::from_be_bytes([s[0], s[1], s[2], 0]) as f32) / 2_147_483_648.0,
                    AiffKind::Be(_) => (i32::from_be_bytes([s[0], s[1], s[2], s[3]]) as f32) / 2_147_483_648.0,
                    AiffKind::Le16 => f32::from(i16::from_le_bytes([s[0], s[1]])) / 32768.0,
                    AiffKind::F32 => finite(f32::from_be_bytes([s[0], s[1], s[2], s[3]])),
                    AiffKind::F64 => finite(f64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]) as f32),
                    AiffKind::Alaw => f32::from(alaw(s[0])) / 32768.0,
                    AiffKind::Mulaw => f32::from(mulaw(s[0])) / 32768.0,
                };
                out[c].push(v);
            }
        }
        Ok(out)
    }
    fn reset(&mut self) {}
}

/// An AIFF or AIFF-C file: the compression types symphonia read (none, `twos`, `sowt`,
/// `fl32`/`fl64`, A-law, µ-law), decoded through `wrap(decoder)` packet by packet; a packet that
/// fails is skipped, as before.
pub(crate) fn decode_aiff(b: &[u8], wrap: impl FnOnce(Box<dyn HouseDecoder>) -> Result<Quarantined>) -> Result<Aiff> {
    let unsupported = |m: &str| CodecError::Unsupported(format!("aiff: {m}"));
    if b.get(..4) != Some(b"FORM".as_slice()) {
        return Err(unsupported("missing FORM marker"));
    }
    let aifc = match b.get(8..12) {
        Some(b"AIFF") => false,
        Some(b"AIFC") => true,
        _ => return Err(unsupported("riff form is not supported")),
    };
    let mut pos = 12usize;
    let mut comm: Option<(usize, u32, AiffKind, &'static str, Option<u32>)> = None;
    let mut ssnd: Option<(usize, usize)> = None;
    while let Some(len) = be_u32(b, pos + 4) {
        let id = &b[pos..pos + 4];
        let body = pos + 8;
        let len = len as usize;
        let end = body.saturating_add(len).min(b.len());
        match id {
            b"COMM" => {
                let c = b.get(body..end).ok_or_else(|| unsupported("COMM cut short"))?;
                if c.len() < 18 {
                    return Err(unsupported("COMM cut short"));
                }
                let channels = usize::try_from(i16::from_be_bytes([c[0], c[1]])).map_err(|_| unsupported("bad channel count"))?;
                let bits = i16::from_be_bytes([c[6], c[7]]);
                let rate = extended_to_u32(&c[8..18]);
                let compression = if aifc { c.get(18..22).ok_or_else(|| unsupported("AIFC compression cut short"))? } else { b"NONE".as_slice() };
                let pcm = |bits: i16| match bits {
                    8 => Ok((AiffKind::Be(1), "PCM_S8")),
                    16 => Ok((AiffKind::Be(2), "PCM_S16BE")),
                    24 => Ok((AiffKind::Be(3), "PCM_S24BE")),
                    32 => Ok((AiffKind::Be(4), "PCM_S32BE")),
                    _ => Err(CodecError::Decode("aiff: bits per sample for pcm must be 8, 16, 24 or 32 bits".into())),
                };
                let (kind, codec, bps) = match compression {
                    b"none" | b"NONE" => {
                        let (k, n) = pcm(bits)?;
                        (k, n, Some(bits as u32))
                    }
                    b"twos" | b"TWOS" if bits == 16 => (AiffKind::Be(2), "PCM_S16BE", Some(16)),
                    b"sowt" | b"SOWT" if bits == 16 => (AiffKind::Le16, "PCM_S16LE", Some(16)),
                    b"fl32" if bits == 32 => (AiffKind::F32, "PCM_F32BE", None),
                    b"fl64" if bits == 64 => (AiffKind::F64, "PCM_F64BE", None),
                    b"alaw" | b"ALAW" => (AiffKind::Alaw, "PCM_ALAW", None),
                    b"ulaw" | b"ULAW" => (AiffKind::Mulaw, "PCM_MULAW", None),
                    b"twos" | b"TWOS" | b"sowt" | b"SOWT" | b"fl32" | b"fl64" => return Err(CodecError::Decode("aiff: bits per sample not supported for this compression".into())),
                    _ => return Err(unsupported("aifc: Compression type not implemented")),
                };
                if channels == 0 || channels > 32 {
                    return Err(unsupported("bad channel count"));
                }
                comm = Some((channels, rate, kind, codec, bps));
            }
            b"SSND" => {
                let offset = be_u32(b, body).unwrap_or(0) as usize;
                let block = be_u32(b, body + 4).unwrap_or(0);
                if offset != 0 || block != 0 {
                    return Err(unsupported("No support for AIFF block-aligned data"));
                }
                ssnd = Some((body + 8, end));
            }
            _ => {}
        }
        if ssnd.is_some() && comm.is_some() {
            break;
        }
        pos = body.saturating_add(len).saturating_add(len & 1);
        if pos >= b.len() {
            break;
        }
    }
    let (channels, rate, kind, codec, bits_per_sample) = comm.ok_or_else(|| unsupported("missing common chunk"))?;
    let (start, end) = ssnd.ok_or_else(|| unsupported("missing sound chunk"))?;
    let mut dec = wrap(Box::new(AiffPcm { kind, channels }))?;
    let packet = AIFF_PACKET_FRAMES * kind.width() * channels;
    let mut sink = Sink::default();
    for p in b.get(start..end).unwrap_or_default().chunks(packet) {
        let Ok(chans) = dec.decode(p) else {
            if dec.failed {
                return Err(audio_panic("decoding a packet"));
            }
            continue;
        };
        let n = chans.first().map_or(0, Vec::len);
        sink.planar_f32(chans, n)?;
    }
    Ok(Aiff { rate, codec, bits_per_sample, samples: sink.into_planar() })
}

// ---------------------------------------------------------------------------------------------
// Opus (rusty-opus)

/// An Opus stream's identification header (RFC 7845 §5.1), from Ogg's `OpusHead`, Matroska's
/// `CodecPrivate` or MP4's `dOps` box: the fields decoding needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpusHead {
    /// Output channel count (1..=255).
    pub channels: usize,
    /// Samples (at 48 kHz) to discard from the start of the decoded stream.
    pub pre_skip: u16,
    /// Sample rate of the original input (informational only).
    pub input_sample_rate: u32,
    /// Output gain in Q7.8 dB.
    pub output_gain: i16,
    /// Channel mapping family (0: mono/stereo, 1: Vorbis order surround, 255: unspecified order).
    pub mapping_family: u8,
    /// Number of elementary streams.
    pub streams: usize,
    /// Number of coupled (stereo) streams; these come first.
    pub coupled_streams: usize,
    /// Output channel → decoded channel index (255 = silence).
    pub mapping: Vec<u8>,
}

fn opus_err(m: &str) -> CodecError {
    CodecError::Unsupported(format!("Opus: {m}"))
}

impl OpusHead {
    /// A family-0 header for plain mono or stereo (no header present).
    pub fn simple(channels: usize) -> Result<OpusHead> {
        if !(1..=2).contains(&channels) {
            return Err(opus_err("family 0 supports 1 or 2 channels"));
        }
        Ok(OpusHead {
            channels,
            pre_skip: 0,
            input_sample_rate: 48_000,
            output_gain: 0,
            mapping_family: 0,
            streams: 1,
            coupled_streams: channels - 1,
            mapping: (0..channels as u8).collect(),
        })
    }

    /// An `OpusHead` packet (little-endian fields).
    pub fn parse(data: &[u8]) -> Result<OpusHead> {
        if data.len() < 19 || &data[..8] != b"OpusHead" {
            return Err(opus_err("missing OpusHead magic"));
        }
        if data[8] >> 4 != 0 {
            return Err(opus_err("OpusHead major version"));
        }
        Self::build(
            usize::from(data[9]),
            u16::from_le_bytes([data[10], data[11]]),
            u32::from_le_bytes([data[12], data[13], data[14], data[15]]),
            i16::from_le_bytes([data[16], data[17]]),
            data[18],
            &data[19..],
        )
    }

    /// The header as an `OpusHead` packet.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = b"OpusHead".to_vec();
        v.push(1);
        v.push(self.channels as u8);
        v.extend(self.pre_skip.to_le_bytes());
        v.extend(self.input_sample_rate.to_le_bytes());
        v.extend(self.output_gain.to_le_bytes());
        v.push(self.mapping_family);
        if self.mapping_family != 0 {
            v.push(self.streams as u8);
            v.push(self.coupled_streams as u8);
            v.extend(&self.mapping);
        }
        v
    }

    /// The payload of an ISO BMFF `dOps` box (big-endian fields).
    pub fn from_dops(data: &[u8]) -> Result<OpusHead> {
        if data.len() < 11 {
            return Err(opus_err("dOps too short"));
        }
        if data[0] != 0 {
            return Err(opus_err("dOps version"));
        }
        Self::build(
            usize::from(data[1]),
            u16::from_be_bytes([data[2], data[3]]),
            u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
            i16::from_be_bytes([data[8], data[9]]),
            data[10],
            &data[11..],
        )
    }

    fn build(channels: usize, pre_skip: u16, input_sample_rate: u32, output_gain: i16, family: u8, rest: &[u8]) -> Result<OpusHead> {
        if channels == 0 {
            return Err(opus_err("zero channels"));
        }
        if family == 0 {
            return Ok(OpusHead { output_gain, pre_skip, input_sample_rate, ..Self::simple(channels)? });
        }
        if family == 3 {
            return Err(opus_err("channel mapping family 3 (projection)"));
        }
        let cut = || opus_err("mapping table cut short");
        let streams = usize::from(*rest.first().ok_or_else(cut)?);
        let coupled_streams = usize::from(*rest.get(1).ok_or_else(cut)?);
        let mapping = rest.get(2..2 + channels).ok_or_else(cut)?.to_vec();
        if streams == 0 || coupled_streams > streams || streams + coupled_streams > 255 {
            return Err(opus_err("bad stream counts"));
        }
        if mapping.iter().any(|&m| m != 255 && usize::from(m) >= streams + coupled_streams) {
            return Err(opus_err("mapping beyond the decoded channels"));
        }
        Ok(OpusHead { channels, pre_skip, input_sample_rate, output_gain, mapping_family: family, streams, coupled_streams, mapping })
    }
}

/// Duration in 48 kHz samples of one frame of a packet with this TOC byte (RFC 6716 §3.1).
pub fn opus_frame_samples_48k(toc: u8) -> usize {
    let config = toc >> 3;
    match config {
        // SILK-only NB/MB/WB: 10, 20, 40, 60 ms
        0..=11 => [480, 960, 1920, 2880][usize::from(config & 3)],
        // Hybrid SWB/FB: 10, 20 ms
        12..=15 => [480, 960][usize::from(config & 1)],
        // CELT-only: 2.5, 5, 10, 20 ms
        _ => [120, 240, 480, 960][usize::from(config & 3)],
    }
}

/// The longest Opus packet, 120 ms at 48 kHz.
const OPUS_MAX_FRAME: usize = 5760;

enum OpusKind {
    Single(Box<rusty_opus::OpusDecoder>),
    Multi(Box<rusty_opus::multistream::OpusMSDecoder>),
}

/// Opus with `rusty-opus` (Remade With Rust) at 48 kHz: mono/stereo, and Vorbis-order surround
/// (mapping family 1, not used yet: see `Inner::OpusCraft`) when the header's stream layout is the
/// standard one `rusty-opus` builds.
/// Output is planar in the header's channel order, with the header's output gain applied. A
/// packet that doesn't decode is concealed (packet-loss concealment), keeping its timing.
pub(crate) struct OpusPackets {
    head: OpusHead,
    dec: OpusKind,
    buf: Vec<f32>,
    gain: f32,
    last_frame: usize,
}

impl OpusPackets {
    pub(crate) fn new(head: OpusHead) -> Result<Self> {
        let dec = Self::make(&head)?;
        let gain = if head.output_gain == 0 { 1.0 } else { 10f32.powf(f32::from(head.output_gain) / (20.0 * 256.0)) };
        Ok(Self { buf: vec![0.0; OPUS_MAX_FRAME * head.channels], head, dec, gain, last_frame: 960 })
    }

    fn make(head: &OpusHead) -> Result<OpusKind> {
        let e = |x: rusty_opus::Error| opus_err(&x.to_string());
        if head.mapping_family == 0 {
            return Ok(OpusKind::Single(Box::new(rusty_opus::OpusDecoder::new(48_000, head.channels).map_err(e)?)));
        }
        let layout = rusty_opus::multistream::ChannelLayout::surround(head.channels, i32::from(head.mapping_family)).map_err(e)?;
        if layout.nb_streams != head.streams || layout.nb_coupled_streams != head.coupled_streams || layout.mapping != head.mapping {
            return Err(opus_err("a multistream layout rusty-opus doesn't decode (non-standard stream mapping)"));
        }
        Ok(OpusKind::Multi(Box::new(rusty_opus::multistream::OpusMSDecoder::new(48_000, head.channels, i32::from(head.mapping_family)).map_err(e)?)))
    }

    /// The header this decoder was made from.
    pub(crate) fn head(&self) -> &OpusHead {
        &self.head
    }

    fn run(&mut self, data: &[u8], frame: usize) -> std::result::Result<usize, rusty_opus::Error> {
        match &mut self.dec {
            OpusKind::Single(d) => d.decode(data, frame, &mut self.buf),
            OpusKind::Multi(d) => d.decode(data, frame, &mut self.buf),
        }
    }
}

impl HouseDecoder for OpusPackets {
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<Vec<f32>>> {
        let n = match self.run(packet, OPUS_MAX_FRAME) {
            Ok(n) => n,
            // concealed like a lost packet (keeps timing and decoder state)
            Err(_) => {
                let frame = self.last_frame;
                self.run(&[], frame).map_err(|e| CodecError::Decode(format!("Opus: {e}")))?
            }
        };
        self.last_frame = n.max(120);
        let ch = self.head.channels;
        let mut out = planar_from_interleaved(self.buf.get(..n * ch).unwrap_or_default(), ch);
        if self.gain != 1.0 {
            out.iter_mut().flatten().for_each(|x| *x *= self.gain);
        }
        Ok(out)
    }
    fn reset(&mut self) {
        if let Ok(d) = Self::make(&self.head) {
            self.dec = d;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// AAC (rusty_aac), FilmCraft's AAC decoder since the house swap

/// AAC of every object type rusty_aac reads (LC, HE-AAC v1/v2 with full SBR and PS, LD/ELD core),
/// configured by the AudioSpecificConfig. Output comes at the stream's output rate (twice the
/// core rate for HE-AAC), in WAV/SMPTE channel order (rusty_aac follows FFmpeg's layouts).
pub(crate) fn aac_decoder(asc: &[u8]) -> Result<rusty_aac::AacDecoder> {
    rusty_aac::AacDecoder::with_config_bytes(asc).map_err(|e| CodecError::Unsupported(format!("AAC: {e}")))
}

/// One AAC access unit decoded to planar samples, and the rate rusty_aac reported.
pub(crate) fn aac_decode(dec: &mut rusty_aac::AacDecoder, au: &[u8]) -> Result<(Vec<Vec<f32>>, u32)> {
    match dec.decode(au, None) {
        Ok(f) => {
            let mut out = planar_from_interleaved(&f.samples, usize::from(f.channels));
            // rusty_aac's silence is -0.0 where craft-audio's was +0.0; adding +0.0 turns -0.0
            // into +0.0 and leaves every other value as it is.
            out.iter_mut().flatten().for_each(|x| *x += 0.0);
            Ok((out, f.sample_rate))
        }
        // an empty access unit (rusty_aac asks for the next one) can't decode
        Err(rusty_aac::Error::Again) => Err(CodecError::Decode("AAC: empty access unit".into())),
        Err(e) => Err(CodecError::Decode(format!("AAC: {e}"))),
    }
}
