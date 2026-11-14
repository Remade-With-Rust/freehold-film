//! Animated WebP frames read with `rusty_webp` (Remade With Rust), through the glue `image`
//! 0.25.10 puts around `image-webp` (`image/src/codecs/webp/decoder.rs`, MIT OR Apache-2.0, by the
//! image-rs developers), copied here so the frames, their delays and the errors stay what
//! `image::codecs::webp::WebPDecoder::into_frames` gave. rusty_webp has image-webp 0.2's API.
//! House code (Remade With Rust swap); not upstream FilmCraft.

use std::io::{BufRead, Seek};

use image::error::{DecodingError, ImageError, ImageResult};
use image::{Delay, DynamicImage, Frame, Frames, ImageFormat, Limits, RgbImage, RgbaImage};

fn from_webp_decode(e: rusty_webp::DecodingError) -> ImageError {
    match e {
        rusty_webp::DecodingError::IoError(e) => ImageError::IoError(e),
        _ => ImageError::Decoding(DecodingError::new(ImageFormat::WebP.into(), e)),
    }
}

/// A WebP file opened for its animation.
pub struct WebPAnimation<R> {
    inner: rusty_webp::WebPDecoder<R>,
}

impl<R: BufRead + Seek> WebPAnimation<R> {
    /// Reads the WebP's headers, as `image::codecs::webp::WebPDecoder::new` did.
    pub fn new(r: R) -> ImageResult<Self> {
        Ok(Self { inner: rusty_webp::WebPDecoder::new(r).map_err(from_webp_decode)? })
    }

    /// Whether the file is an animation.
    pub fn has_animation(&self) -> bool {
        self.inner.is_animated()
    }

    /// The canvas width and height.
    pub fn dimensions(&self) -> (u32, u32) {
        self.inner.dimensions()
    }

    /// `image`'s `ImageDecoder::set_limits` for WebP: the canvas must fit `limits`' dimensions.
    pub fn set_limits(&mut self, limits: Limits) -> ImageResult<()> {
        let (w, h) = self.dimensions();
        limits.check_dimensions(w, h)
    }

    /// Every frame on the full canvas, as RGBA8, with its delay.
    pub fn into_frames<'a>(self) -> Frames<'a>
    where
        R: 'a,
    {
        struct FramesInner<R> {
            decoder: rusty_webp::WebPDecoder<R>,
            current: u32,
        }
        impl<R: BufRead + Seek> Iterator for FramesInner<R> {
            type Item = ImageResult<Frame>;

            fn next(&mut self) -> Option<Self::Item> {
                if self.current == self.decoder.num_frames() {
                    return None;
                }
                self.current += 1;
                let (width, height) = self.decoder.dimensions();
                let (img, delay) = if self.decoder.has_alpha() {
                    let mut img = RgbaImage::new(width, height);
                    match self.decoder.read_frame(&mut img) {
                        Ok(delay) => (img, delay),
                        Err(rusty_webp::DecodingError::NoMoreFrames) => return None,
                        Err(e) => return Some(Err(from_webp_decode(e))),
                    }
                } else {
                    let mut img = RgbImage::new(width, height);
                    match self.decoder.read_frame(&mut img) {
                        Ok(delay) => (DynamicImage::ImageRgb8(img).into_rgba8(), delay),
                        Err(rusty_webp::DecodingError::NoMoreFrames) => return None,
                        Err(e) => return Some(Err(from_webp_decode(e))),
                    }
                };
                Some(Ok(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(delay, 1))))
            }
        }
        Frames::new(Box::new(FramesInner { decoder: self.inner, current: 0 }))
    }
}
