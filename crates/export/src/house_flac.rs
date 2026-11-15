//! FLAC encoding with `rusty_flac` 0.5 (Remade With Rust), in place of craft-audio's encoder (house
//! swap; not upstream FilmCraft). The shape is the one export used with craft-audio: a stream
//! header written first, frames as samples arrive (one per 4096-sample block; the encoder holds
//! about one block per channel however long the export), a shorter last frame, then the final
//! STREAMINFO (sizes, total samples, MD5) written over [`STREAMINFO_OFFSET`] or into the MP4/MOV
//! sample entry.
//!
//! Differences from craft-audio's encoder, none of which a decoder sees: no VORBIS_COMMENT block
//! naming the encoder (the header is `fLaC` and STREAMINFO only), and the frames' coded bytes are
//! rusty_flac's own. The samples, block size and frame layout are the same.

use crate::{ExportError, Result};

/// Byte offset of the 34-byte STREAMINFO body in [`Encoder::header`].
pub(crate) const STREAMINFO_OFFSET: u64 = 8;

/// The streaming FLAC encoder.
pub(crate) struct Encoder {
    enc: Option<rusty_flac::Encoder>,
    /// The final STREAMINFO, once [`Encoder::finish`] has run.
    done: Option<rusty_flac::StreamInfo>,
    channels: usize,
    max: i64,
    /// Samples per channel pushed, and in frames taken so far.
    pushed: u64,
    taken: u64,
}

impl Encoder {
    /// 4096-sample blocks at `level` (0 fastest to 8 smallest), 16, 24 or 32 bits per sample.
    pub(crate) fn new(sample_rate: u32, channels: u32, bits: u32, level: u8) -> Result<Self> {
        let mut enc = rusty_flac::Encoder::new(sample_rate, channels, bits).map_err(|e| ExportError::Unsupported(format!("FLAC: {e}")))?;
        enc.set_compression_level(u32::from(level.min(8)));
        enc.set_block_size(4096).map_err(|e| ExportError::Unsupported(format!("FLAC: {e}")))?;
        Ok(Encoder { enc: Some(enc), done: None, channels: channels as usize, max: (1i64 << (bits - 1)) - 1, pushed: 0, taken: 0 })
    }

    /// `fLaC` and STREAMINFO with the totals unknown (written over once the export ends).
    pub(crate) fn header(&self) -> Vec<u8> {
        let mut h = b"fLaC".to_vec();
        h.extend_from_slice(&self.info().metadata_block());
        h
    }

    fn info(&self) -> rusty_flac::StreamInfo {
        match (&self.done, &self.enc) {
            (Some(info), _) => info.clone(),
            (None, Some(enc)) => enc.stream_info_placeholder(),
            // finish() takes the encoder and sets `done` in the same call
            (None, None) => empty_info(),
        }
    }

    /// The STREAMINFO body: final once [`Encoder::finish`] has run, else with the totals unknown.
    pub(crate) fn streaminfo(&self) -> [u8; 34] {
        self.info().to_bytes()
    }

    /// Add samples (one slice per channel, equal lengths); returns each frame completed.
    pub(crate) fn encode_frames(&mut self, planar: &[&[i32]]) -> Result<Vec<Vec<u8>>> {
        if planar.len() != self.channels {
            return Err(ExportError::Encode(format!("FLAC: expected {} channels, got {}", self.channels, planar.len())));
        }
        // As craft-audio did: a sample outside the stream's bit depth is an error, not a wrap.
        if let Some(&bad) = planar.iter().flat_map(|c| c.iter()).find(|&&s| i64::from(s) > self.max || i64::from(s) < -self.max - 1) {
            return Err(ExportError::Encode(format!("FLAC: sample {bad} does not fit the configured sample size")));
        }
        let enc = self.enc.as_mut().ok_or_else(|| ExportError::Encode("FLAC: encoder already finished".into()))?;
        enc.push_planar(planar).map_err(|e| ExportError::Encode(format!("FLAC: {e}")))?;
        self.pushed += planar.first().map_or(0, |c| c.len() as u64);
        let frames = enc.take_frames();
        self.taken += frames.iter().map(|f| u64::from(f.samples)).sum::<u64>();
        Ok(frames.into_iter().map(|f| f.data).collect())
    }

    /// [`Encoder::encode_frames`], the frames one after another (a native `.flac` file's body).
    pub(crate) fn encode(&mut self, planar: &[&[i32]]) -> Result<Vec<u8>> {
        Ok(self.encode_frames(planar)?.concat())
    }

    /// Samples per channel waiting for a full block: the length of the frame [`Encoder::finish`]
    /// writes.
    pub(crate) fn pending_samples(&self) -> usize {
        (self.pushed - self.taken) as usize
    }

    /// Encode what is left as a final, shorter frame; afterwards [`Encoder::streaminfo`] is final.
    pub(crate) fn finish(&mut self) -> Vec<u8> {
        let Some(enc) = self.enc.take() else { return Vec::new() };
        let (frames, info) = enc.finish_frames();
        self.taken = self.pushed;
        self.done = Some(info);
        frames.into_iter().flat_map(|f| f.data).collect()
    }
}

fn empty_info() -> rusty_flac::StreamInfo {
    rusty_flac::StreamInfo {
        min_block_size: 4096,
        max_block_size: 4096,
        min_frame_size: 0,
        max_frame_size: 0,
        sample_rate: 0,
        channels: 0,
        bits_per_sample: 0,
        total_samples: 0,
        md5: [0; 16],
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    fn noise(n: usize, bits: u32, seed: u64) -> Vec<i32> {
        let mut s = seed;
        let shift = 64 - bits;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                (s as i64 >> shift) as i32
            })
            .collect()
    }

    /// A stream written the way the `.flac` export writes it: header, frames as chunks arrive,
    /// the last frame, then the final STREAMINFO patched in at offset 8.
    fn stream(bits: u32, chans: &[Vec<i32>], chunk: usize, level: u8) -> (Vec<u8>, Vec<usize>) {
        let mut enc = Encoder::new(48_000, chans.len() as u32, bits, level).unwrap();
        let mut file = enc.header();
        let mut sizes = Vec::new();
        let n = chans[0].len();
        let mut at = 0;
        while at < n {
            let end = (at + chunk).min(n);
            let refs: Vec<&[i32]> = chans.iter().map(|c| &c[at..end]).collect();
            for f in enc.encode_frames(&refs).unwrap() {
                sizes.push(4096);
                file.extend(f);
            }
            at = end;
        }
        let pending = enc.pending_samples();
        let last = enc.finish();
        if !last.is_empty() {
            sizes.push(pending);
            file.extend(last);
        }
        let at = STREAMINFO_OFFSET as usize;
        file[at..at + 34].copy_from_slice(&enc.streaminfo());
        (file, sizes)
    }

    #[test]
    fn a_stream_decodes_sample_exact_with_4096_sample_frames() {
        for bits in [16u32, 24, 32] {
            // 100,000 samples: 24 frames of 4096 and a last one of 1,696, fed in 48,000-sample chunks.
            let chans = vec![noise(100_000, bits, 3), noise(100_000, bits, 5)];
            let (file, sizes) = stream(bits, &chans, 48_000, 5);
            assert_eq!(sizes.len(), 25, "{bits} bit");
            assert!(sizes[..24].iter().all(|&s| s == 4096) && sizes[24] == 100_000 - 24 * 4096, "{bits} bit: {sizes:?}");
            let (info, got) = rusty_flac::decode(&file).unwrap();
            assert_eq!(got, chans, "{bits} bit: not sample-exact");
            assert_eq!((info.total_samples, info.bits_per_sample, info.channels, info.max_block_size), (100_000, bits, 2, 4096));
            assert_ne!(info.md5, [0; 16], "{bits} bit: the final STREAMINFO carries the MD5");
            // The frames are rusty_flac's own: the same bytes as its whole-stream encoder's.
            let mut whole = rusty_flac::Encoder::new(48_000, 2, bits).unwrap();
            whole.set_compression_level(5);
            whole.push_planar(&[&chans[0], &chans[1]]).unwrap();
            assert_eq!(whole.finish()[42..], file[42..], "{bits} bit");
        }
    }

    #[test]
    fn samples_outside_the_bit_depth_are_refused() {
        let mut enc = Encoder::new(48_000, 1, 16, 5).unwrap();
        assert!(enc.encode_frames(&[&[40_000]]).is_err());
        assert!(enc.encode_frames(&[&[1], &[2]]).is_err(), "two channels for a mono stream");
        assert!(enc.encode_frames(&[&[-32_768, 32_767]]).is_ok());
    }

    #[test]
    fn the_header_streaminfo_is_unknown_until_finish() {
        let mut enc = Encoder::new(44_100, 2, 24, 8).unwrap();
        let head = enc.header();
        assert_eq!(&head[..8], b"fLaC\x80\0\0\x22");
        assert_eq!(head.len(), 42);
        let si = rusty_flac::StreamInfo::parse(&head[8..]).unwrap();
        assert_eq!((si.total_samples, si.md5, si.sample_rate), (0, [0; 16], 44_100));
        enc.encode_frames(&[&[1, 2, 3], &[4, 5, 6]]).unwrap();
        assert_eq!(enc.pending_samples(), 3);
        assert!(!enc.finish().is_empty());
        assert_eq!(enc.pending_samples(), 0);
        let si = rusty_flac::StreamInfo::parse(&enc.streaminfo()).unwrap();
        assert_eq!(si.total_samples, 3);
        assert!(enc.finish().is_empty(), "finish twice writes nothing more");
    }
}
