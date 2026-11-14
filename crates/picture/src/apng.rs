//! APNG frames read with `rusty_png` (Remade With Rust), through the glue `image` 0.25.10 puts
//! around the `png` crate (`image/src/codecs/png.rs`: `PngDecoder` and `ApngDecoder`, MIT OR
//! Apache-2.0, by the image-rs developers), copied here so the composited frames, their delays,
//! the limits and the errors stay exactly what `image::codecs::png` gave. rusty_png has
//! image-png 0.17's API; image used png 0.18. House code (Remade With Rust swap); not upstream
//! FilmCraft.

use std::io::{BufRead, Seek};

use image::error::{DecodingError, ImageError, ImageResult, LimitError, LimitErrorKind, ParameterError, ParameterErrorKind, UnsupportedError, UnsupportedErrorKind};
use image::{ColorType, Delay, DynamicImage, ExtendedColorType, Frame, Frames, GenericImage, GenericImageView, ImageBuffer, ImageFormat, Limits, Luma, LumaA, Pixel, Rgb, Rgba, RgbaImage};
use rusty_png::{BlendOp, DisposeOp};

fn from_png(err: rusty_png::DecodingError) -> ImageError {
    use rusty_png::DecodingError::*;
    match err {
        IoError(err) => ImageError::IoError(err),
        err @ Format(_) => ImageError::Decoding(DecodingError::new(ImageFormat::Png.into(), err)),
        err @ Parameter(_) => ImageError::Parameter(ParameterError::from_kind(ParameterErrorKind::Generic(err.to_string()))),
        LimitsExceeded => ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory)),
    }
}

fn unsupported_color(ect: ExtendedColorType) -> ImageError {
    ImageError::Unsupported(UnsupportedError::from_format_and_kind(ImageFormat::Png.into(), UnsupportedErrorKind::Color(ect)))
}

/// `image`'s `PngDecoder`, as far as the animation needs it.
struct PngDecoder<R: BufRead + Seek> {
    color_type: ColorType,
    reader: rusty_png::Reader<R>,
    limits: Limits,
}

impl<R: BufRead + Seek> PngDecoder<R> {
    fn with_limits(r: R, limits: Limits) -> ImageResult<PngDecoder<R>> {
        let max_bytes = usize::try_from(limits.max_alloc.unwrap_or(u64::MAX)).unwrap_or(usize::MAX);
        let mut decoder = rusty_png::Decoder::new_with_limits(r, rusty_png::Limits { bytes: max_bytes });
        decoder.set_ignore_text_chunk(false);
        let info = decoder.read_header_info().map_err(from_png)?;
        limits.check_dimensions(info.width, info.height)?;
        decoder.set_transformations(rusty_png::Transformations::EXPAND);
        let reader = decoder.read_info().map_err(from_png)?;
        use rusty_png::{BitDepth as B, ColorType as C};
        let color_type = match reader.output_color_type() {
            (C::Grayscale, B::Eight) => ColorType::L8,
            (C::Grayscale, B::Sixteen) => ColorType::L16,
            (C::GrayscaleAlpha, B::Eight) => ColorType::La8,
            (C::GrayscaleAlpha, B::Sixteen) => ColorType::La16,
            (C::Rgb, B::Eight) => ColorType::Rgb8,
            (C::Rgb, B::Sixteen) => ColorType::Rgb16,
            (C::Rgba, B::Eight) => ColorType::Rgba8,
            (C::Rgba, B::Sixteen) => ColorType::Rgba16,
            (C::Grayscale, B::One) => return Err(unsupported_color(ExtendedColorType::L1)),
            (C::GrayscaleAlpha, B::One) => return Err(unsupported_color(ExtendedColorType::La1)),
            (C::Rgb, B::One) => return Err(unsupported_color(ExtendedColorType::Rgb1)),
            (C::Rgba, B::One) => return Err(unsupported_color(ExtendedColorType::Rgba1)),
            (C::Grayscale, B::Two) => return Err(unsupported_color(ExtendedColorType::L2)),
            (C::GrayscaleAlpha, B::Two) => return Err(unsupported_color(ExtendedColorType::La2)),
            (C::Rgb, B::Two) => return Err(unsupported_color(ExtendedColorType::Rgb2)),
            (C::Rgba, B::Two) => return Err(unsupported_color(ExtendedColorType::Rgba2)),
            (C::Grayscale, B::Four) => return Err(unsupported_color(ExtendedColorType::L4)),
            (C::GrayscaleAlpha, B::Four) => return Err(unsupported_color(ExtendedColorType::La4)),
            (C::Rgb, B::Four) => return Err(unsupported_color(ExtendedColorType::Rgb4)),
            (C::Rgba, B::Four) => return Err(unsupported_color(ExtendedColorType::Rgba4)),
            (C::Indexed, bits) => return Err(unsupported_color(ExtendedColorType::Unknown(bits as u8))),
        };
        Ok(PngDecoder { color_type, reader, limits })
    }

    fn dimensions(&self) -> (u32, u32) {
        self.reader.info().size()
    }
}

/// `image`'s `ApngDecoder`: each frame composited onto the full canvas as RGBA8.
struct ApngDecoder<R: BufRead + Seek> {
    inner: PngDecoder<R>,
    current: Option<RgbaImage>,
    previous: Option<RgbaImage>,
    dispose: DisposeOp,
    dispose_region: Option<(u32, u32, u32, u32)>,
    remaining: u32,
    has_thumbnail: bool,
}

impl<R: BufRead + Seek> ApngDecoder<R> {
    fn new(inner: PngDecoder<R>) -> Self {
        let info = inner.reader.info();
        let remaining = match info.animation_control() {
            Some(actl) => actl.num_frames,
            None => 0,
        };
        let has_thumbnail = info.frame_control.is_none();
        ApngDecoder { inner, current: None, previous: None, dispose: DisposeOp::Background, dispose_region: None, remaining, has_thumbnail }
    }

    fn mix_next_frame(&mut self) -> Result<Option<&RgbaImage>, ImageError> {
        const COLOR_TYPE: ColorType = ColorType::Rgba8;
        let (width, height) = self.inner.dimensions();
        {
            let limits = &mut self.inner.limits;
            if self.previous.is_none() {
                limits.reserve_buffer(width, height, COLOR_TYPE)?;
                self.previous = Some(RgbaImage::new(width, height));
            }
            if self.current.is_none() {
                limits.reserve_buffer(width, height, COLOR_TYPE)?;
                self.current = Some(RgbaImage::new(width, height));
            }
        }
        self.remaining = match self.remaining.checked_sub(1) {
            None => return Ok(None),
            Some(next) => next,
        };
        let remaining = self.remaining;
        self.remaining = 0;
        if self.has_thumbnail {
            let mut limits = self.inner.limits.clone();
            let buffer_size = self.inner.reader.output_buffer_size();
            limits.reserve_usize(buffer_size)?;
            let mut buffer = vec![0; buffer_size];
            self.inner.reader.next_frame(&mut buffer).map_err(from_png)?;
            self.has_thumbnail = false;
        }
        self.animatable_color_type()?;
        let (Some(previous), Some(current)) = (self.previous.as_mut(), self.current.as_mut()) else {
            return Ok(None);
        };
        match self.dispose {
            DisposeOp::None => previous.clone_from(current),
            DisposeOp::Background => {
                previous.clone_from(current);
                if let Some((px, py, width, height)) = self.dispose_region {
                    let mut region_current = current.sub_image(px, py, width, height);
                    let pixels: Vec<_> = region_current.pixels().collect();
                    for (x, y, _) in &pixels {
                        region_current.put_pixel(*x, *y, Rgba::from([0, 0, 0, 0]));
                    }
                } else {
                    current.pixels_mut().for_each(|pixel| *pixel = Rgba::from([0, 0, 0, 0]));
                }
            }
            DisposeOp::Previous => {
                let Some((px, py, width, height)) = self.dispose_region else {
                    return Err(ImageError::Decoding(DecodingError::new(ImageFormat::Png.into(), "the first frame must not set dispose=Previous")));
                };
                let region_previous = previous.sub_image(px, py, width, height);
                current.copy_from(&region_previous.to_image(), px, py)?;
            }
        }
        let mut limits = self.inner.limits.clone();
        let raw_frame_size = self.inner.reader.output_buffer_size();
        limits.reserve_usize(raw_frame_size)?;
        let mut buffer = vec![0; raw_frame_size];
        self.inner.reader.next_frame(&mut buffer).map_err(from_png)?;
        let info = self.inner.reader.info();
        let (width, height, px, py, blend);
        match info.frame_control() {
            None => {
                width = info.width;
                height = info.height;
                px = 0;
                py = 0;
                blend = BlendOp::Source;
            }
            Some(fc) => {
                width = fc.width;
                height = fc.height;
                px = fc.x_offset;
                py = fc.y_offset;
                blend = fc.blend_op;
                self.dispose = fc.dispose_op;
            }
        }
        self.dispose_region = Some((px, py, width, height));
        limits.reserve_buffer(width, height, COLOR_TYPE)?;
        let bad = || ImageError::Parameter(ParameterError::from_kind(ParameterErrorKind::DimensionMismatch));
        let source = match self.inner.color_type {
            ColorType::L8 => DynamicImage::ImageLuma8(ImageBuffer::<Luma<_>, _>::from_raw(width, height, buffer).ok_or_else(bad)?).into_rgba8(),
            ColorType::La8 => DynamicImage::ImageLumaA8(ImageBuffer::<LumaA<_>, _>::from_raw(width, height, buffer).ok_or_else(bad)?).into_rgba8(),
            ColorType::Rgb8 => DynamicImage::ImageRgb8(ImageBuffer::<Rgb<_>, _>::from_raw(width, height, buffer).ok_or_else(bad)?).into_rgba8(),
            ColorType::Rgba8 => ImageBuffer::<Rgba<_>, _>::from_raw(width, height, buffer).ok_or_else(bad)?,
            other => return Err(unsupported_color(other.into())),
        };
        limits.free_usize(raw_frame_size);
        match blend {
            BlendOp::Source => current.copy_from(&source, px, py)?,
            BlendOp::Over => {
                for (x, y, p) in source.enumerate_pixels() {
                    if let Some(d) = current.get_pixel_mut_checked(x + px, y + py) {
                        d.blend(p);
                    }
                }
            }
        }
        self.remaining = remaining;
        Ok(self.current.as_ref())
    }

    fn animatable_color_type(&self) -> Result<(), ImageError> {
        match self.inner.color_type {
            ColorType::L8 | ColorType::Rgb8 | ColorType::La8 | ColorType::Rgba8 => Ok(()),
            other => Err(unsupported_color(other.into())),
        }
    }
}

struct FrameIterator<R: BufRead + Seek>(ApngDecoder<R>);

impl<R: BufRead + Seek> Iterator for FrameIterator<R> {
    type Item = ImageResult<Frame>;

    fn next(&mut self) -> Option<Self::Item> {
        let image = match self.0.mix_next_frame() {
            Ok(Some(image)) => image.clone(),
            Ok(None) => return None,
            Err(err) => return Some(Err(err)),
        };
        let fc = self.0.inner.reader.info().frame_control()?;
        // PNG delays are ratios in seconds; a zero denominator means 100.
        let num = u32::from(fc.delay_num) * 1_000u32;
        let denom = match fc.delay_den {
            0 => 100,
            d => u32::from(d),
        };
        Some(Ok(Frame::from_parts(image, 0, 0, Delay::from_numer_denom_ms(num, denom))))
    }
}

/// The frames of an APNG, composited onto the full canvas as RGBA8 within `limits`, as
/// `image::codecs::png::PngDecoder::apng().into_frames()` gave them. `None` when `data` isn't a
/// PNG whose header reads, or isn't animated (no `acTL`).
pub fn apng_frames<'a, R: BufRead + Seek + 'a>(r: R, limits: Limits) -> Option<Frames<'a>> {
    let d = PngDecoder::with_limits(r, Limits::no_limits()).ok()?;
    d.reader.info().animation_control()?;
    let (w, h) = d.dimensions();
    limits.check_dimensions(w, h).ok()?;
    let d = PngDecoder { limits, ..d };
    Some(Frames::new(Box::new(FrameIterator(ApngDecoder::new(d)))))
}
