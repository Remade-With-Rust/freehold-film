//! AAC export on rusty_aac's streaming encoder: access units come out while the export runs; the
//! MP4 edit list trims the encoder's priming and padding, so the presentation is exactly the
//! range's samples; decoded by rusty_aac (FilmCraft's own decoder) and by craft-audio's decoder (an
//! independent one), the audio matches a WAV export of the same range with no lag; 5.1 (still on
//! craft-audio's encoder) keeps each channel in its place and at its level.

use std::sync::Arc;

use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::{AudioStreamInfo, FrameRequest, MediaError, MediaInfo, MediaKind, MediaSource};
use filmcraft_project::{AudioChannels, ItemKind, Label, MediaClip, MediaRef, SequenceSettings, TrackKind};
use filmcraft_render::SourceMap;
use filmcraft_time::TICKS_PER_SECOND;

use super::*;

const SR: u32 = 48_000;
/// Tone frequency of each channel (L, R, C, LFE, Ls, Rs).
const HZ: [f64; 6] = [500.0, 700.0, 900.0, 60.0, 1300.0, 1700.0];

/// A source with `channels` channels: channel c is a 0.25-amplitude sine at `HZ[c]`, with a slow
/// swell so the encoder sees more than a steady tone.
struct Tones {
    info: MediaInfo,
    channels: usize,
    /// Amplitude of a white noise added to every channel (independent per channel); 0 for none.
    noise: f32,
}

fn tone(c: usize, i: i64) -> f32 {
    let t = i as f64 / f64::from(SR);
    let swell = 0.6 + 0.4 * (2.0 * std::f64::consts::PI * 0.7 * t).sin();
    (0.25 * swell * (2.0 * std::f64::consts::PI * HZ[c] * t).sin()) as f32
}

/// Deterministic white noise in [-0.5, 0.5) for channel `c` at sample `i` (a hash, so any start reads
/// the same samples).
fn noise(c: usize, i: i64) -> f32 {
    let mut x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (c as u64 + 1).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
}

impl MediaSource for Tones {
    fn info(&self) -> &MediaInfo {
        &self.info
    }
    fn video_frame(&self, _: FrameRequest) -> filmcraft_media::Result<Arc<VideoFrame>> {
        Err(MediaError::Unsupported("audio only".into()))
    }
    fn audio(&self, start: i64, frames: usize, sample_rate: u32) -> filmcraft_media::Result<AudioBuffer> {
        let at = |c: usize, i: i64| tone(c, i) + self.noise * noise(c, i);
        Ok(AudioBuffer { sample_rate, channels: (0..self.channels).map(|c| (0..frames).map(|i| at(c, start + i as i64)).collect()).collect() })
    }
}

/// A 320×180 sequence whose one audio track holds 3 s of the tones: stereo, or 5.1 with a 5.1 mix.
fn project(channels: usize) -> (Arc<Project>, ItemId, SourceMap) {
    project_with_noise(channels, 0.0)
}

/// [`project`] with white noise of amplitude `noise` added to every channel.
fn project_with_noise(channels: usize, noise: f32) -> (Arc<Project>, ItemId, SourceMap) {
    let mut p = Project::new("aac");
    let info = MediaInfo {
        name: "tones".into(),
        kind: MediaKind::AudioOnly,
        duration: Tick(4 * TICKS_PER_SECOND),
        video: None,
        audio_streams: vec![AudioStreamInfo { sample_rate: SR, channels: channels as u32, codec: "test".into(), bits_per_sample: Some(32) }],
        container: "test".into(),
        start_timecode: None,
        file_size: None,
    };
    let id = p.add_item(
        "tones",
        Label::Iris,
        ItemKind::Media(Box::new(MediaClip {
            media: MediaRef::File { path: "/tones.wav".into() },
            info: info.clone(),
            interpret: Default::default(),
            mark_in: None,
            mark_out: None,
            markers: vec![],
            offline: false,
            proxy: None,
            identity: None,
        })),
        None,
    );
    let r = FrameRate::FPS_24;
    let layout = if channels == 6 { AudioChannels::Surround51 } else { AudioChannels::Stereo };
    let mut st = SequenceSettings { width: 320, height: 180, frame_rate: r, ..Default::default() };
    st.audio_master = layout;
    let seq = p.new_sequence("s", st, 1, 1, None);
    let ai = p.make_track_item(id, TrackKind::Audio, Tick::ZERO, TimeRange::new(Tick::ZERO, r.tick_of(72)), r).unwrap();
    let q = p.sequence_mut(seq).unwrap();
    q.audio_tracks[0].channels = layout;
    q.audio_tracks[0].items.push(ai);
    let mut m = SourceMap::default();
    m.0.insert(id, Arc::new(Tones { info, channels, noise }) as Arc<dyn MediaSource>);
    (Arc::new(p), seq, m)
}

fn out_path(name: &str) -> String {
    let d = filmcraft_testkit::fixtures::workspace_root().join("target").join("export-tests").join(format!("aac-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name).to_string_lossy().to_string()
}

fn settings(format: Format, path: &str, channels: u32, ticks: i64) -> ExportSettings {
    let mut s = ExportSettings { format, path: path.to_string(), range: Some(TimeRange::new(Tick::ZERO, Tick(ticks))), ..Default::default() };
    s.audio.channels = channels;
    s.audio.bits = 24;
    s.audio.sample_rate = Some(SR);
    s
}

/// A 24-bit PCM WAV's samples, planar.
fn read_wav24(path: &str) -> Vec<Vec<f32>> {
    let b = std::fs::read(path).unwrap();
    let find = |id: &[u8]| {
        let mut at = 12;
        while at + 8 <= b.len() {
            let len = u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]) as usize;
            if &b[at..at + 4] == id {
                return (at + 8, len);
            }
            at += 8 + len + (len & 1);
        }
        panic!("no {} chunk", String::from_utf8_lossy(id));
    };
    let (fmt, _) = find(b"fmt ");
    let channels = usize::from(u16::from_le_bytes([b[fmt + 2], b[fmt + 3]]));
    assert_eq!(u16::from_le_bytes([b[fmt + 14], b[fmt + 15]]), 24, "24-bit");
    let (data, len) = find(b"data");
    let frames = len / (3 * channels);
    let mut out = vec![Vec::with_capacity(frames); channels];
    for f in 0..frames {
        for (c, plane) in out.iter_mut().enumerate() {
            let at = data + 3 * (f * channels + c);
            let v = i32::from_le_bytes([0, b[at], b[at + 1], b[at + 2]]) >> 8;
            plane.push(v as f32 / 8_388_608.0);
        }
    }
    out
}

/// One MP4 file's first AAC track: its access units, AudioSpecificConfig and edit list, and the
/// movie timescale.
struct AacTrack {
    units: Vec<Vec<u8>>,
    asc: Vec<u8>,
    edits: Vec<filmcraft_isobmff::Edit>,
    movie_timescale: u32,
    channel_config: u8,
}

fn aac_track(path: &str) -> AacTrack {
    let bytes = std::fs::read(path).unwrap();
    let file = filmcraft_isobmff::open(bytes.clone()).unwrap();
    let (ti, t) = file.tracks.iter().enumerate().find(|(_, t)| matches!(t.entries[0].codec, filmcraft_isobmff::CodecConfig::Aac(_))).expect("an AAC track");
    let filmcraft_isobmff::CodecConfig::Aac(cfg) = &t.entries[0].codec else { unreachable!() };
    AacTrack {
        units: (0..t.samples.len()).map(|i| file.read_sample(&bytes, ti, i).unwrap()).collect(),
        asc: cfg.asc.clone(),
        edits: t.edits.clone(),
        movie_timescale: file.timescale,
        channel_config: cfg.channel_config,
    }
}

/// Decoded by rusty_aac, planar in WAV order.
fn decode_rusty(t: &AacTrack) -> Vec<Vec<f32>> {
    let mut dec = rusty_aac::AacDecoder::with_config_bytes(&t.asc).unwrap();
    let mut out: Vec<Vec<f32>> = Vec::new();
    for u in &t.units {
        let d = dec.decode(u, None).unwrap();
        let ch = usize::from(d.channels);
        out.resize(ch, Vec::new());
        for (i, s) in d.samples.iter().enumerate() {
            out[i % ch].push(*s);
        }
    }
    out
}

/// Decoded by craft-audio's decoder, planar in its own order.
fn decode_craft(t: &AacTrack) -> Vec<Vec<f32>> {
    let mut dec = craft_audio::aac::Decoder::new(&t.asc).unwrap();
    let mut out: Vec<Vec<f32>> = Vec::new();
    for u in &t.units {
        let d = dec.decode(u).unwrap();
        out.resize(d.len(), Vec::new());
        out.iter_mut().zip(d).for_each(|(a, b)| a.extend(b));
    }
    out
}

/// The presentation the edit list selects: `[media_time, media_time + duration)` of each channel.
fn trim(decoded: &[Vec<f32>], t: &AacTrack) -> Vec<Vec<f32>> {
    assert_eq!(t.edits.len(), 1, "one edit: {:?}", t.edits);
    let e = t.edits[0];
    assert_eq!(t.movie_timescale, SR, "the movie counts in samples, so the edit is exact");
    let (start, len) = (e.media_time as usize, e.segment_duration as usize);
    decoded.iter().map(|c| c[start..start + len].to_vec()).collect()
}

/// Signal-to-noise ratio of `got` against `want` in dB, over every channel.
fn snr_db(got: &[Vec<f32>], want: &[Vec<f32>]) -> f64 {
    let (mut sig, mut err) = (0.0f64, 0.0f64);
    for (g, w) in got.iter().zip(want) {
        for (a, b) in g.iter().zip(w) {
            sig += f64::from(*b) * f64::from(*b);
            err += (f64::from(*a) - f64::from(*b)).powi(2);
        }
    }
    10.0 * (sig / err.max(1e-30)).log10()
}

/// The shift of `got` against `want` (in samples, within ±`span`) with the least squared difference
/// (a correlation peak can't tell one tone period from the next; the swell can).
fn best_lag(got: &[f32], want: &[f32], span: i64) -> i64 {
    let n = want.len().min(got.len()) as i64;
    let sse = |lag: i64| -> f64 {
        let mut s = 0.0f64;
        for i in span..n - span {
            s += (f64::from(want[i as usize]) - f64::from(got[(i + lag) as usize])).powi(2);
        }
        s
    };
    (-span..=span).min_by(|a, b| sse(*a).total_cmp(&sse(*b))).unwrap()
}

/// Goertzel power of `x` at `hz`.
fn power_at(x: &[f32], hz: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * hz / f64::from(SR);
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for v in x {
        let s = f64::from(*v) + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2
}

#[test]
fn an_m4a_presents_exactly_the_range_and_matches_the_wav_export() {
    let (p, seq, m) = project(2);
    // 1.3 s: 62,400 samples, not a whole number of 1024-sample frames
    let ticks = 13 * TICKS_PER_SECOND / 10;
    let (wav, m4a) = (out_path("ref.wav"), out_path("a.m4a"));
    export(&p, seq, &settings(Format::Wav, &wav, 2, ticks), &m, &Progress::default()).unwrap();
    let report = export(&p, seq, &settings(Format::Aac, &m4a, 2, ticks), &m, &Progress::default()).unwrap();
    let frames = 62_400usize;
    assert_eq!(report.frames, frames as u64);
    let reference = read_wav24(&wav);
    assert_eq!(reference[0].len(), frames);
    let t = aac_track(&m4a);
    // priming (1024) + the range + padding, in whole frames
    assert_eq!(t.units.len(), frames.div_ceil(1024) + 1, "access units");
    assert_eq!(t.edits, vec![filmcraft_isobmff::Edit { segment_duration: frames as u64, media_time: 1024, media_rate: 0x1_0000 }]);
    for (who, decoded) in [("rusty_aac", decode_rusty(&t)), ("craft-audio", decode_craft(&t))] {
        assert_eq!(decoded[0].len(), t.units.len() * 1024, "{who}: 1024 samples per unit");
        let shown = trim(&decoded, &t);
        assert_eq!(shown[0].len(), frames, "{who}: exactly the range after trimming");
        assert_eq!(best_lag(&shown[0], &reference[0], 2048), 0, "{who}: no lag against the WAV export");
        let snr = snr_db(&shown, &reference);
        eprintln!("{who}: SNR {snr:.2} dB against the WAV export");
        assert!(snr > 30.0, "{who}: SNR {snr:.2} dB");
    }
}

#[test]
fn a_movies_aac_track_trims_priming_and_padding_and_keeps_the_picture_timing() {
    let (p, seq, m) = project(2);
    let ticks = TICKS_PER_SECOND;
    let mp4 = out_path("a.mp4");
    let mut s = settings(Format::H264, &mp4, 2, ticks);
    s.audio.codec = AudioCodec::Aac;
    export(&p, seq, &s, &m, &Progress::default()).unwrap();
    let t = aac_track(&mp4);
    assert_eq!(t.movie_timescale, SR);
    assert_eq!(t.edits, vec![filmcraft_isobmff::Edit { segment_duration: 48_000, media_time: 1024, media_rate: 0x1_0000 }]);
    let bytes = std::fs::read(&mp4).unwrap();
    let file = filmcraft_isobmff::open(bytes).unwrap();
    let video = file.tracks.iter().find(|t| matches!(t.kind, filmcraft_isobmff::TrackKind::Video)).expect("a video track");
    // 24 frames = 1 s of picture in the movie's samples, from the same start as the sound
    let shown: u64 = video.edits.iter().map(|e| e.segment_duration).sum();
    assert_eq!(shown, 48_000, "the picture lasts the range: {:?}", video.edits);
    assert_eq!(file.duration, 48_000, "the movie lasts the range, not the padding");
    let shown = trim(&decode_rusty(&t), &t);
    assert_eq!(shown[0].len(), 48_000);
}

#[test]
fn aac_51_keeps_every_channel_in_its_place() {
    let (p, seq, m) = project(6);
    let (wav, m4a) = (out_path("s51.wav"), out_path("s51.m4a"));
    export(&p, seq, &settings(Format::Wav, &wav, 6, TICKS_PER_SECOND), &m, &Progress::default()).unwrap();
    export(&p, seq, &settings(Format::Aac, &m4a, 6, TICKS_PER_SECOND), &m, &Progress::default()).unwrap();
    let t = aac_track(&m4a);
    assert_eq!(t.channel_config, 6, "AAC channel configuration 6");
    let shown = trim(&decode_rusty(&t), &t);
    assert_eq!(shown.len(), 6);
    // each channel at its level (rusty_aac 2.1 moved them by up to 2.4 dB, which is why 5.1 stays on
    // craft-audio's encoder) and close to the WAV export
    let reference = read_wav24(&wav);
    for (c, (x, r)) in shown.iter().zip(&reference).enumerate() {
        let level = |v: &[f32]| (v.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
        let db = 20.0 * (level(x) / level(r)).log10();
        assert!(db.abs() < 0.5, "channel {c} is {db:+.2} dB off");
    }
    let snr = snr_db(&shown, &reference);
    assert!(snr > 20.0, "5.1 SNR {snr:.2} dB");
    // each channel's own tone is far louder than any other channel's
    for (c, x) in shown.iter().enumerate() {
        let own = power_at(x, HZ[c]);
        for (o, hz) in HZ.iter().enumerate().filter(|(o, _)| *o != c) {
            assert!(own > 100.0 * power_at(x, *hz), "channel {c} carries channel {o}'s tone ({hz} Hz)");
        }
    }
}

/// Tones and noise on all six channels at once: rusty_aac 2.1.1 handles a lone centre, but here it
/// moves the channels' levels by up to +3.6 dB (remade_ffmpeg_rs#129), which is why 5.1 stays on
/// craft-audio's encoder; this fails if 5.1 goes to rusty_aac before that is fixed.
#[test]
fn aac_51_with_every_channel_busy_keeps_every_level() {
    let (p, seq, m) = project_with_noise(6, 0.03);
    let (wav, m4a) = (out_path("s51n.wav"), out_path("s51n.m4a"));
    let range = 3 * TICKS_PER_SECOND;
    export(&p, seq, &settings(Format::Wav, &wav, 6, range), &m, &Progress::default()).unwrap();
    export(&p, seq, &settings(Format::Aac, &m4a, 6, range), &m, &Progress::default()).unwrap();
    let t = aac_track(&m4a);
    assert_eq!(t.channel_config, 6, "AAC channel configuration 6");
    let reference = read_wav24(&wav);
    let shown = trim(&decode_rusty(&t), &t);
    for (c, (x, r)) in shown.iter().zip(&reference).enumerate() {
        let level = |v: &[f32]| (v.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
        let db = 20.0 * (level(x) / level(r)).log10();
        assert!(db.abs() < 0.5, "channel {c} is {db:+.2} dB off");
    }
    let snr = snr_db(&shown, &reference);
    assert!(snr > 20.0, "5.1 SNR {snr:.2} dB");
}

#[test]
fn access_units_come_out_while_the_export_runs() {
    let s = ExportSettings::default();
    let mut enc = aac_factory(Format::Aac, SR, 2, &s).expect("AAC is always available").unwrap();
    assert_eq!((enc.priming(), enc.frame_size()), (1024, 1024));
    let seconds = 10usize;
    let mut during = 0;
    for k in 0..seconds {
        let chunk: Vec<Vec<f32>> = (0..2).map(|c| (0..SR as i64).map(|i| tone(c, k as i64 * i64::from(SR) + i)).collect()).collect();
        let got = enc.encode(&chunk).unwrap().len();
        // two frames behind the input at most, plus the priming frame
        let pushed = (k + 1) * SR as usize;
        during += got;
        assert!(during + 3 >= pushed / 1024, "after {} s: {during} access units", k + 1);
    }
    let tail = enc.flush().unwrap().len();
    assert!(tail <= 4, "{tail} access units left for the end");
    assert_eq!(during + tail, (seconds * SR as usize).div_ceil(1024) + 1);
}

#[test]
fn aac_refuses_rates_and_channel_counts_it_cannot_write_before_any_file() {
    let s = ExportSettings::default();
    for (rate, ch) in [(44_000, 2), (48_000, 7), (48_000, 0)] {
        assert!(aac_factory(Format::Aac, rate, ch, &s).expect("AAC is always available").is_err(), "{rate} Hz × {ch}");
    }
}
