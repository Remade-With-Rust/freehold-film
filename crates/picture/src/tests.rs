#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use image::RgbaImage;

fn rgba(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 13) as u8, (y * 29) as u8, (x * y) as u8, (255 - x) as u8]))
}

fn every_png_colour_type() -> Vec<DynamicImage> {
    let base = DynamicImage::ImageRgba8(rgba(37, 21));
    vec![
        DynamicImage::ImageLuma8(base.to_luma8()),
        DynamicImage::ImageLumaA8(base.to_luma_alpha8()),
        DynamicImage::ImageRgb8(base.to_rgb8()),
        base.clone(),
        DynamicImage::ImageLuma16(base.to_luma16()),
        DynamicImage::ImageLumaA16(base.to_luma_alpha16()),
        DynamicImage::ImageRgb16(base.to_rgb16()),
        DynamicImage::ImageRgba16(base.to_rgba16()),
    ]
}

#[test]
fn png_round_trips_every_colour_type() {
    for img in every_png_colour_type() {
        let png = img.to_png().unwrap();
        assert_eq!(dimensions(&png).unwrap(), (37, 21));
        assert_eq!(color_type(&png).unwrap(), img.color());
        assert_eq!(load(&png).unwrap(), img, "{:?}", img.color());
        assert_eq!(encode(&img, ImageFormat::Png).unwrap(), png);
    }
    // An ImageBuffer writes what the DynamicImage holding it writes.
    let px = rgba(5, 3);
    assert_eq!(px.to_png().unwrap(), DynamicImage::ImageRgba8(px.clone()).to_png().unwrap());
    let grey = DynamicImage::ImageRgba8(px).to_luma16();
    assert_eq!(grey.to_png().unwrap(), DynamicImage::ImageLuma16(grey.clone()).to_png().unwrap());
}

/// The PNG decoder gives what `image`'s own decoder (png 0.18) gave, and `image` reads ours back
/// unchanged.
#[test]
fn png_decodes_like_image() {
    for img in every_png_colour_type() {
        let mut theirs = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut theirs), ImageFormat::Png).unwrap();
        assert_eq!(load(&theirs).unwrap(), image::load_from_memory(&theirs).unwrap());
        assert_eq!(dimensions(&theirs).unwrap(), image_reader(&theirs).unwrap().into_dimensions().unwrap());
        assert_eq!(image::load_from_memory(&img.to_png().unwrap()).unwrap(), img);
    }
}

#[test]
fn png_limits_are_honoured() {
    let png = rgba(40, 30).to_png().unwrap();
    let mut limits = Limits::default();
    limits.max_image_width = Some(39);
    assert!(matches!(decode(&png, &limits), Err(ImageError::Limits(_))));
    let mut limits = Limits::default();
    limits.max_alloc = Some(40 * 30 * 4 - 1);
    assert!(matches!(decode(&png, &limits), Err(ImageError::Limits(_))));
    assert!(decode(&png, &Limits::default()).is_ok());
}

#[test]
fn a_png_damaged_before_its_pixels_has_no_size() {
    // A 2×1 palette PNG; then its PLTE chunk is damaged (CRC mismatch). `image` read every chunk
    // before the pixel data to report a size, so such a file had none; it still has none.
    let mut png = Vec::new();
    {
        let mut enc = rusty_png::Encoder::new(&mut png, 2, 1);
        enc.set_color(rusty_png::ColorType::Indexed);
        enc.set_depth(rusty_png::BitDepth::Eight);
        enc.set_palette(vec![255, 0, 0, 0, 0, 255]);
        enc.write_header().unwrap().write_image_data(&[0, 1]).unwrap();
    }
    assert_eq!(dimensions(&png).unwrap(), (2, 1));
    assert_eq!(color_type(&png).unwrap(), ColorType::Rgb8);
    assert_eq!(load(&png).unwrap().to_rgba8().get_pixel(1, 0).0, [0, 0, 255, 255]);
    let plte = png.windows(4).position(|w| w == b"PLTE").unwrap();
    png[plte + 4] ^= 0x40;
    assert!(dimensions(&png).is_err());
    assert!(load(&png).is_err());
}

#[test]
fn wrong_sizes_and_float_pictures_are_errors_not_panics() {
    assert!(png_bytes(4, 4, ExtendedColorType::Rgba8, &[0; 15]).is_err());
    assert!(DynamicImage::ImageRgb32F(image::Rgb32FImage::new(2, 2)).to_png().is_err());
    assert!(gif_bytes(2, 2, ExtendedColorType::Rgba8, &[0; 15]).is_err());
    assert!(webp_bytes(2, 2, ExtendedColorType::Rgb8, &[0; 11]).is_err());
    assert!(load(b"\x89PNG\r\n\x1a\n garbage").is_err());
    assert!(load(b"GIF89a garbage").is_err());
    assert!(load(b"RIFF\0\0\0\0WEBPVP8 garbage").is_err());
    assert!(load(b"not a picture").is_err());
    assert!(dimensions(b"not a picture").is_err());
    assert!(color_type(b"GIF89a").is_err());
}

/// A 4×3 GIF: frame 1 is 2×2 at (1, 1), palette red/green with index 1 transparent; frame 2
/// covers the canvas in blue.
fn two_frame_gif() -> Vec<u8> {
    let mut gif = Vec::new();
    {
        let mut enc = rusty_gif::Encoder::new(&mut gif, 4, 3, &[]).unwrap();
        let frame = rusty_gif::Frame {
            left: 1,
            top: 1,
            width: 2,
            height: 2,
            buffer: std::borrow::Cow::Borrowed(&[0, 1, 1, 0]),
            palette: Some(vec![255, 0, 0, 0, 255, 0]),
            transparent: Some(1),
            ..rusty_gif::Frame::default()
        };
        enc.write_frame(&frame).unwrap();
        let frame = rusty_gif::Frame {
            width: 4,
            height: 3,
            buffer: std::borrow::Cow::Owned(vec![0u8; 12]),
            palette: Some(vec![0, 0, 255]),
            ..rusty_gif::Frame::default()
        };
        enc.write_frame(&frame).unwrap();
    }
    gif
}

/// A GIF is its first frame placed on the canvas, as `image` decoded it: transparent black
/// around it, and transparent pixels keeping their palette colour with alpha 0.
#[test]
fn gif_first_frame_lands_on_its_canvas() {
    let gif = two_frame_gif();
    assert_eq!(dimensions(&gif).unwrap(), (4, 3));
    assert_eq!(color_type(&gif).unwrap(), ColorType::Rgba8);
    let img = load(&gif).unwrap();
    assert_eq!(img, image::load_from_memory(&gif).unwrap(), "as image decoded it");
    let img = img.into_rgba8();
    assert_eq!(img.dimensions(), (4, 3));
    assert_eq!(img.get_pixel(0, 0).0, [0, 0, 0, 0]);
    assert_eq!(img.get_pixel(1, 1).0, [255, 0, 0, 255]);
    assert_eq!(img.get_pixel(2, 1).0, [0, 255, 0, 0]);
    assert_eq!(img.get_pixel(2, 2).0, [255, 0, 0, 255]);
}

/// Ported from EffectCraft house ffad00cd: a frame whose RGBA is over rusty_gif's own 50 MB cap
/// (3,600 x 3,600 is 51.8 MB) reads as image read it, still and frames, since image applied only
/// its own limits (512 MiB by default). Freehold Film -1 refused this file.
#[test]
fn a_gif_frame_over_50_mb_reads_as_image_read_it() {
    use image::AnimationDecoder;
    let (w, h) = (3600u16, 3600u16);
    let palette = [10u8, 20, 30, 200, 0, 0];
    let mut out = Vec::new();
    {
        let mut enc = rusty_gif::Encoder::new(&mut out, w, h, &palette).unwrap();
        let px: Vec<u8> = (0..usize::from(w) * usize::from(h)).map(|i| u8::from(i % 7 == 0)).collect();
        let mut first = rusty_gif::Frame::from_indexed_pixels(w, h, px, None);
        first.delay = 5;
        enc.write_frame(&first).unwrap();
        let mut second = rusty_gif::Frame::from_indexed_pixels(4, 4, vec![1u8; 16], None);
        (second.left, second.top, second.delay) = (100, 200, 5);
        enc.write_frame(&second).unwrap();
    }
    let still = load(&out).unwrap();
    assert!(still == image::load_from_memory(&out).unwrap(), "the still differs from image's");
    let theirs: Vec<_> = image::codecs::gif::GifDecoder::new(Cursor::new(&out)).unwrap().into_frames().collect_frames().unwrap();
    let ours: Vec<_> = GifDecoder::new(Cursor::new(&out)).unwrap().into_frames().collect_frames().unwrap();
    assert_eq!(ours.len(), 2);
    assert_eq!(theirs.len(), 2);
    for (a, b) in ours.iter().zip(&theirs) {
        assert!(a.buffer() == b.buffer(), "a frame differs from image's");
    }
}

#[test]
fn gif_and_webp_round_trip() {
    let px = rgba(9, 5);
    let opaque = DynamicImage::ImageRgba8(px.clone()).to_rgb8();
    // Few colours: the GIF palette holds them exactly.
    let few = RgbaImage::from_fn(9, 5, |x, _| if x % 2 == 0 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 0, 255, 255]) });
    let gif = encode(&DynamicImage::ImageRgba8(few.clone()), ImageFormat::Gif).unwrap();
    assert_eq!(load(&gif).unwrap().into_rgba8(), few);
    let webp = encode(&DynamicImage::ImageRgba8(px.clone()), ImageFormat::WebP).unwrap();
    assert_eq!(dimensions(&webp).unwrap(), (9, 5));
    assert_eq!(color_type(&webp).unwrap(), ColorType::Rgba8);
    assert_eq!(load(&webp).unwrap(), DynamicImage::ImageRgba8(px.clone()));
    assert_eq!(load(&webp).unwrap(), image::load_from_memory(&webp).unwrap(), "as image decodes it");
    let webp = encode(&DynamicImage::ImageRgb8(opaque.clone()), ImageFormat::WebP).unwrap();
    assert_eq!(color_type(&webp).unwrap(), ColorType::Rgb8);
    assert_eq!(load(&webp).unwrap(), DynamicImage::ImageRgb8(opaque));
    // 16-bit pictures are written as WebP at 8 bits, as image converted them.
    let deep = DynamicImage::ImageRgba16(DynamicImage::ImageRgba8(px.clone()).to_rgba16());
    assert_eq!(load(&encode(&deep, ImageFormat::WebP).unwrap()).unwrap(), DynamicImage::ImageRgba8(px));
}

/// Formats without a house codec still go through `image`.
#[test]
fn other_formats_go_through_image() {
    let px = DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba(6, 4)).to_rgb8());
    let bmp = encode(&px, ImageFormat::Bmp).unwrap();
    assert_eq!(format(&bmp), Some(ImageFormat::Bmp));
    assert_eq!(dimensions(&bmp).unwrap(), (6, 4));
    assert_eq!(load(&bmp).unwrap().to_rgb8(), px.to_rgb8());
}

/// JPEG decodes within a few levels of `image`'s own decoder (zune-jpeg, compiled into the tests
/// only, as an independent reference), with the same variant.
#[test]
fn jpeg_decodes_like_image_within_a_few_levels() {
    let rgb = DynamicImage::ImageRgba8(rgba(48, 32)).to_rgb8();
    for (img, color) in [
        (DynamicImage::ImageRgb8(rgb.clone()), ExtendedColorType::Rgb8),
        (DynamicImage::ImageLuma8(DynamicImage::ImageRgb8(rgb).to_luma8()), ExtendedColorType::L8),
    ] {
        let jpg = jpeg_bytes(img.width(), img.height(), color, img.as_bytes(), 90).unwrap();
        assert_eq!(format(&jpg), Some(ImageFormat::Jpeg));
        assert_eq!(dimensions(&jpg).unwrap(), (48, 32));
        let ours = load(&jpg).unwrap();
        let theirs = image::load_from_memory(&jpg).unwrap();
        assert_eq!(ours.color(), theirs.color());
        assert_eq!(color_type(&jpg).unwrap(), theirs.color());
        let worst = ours.as_bytes().iter().zip(theirs.as_bytes()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 3, "{worst}");
        // encode() writes it as image did: grey stays grey.
        assert_eq!(load(&encode(&img, ImageFormat::Jpeg).unwrap()).unwrap().color(), img.color());
    }
}

/// A 64 × 64 colour JPEG at quality 90, for the damage tests.
fn test_jpeg() -> Vec<u8> {
    let rgb = DynamicImage::ImageRgba8(rgba(64, 64)).to_rgb8();
    jpeg_bytes(64, 64, ExtendedColorType::Rgb8, rgb.as_raw(), 90).unwrap()
}

/// Offsets of the first SOS marker and of the first byte of its entropy-coded data.
fn first_scan(j: &[u8]) -> (usize, usize) {
    let sos = j.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    (sos, sos + 2 + usize::from(u16::from_be_bytes([j[sos + 2], j[sos + 3]])))
}

/// What rusty_jpeg repaired in `data`, through this crate.
fn warnings(data: &[u8]) -> Vec<rusty_jpeg::decode::Warning> {
    jpeg_warnings(data).expect("a JPEG").expect("rusty_jpeg recovers it")
}

/// An intact JPEG decodes with no warning.
#[test]
fn an_intact_jpeg_has_no_warnings() {
    assert_eq!(warnings(&test_jpeg()), vec![]);
    assert!(jpeg_warnings(&rgba(2, 2).to_png().unwrap()).is_none(), "not a JPEG");
}

/// A JPEG missing only its end-of-image marker opens with rusty_jpeg, to exactly the intact
/// picture, and says what was missing (`MissingEoi`, a harmless warning).
#[test]
fn a_jpeg_without_its_end_marker_opens_whole() {
    use rusty_jpeg::decode::Warning;
    let jpg = test_jpeg();
    let no_eoi = &jpg[..jpg.len() - 2];
    assert_eq!(warnings(no_eoi), vec![Warning::MissingEoi]);
    assert!(!Warning::MissingEoi.may_alter_pixels());
    assert_eq!(load(no_eoi).unwrap(), load(&jpg).unwrap());
}

/// A JPEG cut in the middle of its data opens with rusty_jpeg (it used to go to zune-jpeg): the
/// part that arrived is the intact picture's, the rest is libjpeg-turbo's mid-grey fill, and the
/// warning says it was cut (`Truncated`).
#[test]
fn a_jpeg_cut_short_opens_with_rusty_jpeg_and_says_so() {
    use rusty_jpeg::decode::Warning;
    let jpg = test_jpeg();
    let whole = load(&jpg).unwrap().to_rgb8();
    let cut = &jpg[..jpg.len() * 6 / 10];
    assert!(warnings(cut).contains(&Warning::Truncated), "{:?}", warnings(cut));
    let ours = load(cut).unwrap().to_rgb8();
    assert_eq!(ours.dimensions(), (64, 64));
    // the first MCU row (16 lines at 4:4:4 is two 8-line rows) came from data that arrived
    assert_eq!(ours.as_raw()[..64 * 8 * 3], whole.as_raw()[..64 * 8 * 3], "the decoded top");
    // the bottom right pixel is fill: mid-grey
    assert!(ours.get_pixel(63, 63).0.iter().all(|&v| v.abs_diff(128) <= 2), "{:?}", ours.get_pixel(63, 63).0);
}

/// Damaged entropy-coded data opens with rusty_jpeg's own repair (the case that used to go to
/// zune-jpeg); many damaged copies also say their pixels may differ from the intact file's.
#[test]
fn a_damaged_jpeg_opens_with_rusty_jpegs_repair() {
    let jpg = test_jpeg();
    let (mut tried, mut flagged) = (0, 0);
    for at in (jpg.len() / 3..jpg.len() - 8).step_by(7) {
        let mut bad = jpg.clone();
        for b in &mut bad[at..at + 6] {
            *b = 0xFF ^ *b & 0x7F;
        }
        // Damage that writes a second frame header (any SOFn) or a second SOI marker into the scan
        // is refused by rusty_jpeg 0.5.2 (zune-jpeg read past some of them: reported upstream).
        // Anything else opens.
        let makes_frame_marker =
            bad[at - 1..at + 7].windows(2).any(|w| w[0] == 0xFF && matches!(w[1], 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD8 | 0xDE | 0xDF));
        let ours = match load(&bad) {
            Ok(img) => img,
            Err(_) if makes_frame_marker => continue,
            Err(e) => panic!("damage at {at}: {e}"),
        };
        assert_eq!((ours.width(), ours.height()), (64, 64), "damage at {at}");
        if warnings(&bad).iter().any(rusty_jpeg::decode::Warning::may_alter_pixels) {
            flagged += 1;
        }
        tried += 1;
    }
    assert!(tried > 10);
    // Flipped bits inside Huffman data mostly decode to other valid codes, which no decoder can
    // tell from intact data; a good share still trips a warning that says the pixels may differ.
    assert!(flagged * 4 > tried, "{flagged} of {tried} damaged copies said their pixels may differ");
}

/// Entropy-coded data of all one bits (no Huffman code is all ones): rusty_jpeg reads it as
/// libjpeg-turbo does and reports `BadHuffmanCode`, a concealing warning.
#[test]
fn a_bad_huffman_code_opens_and_is_reported() {
    use rusty_jpeg::decode::Warning;
    let jpg = test_jpeg();
    let (_, data) = first_scan(&jpg);
    let mut bad_code = jpg.clone();
    for i in (data + 8..data + 40).step_by(2) {
        bad_code[i] = 0xFF;
        bad_code[i + 1] = 0x00;
    }
    let w = warnings(&bad_code);
    assert!(w.contains(&Warning::BadHuffmanCode), "{w:?}");
    assert!(Warning::BadHuffmanCode.conceals_pixels());
    let ours = load(&bad_code).unwrap();
    assert_eq!((ours.width(), ours.height()), (64, 64));
}

/// Stray bytes between two segments: read past, reported as `ExtraneousBytes` (harmless), and the
/// picture is the intact one's.
#[test]
fn a_jpeg_with_stray_bytes_opens_as_the_intact_one() {
    use rusty_jpeg::decode::Warning;
    let jpg = test_jpeg();
    let (sos, _) = first_scan(&jpg);
    let stray = [&jpg[..sos], &[0x5A; 16][..], &jpg[sos..]].concat();
    assert_eq!(warnings(&stray), vec![Warning::ExtraneousBytes]);
    assert_eq!(load(&stray).unwrap(), load(&jpg).unwrap());
}

/// A CMYK JPEG decodes to RGB like image's (zune-jpeg) did.
#[test]
fn cmyk_jpeg_decodes_like_image() {
    let flat = [10u8, 40, 100, 20];
    let px: Vec<u8> = (0..16 * 16).flat_map(|_| flat).collect();
    let mut jpg = Vec::new();
    rusty_jpeg::encode::Encoder::new(&mut jpg, 100).encode(&px, 16, 16, rusty_jpeg::encode::ColorType::Cmyk).unwrap();
    assert_eq!(warnings(&jpg), vec![]);
    let ours = load(&jpg).unwrap();
    let theirs = image::load_from_memory(&jpg).unwrap();
    assert_eq!(ours.color(), theirs.color());
    assert!(ours.as_bytes().iter().zip(theirs.as_bytes()).all(|(a, b)| a.abs_diff(*b) <= 3));
}

/// A 12-bit DCT JPEG: rusty_jpeg reads it (two bytes a sample), but this crate hands out 8-bit
/// pictures, so it is refused, by the header and the decode alike. It never opened: zune-jpeg,
/// the decoder before, reads 8-bit JPEGs only.
#[test]
fn a_12_bit_jpeg_is_refused_as_it_always_was() {
    let rgb = DynamicImage::ImageRgba8(rgba(16, 16)).to_rgb8();
    let mut jpg = jpeg_bytes(16, 16, ExtendedColorType::Rgb8, rgb.as_raw(), 90).unwrap();
    // SOF0's precision byte to 12 and the marker to SOF1 (extended sequential, where 12 bits is legal).
    let sof = jpg.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    jpg[sof + 1] = 0xC1;
    jpg[sof + 4] = 12;
    let mut dec = rusty_jpeg::decode::Decoder::new(&jpg[..]);
    dec.read_info().unwrap();
    assert_eq!(dec.frame_header().unwrap().precision, 12);
    assert!(jpeg_info(&jpg).is_err());
    assert!(load(&jpg).is_err());
    assert!(header(&jpg, ImageFormat::Jpeg, &Limits::default()).is_err());
    assert!(matches!(jpeg_warnings(&jpg), Some(Err(_))));
    assert!(image::load_from_memory_with_format(&jpg, ImageFormat::Jpeg).is_err(), "zune-jpeg refuses it too");
}

/// A JPEG's EXIF orientation is read by rusty_jpeg (the header, the decode and `orientation`
/// agree), with no help from `image`.
#[test]
fn a_jpeg_exif_orientation_is_read_by_rusty_jpeg() {
    use image::metadata::Orientation;
    let jpg = test_jpeg();
    // An APP1 Exif segment (orientation 8, three quarter turns) right after SOI.
    let tiff: [u8; 26] = [0x4D, 0x4D, 0, 0x2A, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 8, 0, 0, 0, 0, 0, 0];
    let mut app1 = vec![0xFF, 0xE1];
    app1.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
    app1.extend_from_slice(b"Exif\0\0");
    app1.extend_from_slice(&tiff);
    let with = [&jpg[..2], &app1, &jpg[2..]].concat();
    assert_eq!(orientation(&with), Some(Orientation::Rotate270));
    assert_eq!(header(&with, ImageFormat::Jpeg, &Limits::default()).unwrap().orientation, Orientation::Rotate270);
    let (img, o) = decode_oriented(&with, &Limits::default(), &mut |_, _| true).unwrap().unwrap();
    assert_eq!((img, o), (load(&jpg).unwrap(), Orientation::Rotate270));
    assert_eq!(orientation(&jpg), Some(Orientation::NoTransforms), "as image's JPEG decoder said it");
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in bytes {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// A PNG with an `eXIf` chunk (orientation 6, a quarter turn) placed before or after its pixels.
fn png_with_exif(before_pixels: bool) -> Vec<u8> {
    let png = rgba(3, 2).to_png().unwrap();
    let exif: [u8; 26] = [0x4D, 0x4D, 0, 0x2A, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0];
    let mut chunk = (exif.len() as u32).to_be_bytes().to_vec();
    let mut body = b"eXIf".to_vec();
    body.extend_from_slice(&exif);
    chunk.extend_from_slice(&body);
    chunk.extend_from_slice(&crc32(&body).to_be_bytes());
    let at = if before_pixels { png.windows(4).position(|w| w == b"IDAT").unwrap() - 4 } else { png.len() - 12 };
    [&png[..at], &chunk, &png[at..]].concat()
}

/// rusty_png keeps no `eXIf`, so the orientation a PNG carries is read from the file here, as
/// png 0.18 and `image` gave it; one after the pixels counts only when asked for.
#[test]
fn a_png_exif_orientation_is_read() {
    use image::metadata::Orientation;
    let early = png_with_exif(true);
    assert_eq!(load(&early).unwrap(), DynamicImage::ImageRgba8(rgba(3, 2)), "still decodes");
    assert_eq!(orientation(&early), Some(Orientation::Rotate90));
    assert_eq!(header(&early, ImageFormat::Png, &Limits::default()).unwrap().orientation, Orientation::Rotate90);
    assert_eq!(png_exif(&early, true).map(<[u8]>::len), Some(26));
    let late = png_with_exif(false);
    assert_eq!(png_exif(&late, true), None);
    assert_eq!(png_exif(&late, false).map(<[u8]>::len), Some(26));
    assert_eq!(header(&late, ImageFormat::Png, &Limits::default()).unwrap().orientation, Orientation::NoTransforms);
    // image (png 0.18) reads the same orientation from the early one.
    use image::ImageDecoder;
    let mut theirs = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&early)).unwrap();
    assert_eq!(theirs.orientation().unwrap(), Orientation::Rotate90);
}
