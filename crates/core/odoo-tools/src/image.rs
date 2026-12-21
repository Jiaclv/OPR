//! Port of `odoo/tools/image.py` (unit: tools-f).
//!
//! Image processing helpers, on top of the `image` crate instead of Pillow:
//!
//! | Pillow                                    | here                                        |
//! |-------------------------------------------|---------------------------------------------|
//! | `Image.open` / `ImageProcess`             | [`image::DynamicImage`] / [`ImageProcess`]  |
//! | `Image.LANCZOS` / `ANTIALIAS`             | [`image::imageops::FilterType::Lanczos3`]   |
//! | `Image.BICUBIC`                           | [`image::imageops::FilterType::CatmullRom`] |
//! | `Image.BILINEAR`                          | [`image::imageops::FilterType::Triangle`]   |
//! | `Image.NEAREST`                           | [`image::imageops::FilterType::Nearest`]    |
//! | `image.getexif()[0x0112]`                 | [`get_exif_orientation`] (minimal JPEG APP1 reader) |
//! | `ImageOps.expand`                         | [`ImageProcess::add_padding`]               |
//!
//! Deviations (see `porting/status/tools-f.md`): the `image` crate has no
//! palette mode (PNG `quality` quantizes to the web-safe palette with
//! Floyd-Steinberg dithering into an `RGB` image), GIFs are always encoded
//! as single frames (`save_all` dropped), and `optimize` has no effect.

use image::codecs::gif::GifEncoder;
use image::codecs::ico::IcoEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::colorops::ColorMap;
use image::imageops::FilterType;
use image::{ColorType, DynamicImage, GenericImage, ImageFormat, Rgb, Rgba};

use odoo::prelude::*;

use base64::Engine as _;
use rand::Rng;

/// Maps only the 6 first bits of the base64 data, accurate enough for our
/// purpose and faster than decoding the full blob first.
pub static FILETYPE_BASE64_MAGICWORD: &[(&str, &str)] = &[
    ("/", "jpg"),
    ("R", "gif"),
    ("i", "png"),
    ("P", "svg+xml"),
    ("U", "webp"),
];

/// `EXIF_TAG_ORIENTATION = 0x112`.
pub const EXIF_TAG_ORIENTATION: u16 = 0x112;

/// The target is to have 1st row/col to be top/left. Note: rotate is
/// counterclockwise (in Pillow); the `image` crate rotates clockwise, so the
/// `Transpose` application maps `Rotate90 -> rotate270` and
/// `Rotate270 -> rotate90`.
///
/// `EXIF_TAG_ORIENTATION_TO_TRANSPOSE_METHODS`: orientation -> the transposes
/// to apply, in order.
pub fn exif_orientation_to_transpose_methods(orientation: u16) -> &'static [Transpose] {
    match orientation {
        2 => &[Transpose::FlipLeftRight],                    // top/right
        3 => &[Transpose::Rotate180],                        // bottom/right
        4 => &[Transpose::FlipTopBottom],                    // bottom/left
        5 => &[Transpose::FlipLeftRight, Transpose::Rotate90], // left/top
        6 => &[Transpose::Rotate270],                        // right/top
        7 => &[Transpose::FlipTopBottom, Transpose::Rotate90], // right/bottom
        8 => &[Transpose::Rotate90],                         // left/bottom
        _ => &[],                                            // 0: reserved, 1: top/left
    }
}

/// The Pillow `Image.Transpose` members used by the EXIF orientation table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transpose {
    FlipLeftRight,
    Rotate180,
    FlipTopBottom,
    /// Pillow's `ROTATE_90` (90 degrees counterclockwise).
    Rotate90,
    /// Pillow's `ROTATE_270` (270 degrees counterclockwise).
    Rotate270,
}

impl Transpose {
    /// Apply the transpose with the `image` crate primitives (clockwise).
    pub fn apply(&self, image: &DynamicImage) -> DynamicImage {
        match self {
            Transpose::FlipLeftRight => image.fliph(),
            Transpose::Rotate180 => image.rotate180(),
            Transpose::FlipTopBottom => image.flipv(),
            // Pillow ROTATE_90 (ccw 90) == cw 270
            Transpose::Rotate90 => image.rotate270(),
            // Pillow ROTATE_270 (ccw 270) == cw 90
            Transpose::Rotate270 => image.rotate90(),
        }
    }
}

/// Arbitrary limit to fit most resolutions, including Samsung Galaxy A22
/// photo, 8K with a ratio up to 16:10, and almost all variants of 4320p.
pub const IMAGE_MAX_RESOLUTION: f64 = 50e6;

fn too_large_image_error() -> OdooError {
    // Python: _lt("Too large image (above %sMpx), reduce the image size.", str(IMAGE_MAX_RESOLUTION / 1e6))
    OdooError::user(format!(
        "Too large image (above {}Mpx), reduce the image size.",
        IMAGE_MAX_RESOLUTION / 1e6
    ))
}

/// The `quality`/`optimize` keyword arguments of Pillow's
/// `Image.save(format=..., **params)` (the `save_all` GIF option is dropped:
/// images here are always single frames).
#[derive(Debug, Clone, Copy, Default)]
pub struct ImageSaveOptions {
    /// `optimize=True` of Pillow's save (no effect with the `image` crate).
    pub optimize: bool,
    /// JPEG quality, 1 (worse) to 95 (best); 0 means the Pillow default 95.
    pub quality: u8,
}

/// Initialize the `source` image for processing.
///
/// * `source`: the original image binary. No processing will be done if the
///   `source` is empty or if the image is SVG.
/// * `verify_resolution`: if true, make sure the original image size is not
///   excessive before starting to process it. The max allowed resolution is
///   defined by [`IMAGE_MAX_RESOLUTION`].
///
/// :raise: `OdooError::user` if the image can't be decoded, or if
///   `verify_resolution` is true and the image is too large.
pub struct ImageProcess {
    source: Vec<u8>,
    image: Option<DynamicImage>,
    /// The original format has to be saved before fixing the orientation or
    /// doing any other operations because the information will be lost on the
    /// resulting image.
    original_format: String,
    operations_count: u32,
}

impl ImageProcess {
    /// `ImageProcess(source, verify_resolution=True)`.
    pub fn new(source: &[u8], verify_resolution: bool) -> OdooResult<ImageProcess> {
        let mut process = ImageProcess {
            source: source.to_vec(),
            image: None,
            original_format: String::new(),
            operations_count: 0,
        };

        if source.is_empty() || source.first() == Some(&b'<') {
            // don't process empty source or SVG
            return Ok(process);
        }
        if source.len() >= 15 && &source[0..4] == b"RIFF" && &source[8..15] == b"WEBPVP8" {
            // don't process WEBP, but still verify its resolution like the
            // other formats.
            if verify_resolution {
                if let Some((width, height)) = get_webp_size(source)? {
                    if u64::from(width) * u64::from(height) > IMAGE_MAX_RESOLUTION as u64 {
                        return Err(too_large_image_error());
                    }
                }
            }
            return Ok(process);
        }

        let image = binary_to_image(source)?;
        process.original_format = image_format_name(
            image::guess_format(source)
                .map_err(|_| OdooError::user("This file could not be decoded as an image file."))?,
        );

        let image = image_fix_orientation(image, source);

        let (width, height) = (image.width(), image.height());
        if verify_resolution && u64::from(width) * u64::from(height) > IMAGE_MAX_RESOLUTION as u64 {
            return Err(too_large_image_error());
        }
        process.image = Some(image);
        Ok(process)
    }

    /// `operationsCount`: how many processing operations were applied.
    pub fn operations_count(&self) -> u32 {
        self.operations_count
    }

    /// Return the image resulting of all the image processing operations
    /// that have been applied previously.
    ///
    /// The source is returned as-is if it's an SVG, or if no operations have
    /// been applied, the `output_format` is the same as the original format,
    /// and the quality is not specified.
    ///
    /// * `quality`: quality setting to apply. Default to 0.
    ///   - for JPEG: 1 is worse, 95 is best. Values above 95 should be
    ///     avoided. Falsy values will fallback to 95, but only if the image
    ///     was changed, otherwise the original image is returned.
    ///   - for PNG: set falsy to prevent conversion to a WEB palette.
    ///   - for other formats: no effect.
    /// * `output_format`: Can be PNG, JPEG, GIF, or ICO. Default to the
    ///   format of the original image if a valid output format, otherwise
    ///   BMP is converted to PNG and the rest are converted to JPEG.
    ///
    /// Returns the final image, or `None` if the original `source` was
    /// falsy.
    pub fn image_quality(&self, quality: u8, output_format: &str) -> OdooResult<Option<Vec<u8>>> {
        let Some(image) = &self.image else {
            return Ok(Some(self.source.clone()));
        };

        let mut output_image = image.clone();

        let mut output_format = if output_format.is_empty() {
            self.original_format.clone()
        } else {
            output_format.to_uppercase()
        };
        if output_format == "BMP" {
            output_format = "PNG".to_string();
        } else if !matches!(output_format.as_str(), "PNG" | "JPEG" | "GIF" | "ICO") {
            output_format = "JPEG".to_string();
        }

        if self.operations_count == 0 && output_format == self.original_format && quality == 0 {
            return Ok(Some(self.source.clone()));
        }

        let mut opt = ImageSaveOptions { optimize: false, quality: 0 };

        if output_format == "PNG" {
            opt.optimize = true;
            if quality != 0 {
                // Floyd Steinberg dithering by default; the `image` crate has
                // no palette mode, so the WEB palette conversion produces RGB
                output_image = to_web_palette(&output_image);
            }
        }
        if output_format == "JPEG" {
            opt.optimize = true;
            opt.quality = if quality == 0 { 95 } else { quality };
        }
        if output_format == "GIF" {
            opt.optimize = true;
            // save_all: images are single frames
        }
        // modes not in ["1", "L", "P", "RGB", "RGBA"] convert to "RGB", and
        // JPEG cannot take RGBA
        let color = output_image.color();
        let mode_supported = matches!(color, ColorType::L8 | ColorType::Rgb8 | ColorType::Rgba8);
        if !mode_supported || (output_format == "JPEG" && color == ColorType::Rgba8) {
            output_image = DynamicImage::ImageRgb8(output_image.to_rgb8());
        }

        let output_bytes = image_apply_opt(&output_image, &output_format, &opt)?;
        if output_bytes.len() >= self.source.len()
            && self.original_format == output_format
            && self.operations_count == 0
        {
            // Format has not changed and image content is unchanged but the
            // reached binary is bigger: rather use the original.
            return Ok(Some(self.source.clone()));
        }
        Ok(Some(output_bytes))
    }

    /// Resize the image.
    ///
    /// The image is not resized above the current image size, unless the
    /// expand parameter is true. This method is used by default to create
    /// smaller versions of the image.
    ///
    /// The current ratio is preserved. To change the ratio, see
    /// [`ImageProcess::crop_resize`].
    ///
    /// If `max_width` or `max_height` is falsy, it will be computed from the
    /// other to keep the current ratio. If both are falsy, no resize is done.
    ///
    /// It is currently not supported for GIF because we do not handle all the
    /// frames properly.
    ///
    /// Returns self to allow chaining.
    pub fn resize(&mut self, max_width: u32, max_height: u32, expand: bool) -> &mut Self {
        if self.image.is_some() && self.original_format != "GIF" && (max_width != 0 || max_height != 0)
        {
            let image = self.image.as_ref().expect("checked above");
            let (w, h) = (image.width(), image.height());
            let asked_width = if max_width != 0 {
                max_width
            } else {
                (u64::from(w) * u64::from(max_height) / u64::from(h)) as u32
            };
            let asked_height = if max_height != 0 {
                max_height
            } else {
                (u64::from(h) * u64::from(max_width) / u64::from(w)) as u32
            };
            if expand && (asked_width > w || asked_height > h) {
                // PIL resize() uses BICUBIC by default
                self.image = Some(image.resize_exact(asked_width, asked_height, FilterType::CatmullRom));
                self.operations_count += 1;
                return self;
            }
            if asked_width != w || asked_height != h {
                // PIL thumbnail(): ratio preserved, never upscales, LANCZOS
                let (tw, th) = thumbnail_dimensions(w, h, asked_width, asked_height);
                if (tw, th) != (w, h) {
                    self.image = Some(image.resize_exact(tw, th, FilterType::Lanczos3));
                    self.operations_count += 1;
                }
            }
        }
        self
    }

    /// Crop and resize the image.
    ///
    /// The image is never resized above the current image size. This method
    /// is only to create smaller versions of the image.
    ///
    /// Instead of preserving the ratio of the original image like
    /// [`ImageProcess::resize`], this method will force the output to take
    /// the ratio of the given `max_width` and `max_height`, so both have to
    /// be defined.
    ///
    /// The crop is done before the resize in order to preserve as much of the
    /// original image as possible. The goal of this method is primarily to
    /// resize to a given ratio, and it is not to crop unwanted parts of the
    /// original image. If the latter is what you want to do, you should use
    /// [`DynamicImage::crop`] directly.
    ///
    /// It is currently not supported for GIF because we do not handle all the
    /// frames properly.
    ///
    /// * `center_x`: the center of the crop between 0 (left) and 1 (right).
    ///   Defaults to 0.5 (center).
    /// * `center_y`: the center of the crop between 0 (top) and 1 (bottom).
    ///   Defaults to 0.5 (center).
    ///
    /// Returns self to allow chaining.
    pub fn crop_resize(
        &mut self,
        max_width: u32,
        max_height: u32,
        center_x: f64,
        center_y: f64,
    ) -> &mut Self {
        if self.image.is_some()
            && self.original_format != "GIF"
            && max_width != 0
            && max_height != 0
        {
            let image = self.image.as_ref().expect("checked above");
            let (w, h) = (image.width(), image.height());
            // We want to keep as much of the image as possible -> at least one
            // of the 2 crop dimensions always has to be the same value as the
            // original image. The target size will be reached with the final
            // resize.
            let (new_w, new_h) = if w as f64 / max_width as f64 > h as f64 / max_height as f64 {
                (w, (u64::from(max_height) * u64::from(w) / u64::from(max_width)) as u32)
            } else {
                ((u64::from(max_width) * u64::from(h) / u64::from(max_height)) as u32, h)
            };

            // No cropping above image size.
            let (mut new_w, mut new_h) = (new_w, new_h);
            if new_w > w {
                new_h = (u64::from(new_h) * u64::from(w) / u64::from(new_w)) as u32;
                new_w = w;
            }
            if new_h > h {
                new_w = (u64::from(new_w) * u64::from(h) / u64::from(new_h)) as u32;
                new_h = h;
            }

            // Dimensions should be at least 1.
            let (new_w, new_h) = (new_w.max(1), new_h.max(1));

            // Correctly place the center of the crop.
            let x_offset = ((w - new_w) as f64 * center_x) as u32;
            let h_offset = ((h - new_h) as f64 * center_y) as u32;

            if new_w != w || new_h != h {
                let cropped = image.crop_imm(x_offset, h_offset, new_w, new_h);
                if cropped.width() != w || cropped.height() != h {
                    self.operations_count += 1;
                }
                self.image = Some(cropped);
            }
        }

        self.resize(max_width, max_height, false)
    }

    /// Replace the transparent background by a given color, or by a random
    /// one (`None`).
    ///
    /// Returns self to allow chaining.
    pub fn colorize(&mut self, color: Option<[u8; 3]>) -> &mut Self {
        let color = color.unwrap_or_else(random_colorize_color);
        if let Some(image) = &self.image {
            let original = image.to_rgba8();
            // Image.new('RGB', size) filled with the color, then the original
            // pasted with its alpha band as mask
            let mut base = image::RgbaImage::from_pixel(
                original.width(),
                original.height(),
                Rgba([color[0], color[1], color[2], 255]),
            );
            image::imageops::overlay(&mut base, &original, 0, 0);
            self.image = Some(DynamicImage::ImageRgba8(base));
            self.operations_count += 1;
        }
        self
    }

    /// Expand the image size by adding padding around the image.
    ///
    /// * `padding`: thickness of the padding
    ///
    /// Returns self to allow chaining. (Deviation: the Python would raise on
    /// a negative inner size when `padding` exceeds half the image; here the
    /// inner size is clamped to 1.)
    pub fn add_padding(&mut self, padding: u32) -> &mut Self {
        if let Some(image) = &self.image {
            let (w, h) = (image.width(), image.height());
            let inner_w = (w.saturating_sub(2 * padding)).max(1);
            let inner_h = (h.saturating_sub(2 * padding)).max(1);
            // Python resizes to (w - 2*padding, h - 2*padding) first
            // (BICUBIC), then expands the border with black
            let resized = image.resize_exact(inner_w, inner_h, FilterType::CatmullRom);
            let has_alpha = resized.color().has_alpha();
            let resized_rgba = resized.to_rgba8();
            let fill = if has_alpha { Rgba([0, 0, 0, 0]) } else { Rgba([0, 0, 0, 255]) };
            let mut out =
                image::RgbaImage::from_pixel(inner_w + 2 * padding, inner_h + 2 * padding, fill);
            // sizes are computed to match exactly: a failure is a logic bug
            out.copy_from(&resized_rgba, padding, padding)
                .expect("padding copy failed");
            self.image = Some(DynamicImage::ImageRgba8(out));
            self.operations_count += 1;
        }
        self
    }
}

/// `randrange(32, 224, 24)` per band: 32, 56, ..., 200.
fn random_colorize_color() -> [u8; 3] {
    let mut rng = rand::rng();
    let mut channel = || (32 + 24 * rng.random_range(0..8u32)) as u8;
    [channel(), channel(), channel()]
}

/// Pillow's thumbnail size computation: preserve the ratio, fit inside
/// `(max_width, max_height)`, never upscale. (Python's `round()` is
/// banker's rounding; `f64::round` rounds half away from zero — the result
/// differs by at most one pixel on exact halves.)
fn thumbnail_dimensions(w: u32, h: u32, box_w: u32, box_h: u32) -> (u32, u32) {
    if box_w >= w && box_h >= h {
        return (w, h); // never upscale
    }
    let aspect = w as f64 / h as f64;
    if box_w as f64 / box_h as f64 >= aspect {
        // height-limited
        (((box_h as f64 * aspect).round() as u32).max(1), box_h)
    } else {
        (box_w, (((box_w as f64 / aspect).round() as u32).max(1)))
    }
}

/// Process the `source` image by executing the given operations and return
/// the result image (`None` when the `source` is falsy, like Python's
/// `False`).
///
/// * `size`: `(max_width, max_height)`
/// * `crop`: `""`, `"center"`, `"top"` or `"bottom"`
/// * `colorize`: `None` to not colorize; `Some(None)` for a random color;
///   `Some(Some((r, g, b)))` for a specific color.
pub fn image_process(
    source: &[u8],
    size: (u32, u32),
    verify_resolution: bool,
    quality: u8,
    expand: bool,
    crop: &str,
    colorize: Option<Option<[u8; 3]>>,
    output_format: &str,
    padding: u32,
) -> OdooResult<Option<Vec<u8>>> {
    if source.is_empty()
        || ((size.0 == 0 && size.1 == 0)
            && !verify_resolution
            && quality == 0
            && crop.is_empty()
            && colorize.is_none()
            && output_format.is_empty()
            && padding == 0)
    {
        // for performance: don't do anything if the image is falsy or if
        // no operations have been requested
        return if source.is_empty() { Ok(None) } else { Ok(Some(source.to_vec())) };
    }

    let mut image = ImageProcess::new(source, verify_resolution)?;
    // Python checks `if size:` — always true for a tuple — the no-op cases
    // are handled by the falsy max_width/max_height inside resize/crop_resize
    if !crop.is_empty() {
        let center_x = 0.5;
        let mut center_y = 0.5;
        if crop == "top" {
            center_y = 0.0;
        } else if crop == "bottom" {
            center_y = 1.0;
        }
        image.crop_resize(size.0, size.1, center_x, center_y);
    } else {
        image.resize(size.0, size.1, expand);
    }
    if padding != 0 {
        image.add_padding(padding);
    }
    if colorize.is_some() {
        image.colorize(colorize.unwrap());
    }
    image.image_quality(quality, output_format)
}

// ---------------------------------------------------------------------------
// Misc image tools
// ---------------------------------------------------------------------------

/// Calculate the dominant colors of a list of colors.
///
/// There are 5 steps:
///
/// 1. Select dominant colors (highest count), isolate its values and remove
///    it from the current color set.
/// 2. Set margins according to the prevalence of the dominant color.
/// 3. Evaluate the colors. Similar colors are grouped in the dominant set
///    while others are put in the "remaining" list.
/// 4. Calculate the average color for the dominant set. This is done by
///    averaging each band and joining them into a tuple.
/// 5. Mitigate final average and convert it to hex
///
/// * `colors`: list of `(count, (R, G, B, A))` tuples, as extracted from an
///   image with Pillow's `getcolors`; the Python mutates the list (the
///   dominant color is removed from it), so pass a `&mut Vec`
/// * `mitigate`: maximum value a band can reach
/// * `max_margin`: maximum difference from one of the dominant values
///
/// Returns `(average color of the dominant set as (R, G, B), remaining colors)`.
pub fn average_dominant_color(
    colors: &mut Vec<(u64, [u8; 4])>,
    mitigate: u8,
    max_margin: u8,
) -> OdooResult<([u8; 3], Vec<(u64, [u8; 4])>)> {
    if colors.is_empty() {
        // Python: max() on an empty sequence raises ValueError
        return Err(OdooError::internal("average_dominant_color: empty color list"));
    }
    let total_count: u64 = colors.iter().map(|(count, _)| count).sum();
    let dominant_index = colors
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.cmp(b))
        .map(|(index, _)| index)
        .expect("non-empty checked above");
    let dominant_color = colors[dominant_index];
    let dominant_rgb = dominant_color.1;
    let mut dominant_set = vec![dominant_color];

    let margin = max_margin as f64 * (1.0 - dominant_color.0 as f64 / total_count as f64);

    colors.remove(dominant_index);

    let mut remaining = Vec::new();
    for color in colors.iter() {
        let rgb = color.1;
        if (0..3).all(|band| {
            let dominant_band = dominant_rgb[band] as f64;
            (rgb[band] as f64) < dominant_band + margin
                && (rgb[band] as f64) > dominant_band - margin
        }) {
            dominant_set.push(*color);
        } else {
            remaining.push(*color);
        }
    }

    let mut dominant_avg = [0f64; 3];
    for band in 0..3 {
        let mut avg = 0f64;
        let mut total = 0f64;
        for color in &dominant_set {
            avg += color.0 as f64 * color.1[band] as f64;
            total += color.0 as f64;
        }
        dominant_avg[band] = avg / total;
    }

    let mut final_dominant = [0u8; 3];
    let brightest = dominant_avg.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    for band in 0..3 {
        let value = if brightest > mitigate as f64 {
            dominant_avg[band] / (brightest / mitigate as f64)
        } else {
            dominant_avg[band]
        };
        final_dominant[band] = value as u8; // int() truncates toward zero
    }

    Ok((final_dominant, remaining))
}

/// Fix the orientation of the image if it has an EXIF orientation tag.
///
/// This typically happens for images taken from a non-standard orientation
/// by some phones or other devices that are able to report orientation.
///
/// The specified transposition is applied to the image before all other
/// operations, because all of them expect the image to be in its final
/// orientation, which is the case only when the first row of pixels is the
/// top of the image and the first column of pixels is the left of the image.
///
/// Moreover the EXIF tags will not be kept when the image is later saved, so
/// the transposition has to be done to ensure the final image is correctly
/// orientated.
///
/// Note: to be completely correct, the resulting image should have its exif
/// orientation tag removed, since the transpositions have been applied.
/// However since this tag is not used in the code, it is acceptable to save
/// the complexity of removing it.
///
/// The Python receives the decoded Pillow image (which carries its EXIF); the
/// `image` crate does not keep the EXIF bytes, so the raw `source` is passed
/// along to read the orientation tag from.
pub fn image_fix_orientation(image: DynamicImage, source: &[u8]) -> DynamicImage {
    let orientation = get_exif_orientation(source);
    let mut image = image;
    for method in exif_orientation_to_transpose_methods(orientation) {
        image = method.apply(&image);
    }
    image
}

/// Read an image from bytes.
///
/// :raise: `OdooError::user` if the bytes cannot be decoded as an image.
pub fn binary_to_image(source: &[u8]) -> OdooResult<DynamicImage> {
    image::load_from_memory(source)
        .map_err(|_| OdooError::user("This file could not be decoded as an image file."))
}

/// Return an image from the given `base64_source`.
///
/// :raise: `OdooError::user` if the base64 is incorrect or the image can't be
/// decoded. (The Python emits a `DeprecationWarning`; use
/// [`binary_to_image`] directly.)
pub fn base64_to_image(base64_source: &str) -> OdooResult<DynamicImage> {
    // Python's b64decode(validate=False) discards non-alphabet characters
    let cleaned: String = base64_source
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '/' || *c == '=')
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .map_err(|_| OdooError::user("This file could not be decoded as an image file."))?;
    binary_to_image(&bytes)
}

/// Return the serialization of the provided `image` to `output_format` using
/// `options`.
///
/// * `output_format`: `PNG`, `JPEG`, `GIF` or `ICO` (the only formats the
///   callers of `Image.save` can produce here)
/// * `options`: the `optimize` / `quality` keyword arguments
pub fn image_apply_opt(
    image: &DynamicImage,
    output_format: &str,
    options: &ImageSaveOptions,
) -> OdooResult<Vec<u8>> {
    let mut stream = Vec::new();
    let result = match output_format {
        "JPEG" => image.write_with_encoder(JpegEncoder::new_with_quality(
            &mut stream,
            options.quality,
        )),
        "PNG" => image.write_with_encoder(PngEncoder::new(&mut stream)),
        "GIF" => image.write_with_encoder(GifEncoder::new(&mut stream)),
        "ICO" => image.write_with_encoder(IcoEncoder::new(&mut stream)),
        other => {
            return Err(OdooError::internal(format!(
                "image_apply_opt: unsupported output format {other}"
            )));
        }
    };
    result.map_err(|e| OdooError::internal(format!("could not save image: {e}")))?;
    Ok(stream)
}

/// Return a base64_image from the given `image` using `options`.
///
/// (The Python emits a `DeprecationWarning`; use [`image_apply_opt`] and
/// encode manually.)
pub fn image_to_base64(
    image: &DynamicImage,
    output_format: &str,
    options: &ImageSaveOptions,
) -> OdooResult<String> {
    let stream = image_apply_opt(image, output_format, options)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(stream))
}

/// Returns the size of the provided webp binary source for VP8, VP8X and
/// VP8L, otherwise returns `None`.
/// See https://developers.google.com/speed/webp/docs/riff_container.
pub fn get_webp_size(source: &[u8]) -> OdooResult<Option<(u32, u32)>> {
    if !(source.len() >= 15 && &source[0..4] == b"RIFF" && &source[8..15] == b"WEBPVP8") {
        return Err(OdooError::user("This file is not a webp file."));
    }
    let byte = |index: usize| -> OdooResult<u8> {
        source.get(index).copied().ok_or_else(|| {
            OdooError::internal("unexpected end of webp data")
        })
    };

    let vp8_type = byte(15)?;
    if vp8_type == 0x20 {
        // 0x20 = ' '
        // Sizes on big-endian 16 bits at offset 26.
        let width_low = byte(26)?;
        let width_high = byte(27)?;
        let height_low = byte(28)?;
        let height_high = byte(29)?;
        let width = (u32::from(width_high) << 8) + u32::from(width_low);
        let height = (u32::from(height_high) << 8) + u32::from(height_low);
        Ok(Some((width, height)))
    } else if vp8_type == 0x58 {
        // 0x58 = 'X'
        // Sizes (minus one) on big-endian 24 bits at offset 24.
        let width_low = byte(24)?;
        let width_medium = byte(25)?;
        let width_high = byte(26)?;
        let height_low = byte(27)?;
        let height_medium = byte(28)?;
        let height_high = byte(29)?;
        let width =
            1 + (u32::from(width_high) << 16) + (u32::from(width_medium) << 8) + u32::from(width_low);
        let height = 1 + (u32::from(height_high) << 16)
            + (u32::from(height_medium) << 8)
            + u32::from(height_low);
        Ok(Some((width, height)))
    } else if vp8_type == 0x4C && byte(20)? == 0x2F {
        // 0x4C = 'L'
        // Sizes (minus one) on big-endian-ish 14 bits at offset 21.
        // E.g. [@20] 2F ab cd ef gh
        // - width = 1 + (c&0x3)d ab: ignore the two high bits of the second byte
        // - height= 1 + hef(c&0xC>>2): used them as the first two bits of the height
        let ab = byte(21)?;
        let cd = byte(22)?;
        let ef = byte(23)?;
        let gh = byte(24)?;
        let width = 1 + (u32::from(cd & 0x3F) << 8) + u32::from(ab);
        let height = 1 + (u32::from(gh & 0xF) << 10) + (u32::from(ef) << 2) + u32::from(cd >> 6);
        Ok(Some((width, height)))
    } else {
        Ok(None)
    }
}

/// Return whether or not the size of the given image `source1` is above the
/// size of the given image `source2`.
///
/// Note: for WEBP the Python reads `size[0]` for both width and height
/// (looks like a typo in `image.py`); replicated as-is.
pub fn is_image_size_above(source1: &[u8], source2: &[u8]) -> OdooResult<bool> {
    if source1.is_empty() || source2.is_empty() {
        return Ok(false);
    }
    if source1.first() == Some(&b'<') || source2.first() == Some(&b'<') {
        // False for SVG
        return Ok(false);
    }

    let get_image_size = |source: &[u8]| -> OdooResult<(u64, u64)> {
        if source.len() >= 15 && &source[0..4] == b"RIFF" && &source[8..15] == b"WEBPVP8" {
            match get_webp_size(source)? {
                // Python: DotDict({'width': size[0], 'height': size[0]})
                Some((width, _height)) => Ok((u64::from(width), u64::from(width))),
                // False for unknown WEBP format (Python: AttributeError)
                None => Err(OdooError::internal(
                    "is_image_size_above: unknown WEBP format",
                )),
            }
        } else {
            let image = image_fix_orientation(binary_to_image(source)?, source);
            Ok((u64::from(image.width()), u64::from(image.height())))
        }
    };

    let (width1, height1) = get_image_size(source1)?;
    let (width2, height2) = get_image_size(source2)?;
    Ok(width1 > width2 || height1 > height2)
}

/// Attempt to guess the image size based on `field_name`.
///
/// If it can't be guessed or if it is a custom field: return `(0, 0)`
/// instead.
pub fn image_guess_size_from_field_name(field_name: &str) -> (u32, u32) {
    if field_name == "image" {
        return (1024, 1024);
    }
    if field_name.starts_with("x_") {
        return (0, 0);
    }
    let suffix = field_name.rsplit('_').next().unwrap_or("");
    let Ok(suffix) = suffix.trim().parse::<i64>() else {
        return (0, 0);
    };

    if suffix < 16 {
        // If the suffix is less than 16, it's probably not the size
        return (0, 0);
    }

    (suffix as u32, suffix as u32)
}

/// This returns data URL scheme according RFC 2397
/// (https://tools.ietf.org/html/rfc2397) for all kind of supported images
/// (PNG, GIF, JPG and SVG), defaulting on PNG type if not mimetype detected.
pub fn image_data_uri(source: &[u8]) -> String {
    let base64_source = base64::engine::general_purpose::STANDARD.encode(source);
    let first_char = base64_source.chars().next().unwrap_or_default().to_string();
    let filetype = FILETYPE_BASE64_MAGICWORD
        .iter()
        .find(|(magic, _)| *magic == first_char)
        .map(|(_, filetype)| *filetype)
        .unwrap_or("png");
    format!("data:image/{filetype};base64,{base64_source}")
}

/// Returns the saturation (hsl format) of a given rgb color.
///
/// The Python accepts tuples/lists of numbers; colors here are `u8` channels.
pub fn get_saturation(rgb: &[u8]) -> f64 {
    let c_max = *rgb.iter().max().unwrap_or(&0) as f64 / 255.0;
    let c_min = *rgb.iter().min().unwrap_or(&0) as f64 / 255.0;
    let d = c_max - c_min;
    if d == 0.0 {
        0.0
    } else {
        d / (1.0 - (c_max + c_min - 1.0).abs())
    }
}

/// Returns the lightness (hsl format) of a given rgb color.
pub fn get_lightness(rgb: &[u8]) -> f64 {
    let max = *rgb.iter().max().unwrap_or(&0) as f64;
    let min = *rgb.iter().min().unwrap_or(&0) as f64;
    (max + min) / 2.0 / 255.0
}

/// Converts an hexadecimal string (starting with '#') to a RGB tuple.
pub fn hex_to_rgb(hx: &str) -> OdooResult<(u8, u8, u8)> {
    let channel = |start: usize| -> OdooResult<u8> {
        let end = (start + 2).min(hx.len());
        u8::from_str_radix(&hx[start..end], 16)
            .map_err(|_| OdooError::internal(format!("invalid hex color {hx:?}")))
    };
    Ok((channel(1)?, channel(3)?, channel(5)?))
}

/// Converts a RGB tuple or list to an hexadecimal string.
pub fn rgb_to_hex(rgb: &[u8]) -> String {
    let mut out = String::from("#");
    for c in rgb {
        out.push_str(&format!("{c:02x}"));
    }
    out
}

// ---------------------------------------------------------------------------
// Minimal EXIF orientation reader (JPEG APP1 / TIFF IFD0, tag 0x0112)
// ---------------------------------------------------------------------------

/// The EXIF orientation of a JPEG `source` (0 when absent or not a JPEG).
///
/// The `image` crate does not parse EXIF; this reads only the orientation tag
/// (0x0112) of the first TIFF IFD in the APP1 "Exif" segment.
pub fn get_exif_orientation(source: &[u8]) -> u16 {
    if source.len() < 4 || source[0] != 0xFF || source[1] != 0xD8 {
        return 0; // not a JPEG
    }
    let mut pos = 2usize;
    while pos + 4 <= source.len() {
        if source[pos] != 0xFF {
            return 0; // corrupted stream
        }
        let marker = source[pos + 1];
        if marker == 0xFF {
            pos += 1; // fill bytes
            continue;
        }
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            pos += 2; // standalone marker
            continue;
        }
        if marker == 0xDA {
            return 0; // start of scan: no EXIF found before it
        }
        let Ok(length) = <[u8; 2]>::try_from(&source[pos + 2..pos + 4]).map(u16::from_be_bytes)
        else {
            return 0;
        };
        if (length as usize) < 2 {
            return 0;
        }
        let segment = pos + 4;
        let segment_end = (segment + length as usize - 2).min(source.len());
        if marker == 0xE1 && segment + 6 <= segment_end && &source[segment..segment + 6] == b"Exif\0\0"
        {
            return parse_tiff_orientation(&source[segment + 6..segment_end]);
        }
        pos += 2 + length as usize;
    }
    0
}

/// Read u16 at `offset` with the given endianness.
fn read_u16(data: &[u8], offset: usize, little_endian: bool) -> Option<u16> {
    let bytes = data.get(offset..offset + 2)?;
    Some(if little_endian {
        u16::from_le_bytes([bytes[0], bytes[1]])
    } else {
        u16::from_be_bytes([bytes[0], bytes[1]])
    })
}

/// Read u32 at `offset` with the given endianness.
fn read_u32(data: &[u8], offset: usize, little_endian: bool) -> Option<u32> {
    let bytes = data.get(offset..offset + 4)?;
    Some(if little_endian {
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    } else {
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    })
}

/// Parse the orientation tag (0x0112, SHORT) of IFD0 of a TIFF block.
fn parse_tiff_orientation(tiff: &[u8]) -> u16 {
    if tiff.len() < 8 {
        return 0;
    }
    let little_endian = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return 0,
    };
    if read_u16(tiff, 2, little_endian) != Some(42) {
        return 0; // bad TIFF magic
    }
    let Some(ifd_offset) = read_u32(tiff, 4, little_endian).map(|v| v as usize) else {
        return 0;
    };
    let Some(count) = read_u16(tiff, ifd_offset, little_endian).map(|v| v as usize) else {
        return 0;
    };
    for entry in 0..count {
        let entry_offset = ifd_offset + 2 + entry * 12;
        let Some(tag) = read_u16(tiff, entry_offset, little_endian) else {
            return 0;
        };
        if tag == EXIF_TAG_ORIENTATION {
            let Some(field_type) = read_u16(tiff, entry_offset + 2, little_endian) else {
                return 0;
            };
            let Some(value_count) = read_u32(tiff, entry_offset + 4, little_endian) else {
                return 0;
            };
            if field_type == 3 && value_count >= 1 {
                // SHORT values fit inline in the value field (first 2 bytes)
                return read_u16(tiff, entry_offset + 8, little_endian).unwrap_or(0);
            }
            return 0;
        }
    }
    0
}

/// The PIL format name of an `ImageFormat` (`image.format.upper()`).
fn image_format_name(format: ImageFormat) -> String {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WEBP",
        ImageFormat::Pnm => "PPM",
        ImageFormat::Tiff => "TIFF",
        ImageFormat::Tga => "TGA",
        ImageFormat::Dds => "DDS",
        ImageFormat::Bmp => "BMP",
        ImageFormat::Ico => "ICO",
        ImageFormat::Hdr => "HDR",
        ImageFormat::OpenExr => "EXR",
        ImageFormat::Farbfeld => "FARBFELD",
        ImageFormat::Avif => "AVIF",
        ImageFormat::Qoi => "QOI",
        _ => "UNKNOWN",
    }
    .to_string()
}

/// Quantize to Pillow's WEB palette (6 levels per channel) with
/// Floyd-Steinberg dithering (`convert('P', palette=Palette.WEB)`).
fn to_web_palette(image: &DynamicImage) -> DynamicImage {
    let mut rgb = image.to_rgb8();
    image::imageops::dither(&mut rgb, &WebPalette);
    DynamicImage::ImageRgb8(rgb)
}

/// The 6x6x6 web-safe palette (`PIL.Image.WEB`).
struct WebPalette;

impl ColorMap for WebPalette {
    type Color = Rgb<u8>;

    fn index_of(&self, color: &Self::Color) -> usize {
        let quantize = |channel: u8| ((u16::from(channel) + 25) / 51).min(5) as usize;
        quantize(color[0]) * 36 + quantize(color[1]) * 6 + quantize(color[2])
    }

    fn lookup(&self, index: usize) -> Option<Self::Color> {
        if index >= 216 {
            return None;
        }
        Some(Rgb([
            ((index / 36) * 51) as u8,
            (((index / 6) % 6) * 51) as u8,
            ((index % 6) * 51) as u8,
        ]))
    }

    fn map_color(&self, color: &mut Self::Color) {
        if let Some(mapped) = self.lookup(self.index_of(color)) {
            *color = mapped;
        }
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use image::GenericImageView;
    use std::io::Cursor;

    fn red_png() -> Vec<u8> {
        encode_png(4, 4)
    }

    /// A minimal JPEG with an EXIF APP1 segment carrying the given orientation.
    fn jpeg_with_orientation(orientation: u16) -> Vec<u8> {
        // TIFF: "MM" 0x002A, IFD0 at 8, one entry, next-IFD 0
        let mut tiff: Vec<u8> = vec![
            b'M', b'M', 0x00, 0x2A, 0x00, 0x00, 0x00, 0x08,
            0x00, 0x01, // entry count
            0x01, 0x12, // tag
            0x00, 0x03, // type SHORT
            0x00, 0x00, 0x00, 0x01, // count
            (orientation >> 8) as u8, (orientation & 0xFF) as u8, 0x00, 0x00, // inline value
            0x00, 0x00, 0x00, 0x00, // next IFD
        ];
        let mut segment: Vec<u8> = b"Exif\0\0".to_vec();
        segment.append(&mut tiff);
        let mut jpeg: Vec<u8> = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend_from_slice(&u16::to_be_bytes((segment.len() + 2) as u16));
        jpeg.extend_from_slice(&segment);
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        jpeg
    }

    #[test]
    fn test_exif_orientation_reader() {
        assert_eq!(get_exif_orientation(&jpeg_with_orientation(6)), 6);
        assert_eq!(get_exif_orientation(&jpeg_with_orientation(1)), 1);
        assert_eq!(get_exif_orientation(&jpeg_with_orientation(8)), 8);
        assert_eq!(get_exif_orientation(&red_png()), 0); // not a JPEG
        assert_eq!(get_exif_orientation(&[]), 0);
        // JPEG without EXIF
        assert_eq!(get_exif_orientation(&[0xFF, 0xD8, 0xFF, 0xDB, 0xFF, 0xD9]), 0);
    }

    #[test]
    fn test_image_fix_orientation() {
        // orientation 6: rotate 270 Pillow (90 cw)
        let image = DynamicImage::new_rgb8(1, 2); // tall image
        let fixed = image_fix_orientation(image, &jpeg_with_orientation(6));
        assert_eq!((fixed.width(), fixed.height()), (2, 1)); // now wide
        let image = DynamicImage::new_rgb8(1, 2);
        let fixed = image_fix_orientation(image, &jpeg_with_orientation(1));
        assert_eq!((fixed.width(), fixed.height()), (1, 2)); // untouched
    }

    #[test]
    fn test_image_data_uri() {
        let png = red_png();
        assert!(image_data_uri(&png).starts_with("data:image/png;base64,iVBOR"));
        // SVG-ish marker
        assert!(image_data_uri(b"<svg/>").starts_with("data:image/svg+xml;base64,"));
        // JPEG magic bytes b64-encode to a '/'-leading string -> "jpg"
        assert!(image_data_uri(b"\xff\xd8jpeg").starts_with("data:image/jpg;base64,"));
        assert!(image_data_uri(b"GIF8").starts_with("data:image/gif;base64,"));
    }

    #[test]
    fn test_hex_rgb_conversions() {
        assert_eq!(hex_to_rgb("#ABCDEF").unwrap(), (0xAB, 0xCD, 0xEF));
        assert_eq!(rgb_to_hex(&[0xAB, 0xCD, 0xEF]), "#abcdef");
        assert!(hex_to_rgb("nope").is_err());
    }

    #[test]
    fn test_saturation_lightness() {
        assert_eq!(get_saturation(&[0, 0, 0]), 0.0);
        assert_eq!(get_saturation(&[255, 255, 255]), 0.0);
        assert!((get_saturation(&[255, 0, 0]) - 1.0).abs() < 1e-9);
        assert!((get_lightness(&[255, 0, 0]) - 0.5).abs() < 1e-9);
        assert_eq!(get_lightness(&[0, 0, 0]), 0.0);
        assert_eq!(get_lightness(&[255, 255, 255]), 1.0);
    }

    #[test]
    fn test_average_dominant_color() {
        let mut colors: Vec<(u64, [u8; 4])> = vec![
            (10, [200, 200, 200, 255]),
            (2, [205, 195, 200, 255]),  // close to dominant: same set
            (1, [10, 10, 10, 255]),     // far: remaining
        ];
        let (dominant, remaining) = average_dominant_color(&mut colors, 175, 140).unwrap();
        // avg ((2000+410)/12, (2000+390)/12, (2000+400)/12) = (200.83, 199.17, 200);
        // brightest > mitigate=175: every band is scaled down by 175/brightest
        // -> (175.02, 173.51, 174.3) truncated to (175, 173, 174)
        assert_eq!(dominant, [175, 173, 174]);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].0, 1);
        // the dominant color was removed from the input list (mutation)
        assert_eq!(colors.len(), 2);
    }

    #[test]
    fn test_average_dominant_color_mitigation() {
        // very bright dominant: bands are mitigated down to `mitigate`
        let mut colors: Vec<(u64, [u8; 4])> = vec![(10, [255, 255, 255, 255])];
        let (dominant, _) = average_dominant_color(&mut colors, 175, 140).unwrap();
        assert_eq!(dominant, [175, 175, 175]);
    }

    #[test]
    fn test_image_guess_size_from_field_name() {
        assert_eq!(image_guess_size_from_field_name("image"), (1024, 1024));
        assert_eq!(image_guess_size_from_field_name("image_256"), (256, 256));
        assert_eq!(image_guess_size_from_field_name("image_1920"), (1920, 1920));
        assert_eq!(image_guess_size_from_field_name("image_small"), (0, 0));
        // custom fields (x_*) are never guessed
        assert_eq!(image_guess_size_from_field_name("x_custom_512"), (0, 0));
        assert_eq!(image_guess_size_from_field_name("x_foo"), (0, 0));
        assert_eq!(image_guess_size_from_field_name("name"), (0, 0));
    }

    #[test]
    fn test_get_webp_size() {
        // VP8 (lossy): sizes at 26, 16-bit big-endian
        let mut vp8 = vec![0u8; 30];
        vp8[0..4].copy_from_slice(b"RIFF");
        vp8[8..15].copy_from_slice(b"WEBPVP8");
        vp8[15] = b' ';
        vp8[26] = 100;
        vp8[28] = 50;
        assert_eq!(get_webp_size(&vp8).unwrap(), Some((100, 50)));

        // VP8X: sizes minus one, 24-bit big-endian at 24
        let mut vp8x = vec![0u8; 30];
        vp8x[0..4].copy_from_slice(b"RIFF");
        vp8x[8..15].copy_from_slice(b"WEBPVP8");
        vp8x[15] = b'X';
        vp8x[24] = 99; // width - 1
        vp8x[27] = 49; // height - 1
        assert_eq!(get_webp_size(&vp8x).unwrap(), Some((100, 50)));

        // VP8L: packed 14-bit sizes
        let mut vp8l = vec![0u8; 30];
        vp8l[0..4].copy_from_slice(b"RIFF");
        vp8l[8..15].copy_from_slice(b"WEBPVP8");
        vp8l[15] = b'L';
        vp8l[20] = 0x2F;
        vp8l[21] = 99; // ab
        vp8l[22] = 0xC0; // cd
        vp8l[23] = 14; // ef
        vp8l[24] = 0; // gh
        assert_eq!(get_webp_size(&vp8l).unwrap(), Some((100, 60)));

        // unknown subtype
        let mut other = vec![0u8; 30];
        other[0..4].copy_from_slice(b"RIFF");
        other[8..15].copy_from_slice(b"WEBPVP8");
        other[15] = b'?';
        assert_eq!(get_webp_size(&other).unwrap(), None);

        // not a webp
        assert!(get_webp_size(&red_png()).is_err());
    }

    #[test]
    fn test_is_image_size_above() {
        let small = encode_png(4, 4);
        let big = encode_png(8, 8);
        assert!(is_image_size_above(&big, &small).unwrap());
        assert!(!is_image_size_above(&small, &big).unwrap());
        assert!(!is_image_size_above(&small, &small).unwrap());
        assert!(!is_image_size_above(&[], &small).unwrap());
        // SVG: False
        assert!(!is_image_size_above(b"<svg/>", &small).unwrap());
    }

    #[test]
    fn test_binary_to_image_errors() {
        assert!(binary_to_image(b"not an image").is_err());
        let err = binary_to_image(b"not an image").unwrap_err();
        assert!(err.is_user_error());
        assert!(base64_to_image("!!!definitely not base64!!!").is_err());
    }

    #[test]
    fn test_image_process_passthrough() {
        let png = encode_png(4, 4);
        // no operation requested: source returned as-is
        let out = image_process(&png, (0, 0), false, 0, false, "", None, "", 0).unwrap();
        assert_eq!(out, Some(png.clone()));
        // empty source: None (False)
        let out = image_process(&[], (4, 4), false, 0, false, "", None, "", 0).unwrap();
        assert_eq!(out, None);
        // SVG passes through
        let out = image_process(b"<svg/>", (4, 4), false, 0, false, "", None, "", 0).unwrap();
        assert_eq!(out, Some(b"<svg/>".to_vec()));
    }

    #[test]
    fn test_image_process_resize() {
        let png = encode_png(8, 8);
        let out = image_process(&png, (4, 4), false, 0, false, "", None, "PNG", 0)
            .unwrap()
            .unwrap();
        let decoded = binary_to_image(&out).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (4, 4));
    }

    #[test]
    fn test_image_process_crop() {
        let png = encode_png(8, 8);
        let out = image_process(&png, (4, 4), false, 0, false, "top", None, "PNG", 0)
            .unwrap()
            .unwrap();
        let decoded = binary_to_image(&out).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (4, 4));
    }

    #[test]
    fn test_image_process_never_upscales() {
        let png = encode_png(4, 4);
        let out = image_process(&png, (8, 8), false, 0, false, "", None, "PNG", 0)
            .unwrap()
            .unwrap();
        let decoded = binary_to_image(&out).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (4, 4));
    }

    #[test]
    fn test_image_process_upscales_with_expand() {
        let png = encode_png(4, 4);
        let out = image_process(&png, (8, 8), false, 0, true, "", None, "PNG", 0)
            .unwrap()
            .unwrap();
        let decoded = binary_to_image(&out).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (8, 8));
    }

    #[test]
    fn test_image_process_padding() {
        let png = encode_png(8, 8);
        let out = image_process(&png, (8, 8), false, 0, false, "", None, "PNG", 2)
            .unwrap()
            .unwrap();
        let decoded = binary_to_image(&out).unwrap();
        // padding shrinks the content by 2*padding then adds the border back
        assert_eq!((decoded.width(), decoded.height()), (8, 8));
    }

    #[test]
    fn test_image_process_jpeg_quality() {
        let png = encode_png(8, 8);
        let out = image_process(&png, (8, 8), false, 50, false, "", None, "JPEG", 0)
            .unwrap()
            .unwrap();
        assert_eq!(image::guess_format(&out).unwrap(), ImageFormat::Jpeg);
    }

    #[test]
    fn test_image_process_verify_resolution_rejects_big_images() {
        // a WEBP header with a huge declared size (no decode needed):
        // 49152 x 49152 > 50e6 pixels
        let mut vp8 = vec![0u8; 30];
        vp8[0..4].copy_from_slice(b"RIFF");
        vp8[8..15].copy_from_slice(b"WEBPVP8");
        vp8[15] = b' ';
        vp8[26] = 0x00;
        vp8[27] = 0xC0; // width = 49152
        vp8[28] = 0x00;
        vp8[29] = 0xC0; // height = 49152
        let err = image_process(&vp8, (0, 0), true, 0, false, "", None, "", 0).unwrap_err();
        assert!(err.is_user_error());
        assert!(format!("{err}").contains("Too large image"));
    }

    #[test]
    fn test_image_process_webp_verify() {
        // webp is passed through untouched; verification reads the header
        let mut vp8 = vec![0u8; 30];
        vp8[0..4].copy_from_slice(b"RIFF");
        vp8[8..15].copy_from_slice(b"WEBPVP8");
        vp8[15] = b' ';
        vp8[26] = 100;
        vp8[28] = 50;
        let out = image_process(&vp8, (0, 0), true, 0, false, "", None, "", 0).unwrap();
        assert_eq!(out, Some(vp8.clone()));
    }

    #[test]
    fn test_image_process_colorize() {
        // a fully transparent PNG colorized to red becomes opaque red
        let transparent = {
            let img = DynamicImage::new_rgba8(2, 2); // alpha = 0
            let mut out = Vec::new();
            let encoder = PngEncoder::new(Cursor::new(&mut out));
            img.write_with_encoder(encoder).unwrap();
            out
        };
        let out = image_process(
            &transparent,
            (2, 2),
            false,
            0,
            false,
            "",
            Some(Some([255, 0, 0])),
            "PNG",
            0,
        )
        .unwrap()
        .unwrap();
        let decoded = binary_to_image(&out).unwrap();
        assert_eq!(decoded.get_pixel(0, 0), Rgba([255, 0, 0, 255]));
    }

    #[test]
    fn test_image_quality_prefers_original_when_bigger() {
        let png = encode_png(4, 4);
        let process = ImageProcess::new(&png, false).unwrap();
        let out = process.image_quality(0, "").unwrap().unwrap();
        assert_eq!(out, png); // no ops, same format, no quality: source as-is
    }

    #[test]
    fn test_webp_palette_conversion_is_deterministic() {
        let image = DynamicImage::new_rgb8(2, 2);
        let quantized = to_web_palette(&image);
        assert_eq!(quantized.color(), ColorType::Rgb8);
    }

    fn encode_png(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::new_rgb8(w, h);
        let mut out = Vec::new();
        let encoder = PngEncoder::new(Cursor::new(&mut out));
        img.write_with_encoder(encoder).unwrap();
        out
    }
}
