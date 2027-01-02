//! PNG with Foundation metadata, framing, compression, static frames and scanlines. The compatibility reader handles animation and extensions. 8/16-bit, Adam7,
//! iCCP, eXIf, tEXt/zTXt/iTXt (XMP in `XML:com.adobe.xmp`), pHYs.

use std::io::{self, Cursor, Read, Write};

use nodalia_raster::png::decode::{Decoder as Frame, Error as RasterError, Rows as RasterRows, prefix};
use nodalia_raster::png::metadata::{self, Metadata as StaticMetadata};
use nodalia_raster::png::write::{Format as WireFormat, Metadata as WireMetadata, Writer as PngWriter};

use crate::Format;
use crate::error::CodecError;
use crate::fidelity::Plan;
use crate::image::{ChannelLayout, DecodeWarning, Image, Metadata, SampleType};
use crate::options::{EncodeOptions, Limits, PngCompression, PngStereo};

const F: Format = Format::Png;
pub(crate) const XMP_KEYWORD: &str = "XML:com.adobe.xmp";

fn err(e: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(F, e)
}

/// Pixels per inch for `pHYs` pixels per metre. A whole number of ppi is stored rounded to whole
/// pixels per metre (300 ppi = 11811), so reading it back gives 299.9994: the whole number that
/// rounds to the stored value is the resolution that was meant, as Photoshop reads it.
pub(crate) fn dpi_of_ppm(ppm: u32) -> f32 {
    nodalia_raster::resolution::from_ppm(ppm) as f32
}

// Both indexed and continuous-tone writers must agree. Neither axis may
// round to zero, be non-finite or exceed the metric wire format.
fn physical_dimensions((x, y): (f32, f32)) -> Option<(u32, u32)> {
    let metric = |v| nodalia_raster::resolution::to_ppm(f64::from(v));
    Some((metric(x)?, metric(y)?))
}

/// Decodes a whole PNG, by driving a [`PngDecodeRows`] to its end.
pub(crate) fn decode(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let mut rows = PngDecodeRows::new(bytes, limits)?;
    if !rows.interlaced {
        rows.static_frame()?;
    }
    rows.step(&mut || true)?.ok_or_else(|| err("the decoder stopped before the image ended"))
}

/// PNG bytes shared between the decoder and whoever else keeps them (a placed file's embedded
/// source): cloning shares the buffer.
#[derive(Debug, Clone)]
pub struct SharedBytes(pub std::sync::Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

/// The input of a [`PngDecodeRows`] decoder: a cursor that also tells where the reader stopped, which
/// the text chunks after the image are read up to.
struct Tracked<B> {
    cursor: Cursor<B>,
    at: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl<B: AsRef<[u8]>> Tracked<B> {
    fn sync(&self) {
        self.at.store(self.cursor.position(), std::sync::atomic::Ordering::Relaxed);
    }
}

impl<B: AsRef<[u8]>> std::io::Read for Tracked<B> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.cursor.read(buf)?;
        self.sync();
        Ok(n)
    }
}

impl<B: AsRef<[u8]>> std::io::BufRead for Tracked<B> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.cursor.fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        self.cursor.consume(amt);
        self.sync();
    }
}

impl<B: AsRef<[u8]>> std::io::Seek for Tracked<B> {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        let at = self.cursor.seek(pos)?;
        self.sync();
        Ok(at)
    }
}

/// The decoder's input, shared between the reader and the metadata pass: moving an owned buffer in
/// doesn't keep a second copy of it.
struct SharedInput<B>(std::sync::Arc<B>);

impl<B> Clone for SharedInput<B> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<B: AsRef<[u8]>> AsRef<[u8]> for SharedInput<B> {
    fn as_ref(&self) -> &[u8] {
        (*self.0).as_ref()
    }
}

type CompatibilityReader<B> = png::Reader<Tracked<SharedInput<B>>>;

// A static image only retains the metadata it will return. Keep png's
// streaming state and tracked file position for compatibility cases only.
enum Reader<B: AsRef<[u8]>> {
    Static(StaticMetadata),
    Compatibility { decoder: Box<CompatibilityReader<B>>, at: std::sync::Arc<std::sync::atomic::AtomicU64> },
}

impl<B: AsRef<[u8]>> Reader<B> {
    fn animated(&self) -> bool {
        matches!(self, Self::Compatibility { decoder, .. } if decoder.info().animation_control.is_some())
    }
    fn compatibility(&mut self) -> Result<&mut CompatibilityReader<B>, CodecError> {
        match self {
            Self::Compatibility { decoder, .. } => Ok(decoder),
            Self::Static(_) => Err(err("missing PNG compatibility decoder")),
        }
    }
}

#[derive(PartialEq, Eq)]
struct Shape {
    width: u32,
    height: usize,
    line: usize,
    size: usize,
    layout: ChannelLayout,
    sample: SampleType,
    interlaced: bool,
    images: u64,
}

/// A PNG decoded in resumable steps, for a caller that must not block for the whole image (the
/// web build, which has no threads): [`PngDecodeRows::step`] decodes rows until the caller says to
/// stop, and returns the [`Image`] once the last row and the chunks after it are read. [`decode`]
/// drives one to the end, so the two give the same image.
///
/// An interlaced (Adam7) PNG decodes in a single step: its passes land at stride positions all
/// over the image, so no row is final before the last pass.
pub struct PngDecodeRows<B: AsRef<[u8]>> {
    reader: Reader<B>,
    native_rows: Option<Box<RasterRows<SharedInput<B>>>>,
    bytes: SharedInput<B>,
    limits: Limits,
    buf: Vec<u8>,
    layout: ChannelLayout,
    sample: SampleType,
    /// The image's size (the first frame's, for an animation) and bytes per output row.
    width: u32,
    height: usize,
    line: usize,
    /// The decoder's whole output size, for an interlaced image's single frame decode.
    size: usize,
    rows: usize,
    /// For [`PngDecodeRows::step_stream`]: the first row of the group held in `buf`.
    group_start: usize,
    interlaced: bool,
    images: u64,
    /// The chunks after the pixels: scanned from `text_at` up to `text_end`, a batch at a time,
    /// with `text` keeping what was accepted and the decompressor's state.
    text_at: usize,
    text_end: usize,
    text: TextScan,
    text_pending: Option<TextPending<B>>,
    /// True once the pixel reader has been finished and the tail is known.
    tail: bool,
    done: bool,
    /// Test-only count of the pixel finalization: metadata yields must not repeat it.
    #[cfg(test)]
    pixel_finalizations: u32,
}

impl<B: AsRef<[u8]>> PngDecodeRows<B> {
    /// Reads the header and refuses what [`decode`] refuses before any pixel is decoded: sizes
    /// past `limits`, and a file too small for the image it declares.
    pub fn new(bytes: B, limits: &Limits) -> Result<Self, CodecError> {
        Self::open(bytes, limits, true)
    }

    /// [`PngDecodeRows::new`], optionally without reserving the whole image: a caller that hands
    /// the rows on as they come ([`decode_rows`]) never holds them all.
    fn open(bytes: B, limits: &Limits, reserve: bool) -> Result<Self, CodecError> {
        let bytes = SharedInput(std::sync::Arc::new(bytes));
        let (reader, shape) = match Self::static_input(bytes.as_ref(), limits)? {
            Some(parts) => parts,
            None => Self::compatibility_input(&bytes, limits)?,
        };
        let Shape { width, height, line, size, layout, sample, interlaced, images } = shape;
        // Reserve without touching: each row is zero-filled as it is decoded, so the first slice
        // doesn't zero-fill the whole image (a stall on the web build).
        let mut buf = Vec::new();
        if reserve {
            buf.try_reserve_exact(size).map_err(|_| CodecError::LimitExceeded(format!("cannot allocate {size} bytes for the image")))?;
        }
        Ok(Self {
            reader,
            native_rows: None,
            bytes,
            limits: *limits,
            buf,
            layout,
            sample,
            width,
            height,
            line,
            size,
            rows: 0,
            group_start: 0,
            interlaced,
            images,
            text_at: 8,
            text_end: 0,
            text: TextScan::default(),
            text_pending: None,
            tail: false,
            done: false,
            #[cfg(test)]
            pixel_finalizations: 0,
        })
    }

    fn static_input(bytes: &[u8], limits: &Limits) -> Result<Option<(Reader<B>, Shape)>, CodecError> {
        use nodalia_raster::encode::Layout;
        let Ok(pre) = prefix(bytes) else { return Ok(None) };
        let h = pre.header;
        limits.check_size(h.width, h.height)?;
        let stored = (u64::from(h.width) * u64::from(h.height)).saturating_mul(u64::from(pre.stored_bits)).div_ceil(8);
        Limits::check_plausible(stored, bytes.len(), 1100)?;
        let layout = match h.layout {
            Layout::Gray => ChannelLayout::Gray,
            Layout::GrayAlpha => ChannelLayout::GrayA,
            Layout::Rgb => ChannelLayout::Rgb,
            Layout::Rgba => ChannelLayout::Rgba,
        };
        let sample = if h.deep { SampleType::U16 } else { SampleType::U8 };
        limits.check(h.width, h.height, layout, sample)?;
        let height = h.height as usize;
        let line = (h.width as usize).checked_mul(layout.channels() * sample.bytes()).ok_or_else(|| err("image too large"))?;
        let size = line.checked_mul(height).ok_or_else(|| err("image too large"))?;
        let meta = match metadata::inspect(bytes, limits.alloc_usize()) {
            Ok((_, meta)) => meta,
            Err(RasterError::Limit) => return Err(CodecError::LimitExceeded("PNG profiles and EXIF exceed max_alloc".into())),
            // Retain the old policy on malformed ancillary chunks and tails.
            Err(_) => return Ok(None),
        };
        let shape = Shape { width: h.width, height, line, size, layout, sample, interlaced: h.interlaced, images: 1 };
        Ok(Some((Reader::Static(meta), shape)))
    }

    fn compatibility_input(bytes: &SharedInput<B>, limits: &Limits) -> Result<(Reader<B>, Shape), CodecError> {
        let at = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let input = Tracked { cursor: Cursor::new(bytes.clone()), at: at.clone() };
        let mut decoder = png::Decoder::new_with_limits(input, png::Limits { bytes: limits.alloc_usize() });
        decoder.set_transformations(png::Transformations::EXPAND);
        // png's lazy text get_text() inflates without consulting its allocation limit.
        // Read text separately below, without retaining compressed copies in the decoder.
        decoder.set_ignore_text_chunk(true);
        {
            let info = decoder.read_header_info().map_err(map_png_err)?;
            let (w, h) = info.size();
            // Size checks now; the allocation budget once the output layout (channels and sample
            // size) is known below, so a Gray8 image isn't charged for RGBA16.
            limits.check_size(w, h)?;
            // zlib never beats 1032:1; refuse a file too small for the declared image before the
            // output buffer exists. Measured on the stored samples (before palette/bit expansion).
            let stored = u64::from(w).saturating_mul(u64::from(h)).saturating_mul(info.bits_per_pixel() as u64).div_ceil(8);
            Limits::check_plausible(stored, bytes.as_ref().len(), 1100)?;
        }
        let reader = decoder.read_info().map_err(map_png_err)?;
        // APNG: the IDAT image is the first frame, or an extra default image when no fcTL precedes it.
        let images = reader.info().animation_control.map_or(1, |a| u64::from(a.num_frames) + u64::from(reader.info().frame_control.is_none()));
        let (color, depth) = reader.output_color_type();
        let layout = match color {
            png::ColorType::Grayscale => ChannelLayout::Gray,
            png::ColorType::GrayscaleAlpha => ChannelLayout::GrayA,
            png::ColorType::Rgb => ChannelLayout::Rgb,
            png::ColorType::Rgba => ChannelLayout::Rgba,
            png::ColorType::Indexed => return Err(err("palette was not expanded")),
        };
        let sample = match depth {
            png::BitDepth::Eight => SampleType::U8,
            png::BitDepth::Sixteen => SampleType::U16,
            d => return Err(err(format!("unexpected output bit depth {d:?}"))),
        };
        // The frame the pixels are of: an fcTL before the IDAT overrides the header's size.
        let info = reader.info();
        let (width, height) = info.frame_control.map_or_else(|| info.size(), |f| (f.width, f.height));
        let line = reader.output_line_size(width).ok_or_else(|| err("image too large"))?;
        // The output layout is known: charge its real bytes per pixel, not RGBA16's worst case.
        limits.check(width, height, layout, sample)?;
        let height = usize::try_from(height).map_err(|_| err("image too large"))?;
        if width == 0 || height == 0 {
            return Err(err("the image is empty"));
        }
        let size = reader.output_buffer_size().ok_or_else(|| err("image too large"))?;
        if line.checked_mul(height).is_none_or(|needed| needed > size) {
            return Err(err("image too large"));
        }
        let shape = Shape { width, height, line, size, layout, sample, interlaced: info.interlaced, images };
        Ok((Reader::Compatibility { decoder: Box::new(reader), at }, shape))
    }

    // Only structural errors before the first pixel can reach this path.
    // Never retry failed inflation, checksums or allocation errors.
    fn need_compatibility(&mut self) -> Result<(), CodecError> {
        if matches!(self.reader, Reader::Static(_)) {
            let (reader, shape) = Self::compatibility_input(&self.bytes, &self.limits)?;
            let expected = Shape {
                width: self.width,
                height: self.height,
                line: self.line,
                size: self.size,
                layout: self.layout,
                sample: self.sample,
                interlaced: self.interlaced,
                images: self.images,
            };
            if shape != expected || reader.animated() {
                return Err(err("inconsistent PNG frame description"));
            }
            self.reader = reader;
        }
        Ok(())
    }

    /// [`PngDecodeRows::new`] without reserving the whole image, for a caller that streams the rows
    /// ([`PngDecodeRows::step_stream`]) and so never holds them all. A caller that finds it must
    /// decode the whole image after all (an interlaced file) calls
    /// [`PngDecodeRows::reserve_output`] before [`PngDecodeRows::step`].
    pub fn new_streaming(bytes: B, limits: &Limits) -> Result<Self, CodecError> {
        Self::open(bytes, limits, false)
    }

    /// Reserves the buffer [`PngDecodeRows::step`] decodes the whole image into.
    pub fn reserve_output(&mut self) -> Result<(), CodecError> {
        let size = self.size;
        self.buf.try_reserve_exact(size).map_err(|_| CodecError::LimitExceeded(format!("cannot allocate {size} bytes for the image")))
    }

    /// Whether the rows come in final order, so [`PngDecodeRows::step_stream`] can hand them on:
    /// not an interlaced file, not an APNG (its first frame may be a sub-rectangle), and not one
    /// whose `eXIf` before the image data asks for another orientation. (An `eXIf` after the image
    /// data shows only in [`PngExtras::orientation`] at the end.)
    pub fn streamable(&self) -> bool {
        let exif = match &self.reader {
            Reader::Static(m) if m.late_exif => None,
            Reader::Static(m) => m.exif.as_deref(),
            Reader::Compatibility { decoder, .. } => decoder.info().exif_metadata.as_deref(),
        };
        !self.interlaced && !self.reader.animated() && exif.is_none_or(|e| crate::orientation::exif_orientation(e) == 1)
    }

    /// The size and pixel format the rows of [`PngDecodeRows::step_stream`] come in.
    pub fn header(&self) -> PngHeader {
        PngHeader { width: self.width, height: u32::try_from(self.height).unwrap_or(u32::MAX), layout: self.layout, sample: self.sample }
    }

    /// The image's width and height in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, u32::try_from(self.height).unwrap_or(u32::MAX))
    }

    /// How much of the image is decoded, `0.0..=1.0`.
    pub fn progress(&self) -> f32 {
        if self.done { 1.0 } else { self.rows as f32 / self.height.max(1) as f32 }
    }

    // The synchronous reader and Adam7 already require the entire destination.
    // Fill the reserved bytes once. The existing metadata pass still receives
    // both sides of IDAT, including EXIF and text after the pixels.
    fn static_frame(&mut self) -> Result<bool, CodecError> {
        if self.reader.animated() {
            return Ok(false);
        }
        let limit = self.limits.alloc_usize() as u64;
        let frame = match Frame::new(self.bytes.as_ref(), u64::from(self.width) * self.height as u64, limit) {
            Ok(frame) => frame,
            // Keep the existing policy for unsupported extensions and
            // malformed ancillary tails. Never retry a failed pixel decode.
            Err(RasterError::Unsupported | RasterError::Invalid) => {
                self.need_compatibility()?;
                return Ok(false);
            }
            Err(e) => return Err(raster_error(e)),
        };
        if frame.dimensions() != self.size() || frame.byte_len() != self.size || frame.is_16_bit() != (self.sample == SampleType::U16) {
            return Err(err("inconsistent PNG output dimensions"));
        }
        self.buf.resize(self.size, 0);
        frame.read_into(&mut self.buf).map_err(raster_error)?;
        self.rows = self.height;
        #[cfg(test)]
        {
            self.pixel_finalizations += 1;
        }
        self.begin_tail()?;
        Ok(true)
    }

    // Start only once, after the caller has agreed to consume rows. The
    // animation reader and the compatibility cases mirror static_frame.
    fn start_rows(&mut self) -> Result<(), CodecError> {
        if self.rows != 0 || self.interlaced || self.reader.animated() {
            return Ok(());
        }
        let limit = self.limits.alloc_usize() as u64;
        let rows = match RasterRows::progressive(self.bytes.clone(), u64::from(self.width) * self.height as u64, limit) {
            Ok(rows) => rows,
            Err(RasterError::Unsupported | RasterError::Invalid) => return self.need_compatibility(),
            Err(e) => return Err(raster_error(e)),
        };
        if rows.dimensions() != self.size() || rows.row_bytes() != self.line || rows.is_16_bit() != (self.sample == SampleType::U16) {
            return Err(err("inconsistent PNG output dimensions"));
        }
        self.native_rows = Some(Box::new(rows));
        Ok(())
    }

    fn fill_row(&mut self, at: usize, end: usize) -> Result<(), CodecError> {
        let row = self.buf.get_mut(at..end).ok_or_else(|| err("the image data is longer than the image"))?;
        if let Some(rows) = &mut self.native_rows {
            match rows.read_row(row) {
                Ok(true) => {}
                Ok(false) => return Err(err("the image data ended early")),
                Err(error) => {
                    // A broken stream may stop before its IDAT checksum.
                    // On failure only, inspect the framing to give the same
                    // diagnostic as a whole image. Never reinflate the data.
                    let pixels = u64::from(self.width) * self.height as u64;
                    let check = Frame::new(self.bytes.as_ref(), pixels, self.limits.alloc_usize() as u64);
                    return Err(raster_error(check.err().unwrap_or(error)));
                }
            }
        } else {
            self.reader.compatibility()?.read_row(row).map_err(map_png_err)?.ok_or_else(|| err("the image data ended early"))?;
            if self.sample == SampleType::U16 {
                to_native_endian(row);
            }
        }
        self.rows += 1;
        Ok(())
    }

    fn end_rows(&mut self) -> Result<(), CodecError> {
        // Foundation verifies the exact end of the stream with the last row.
        if self.native_rows.take().is_none() && self.reader.compatibility()?.read_row(&mut []).map_err(map_png_err)?.is_some() {
            return Err(err("the image has more rows than its header declares"));
        }
        Ok(())
    }

    /// Decodes at least one row (the whole image if it is interlaced), then goes on while `more()`
    /// returns true. `Some` once the image is complete, after which the decoder is spent.
    pub fn step(&mut self, more: &mut dyn FnMut() -> bool) -> Result<Option<Image>, CodecError> {
        if self.done {
            return Err(err("the image was already decoded"));
        }
        // Once the pixels are complete and the tail is known, a step only reads metadata:
        // running the pixel reader again after `begin_tail` would decode an Adam7 frame twice
        // or finish the image data again on every metadata yield.
        if !self.tail && self.interlaced {
            self.static_frame()?;
        }
        if !self.tail {
            if self.interlaced {
                // An Adam7 frame is decoded in one go, over the whole output buffer.
                self.buf.resize(self.size, 0);
                let out = self.reader.compatibility()?.next_frame(&mut self.buf).map_err(map_png_err)?;
                self.buf.truncate(out.buffer_size());
                self.rows = self.height;
                if self.sample == SampleType::U16 {
                    to_native_endian(&mut self.buf);
                }
            }
            self.start_rows()?;
            while self.rows < self.height {
                let at = self.rows.checked_mul(self.line).ok_or_else(|| err("image too large"))?;
                let end = at.checked_add(self.line).ok_or_else(|| err("image too large"))?;
                // Grow by one row at a time: the zero-fill of the output is spread over the decodes
                // instead of stalling the first slice.
                if self.buf.len() < end {
                    self.buf.resize(end, 0);
                }
                self.fill_row(at, end)?;
                if self.rows < self.height && !more() {
                    return Ok(None);
                }
            }
            if !self.interlaced {
                #[cfg(test)]
                {
                    self.pixel_finalizations += 1;
                }
                self.end_rows()?;
                self.buf.truncate(self.line.saturating_mul(self.height));
            }
            // The chunks after the pixels, one bounded batch at a time: a large text chunk never
            // makes one step block, and what was accepted stays accepted when a step stops.
            self.begin_tail()?;
        }
        while !self.text.done {
            self.text_batch()?;
            if !self.text.done && !more() {
                return Ok(None);
            }
        }
        self.done = true;
        self.finish().map(Some)
    }

    /// Decodes the rows of a [`streamable`](PngDecodeRows::streamable) file a group at a time:
    /// `sink(y0, data)` gets whole rows `y0..` in final order, `group` of them at a time (the last
    /// group may be shorter; 0 counts as 1), native-endian, exactly the samples [`decode`] would
    /// return, and the decoder keeps only that group. Decodes at least one row, then goes on while
    /// `more()` returns true; `Some` with the extras once the file is read to its end, with the
    /// resolution a format that lacks one takes from its EXIF or XMP. A damaged file fails with
    /// the error [`decode`] gives, after however many rows were delivered. An orientation (an
    /// `eXIf` after the image data may set one) is for the caller to apply.
    pub fn step_stream<E: From<CodecError>>(
        &mut self,
        group: u32,
        more: &mut dyn FnMut() -> bool,
        sink: &mut PngRowSink<'_, E>,
    ) -> Result<Option<PngExtras>, E> {
        if self.done {
            return Err(err("the image was already decoded").into());
        }
        let group = usize::try_from(group.max(1)).unwrap_or(usize::MAX);
        if !self.tail {
            self.start_rows()?;
            while self.rows < self.height {
                let held = self.rows - self.group_start;
                let at = held.checked_mul(self.line).ok_or_else(|| err("image too large"))?;
                let end = at.checked_add(self.line).ok_or_else(|| err("image too large"))?;
                if self.buf.len() < end {
                    self.buf.try_reserve_exact(end - self.buf.len()).map_err(|_| CodecError::LimitExceeded("cannot allocate a group of rows".into()))?;
                    self.buf.resize(end, 0);
                }
                self.fill_row(at, end)?;
                if self.rows - self.group_start == group || self.rows == self.height {
                    let data = self.buf.get(..end).ok_or_else(|| err("invalid PNG row group"))?;
                    sink(u32::try_from(self.group_start).map_err(|_| err("image too large"))?, data)?;
                    self.group_start = self.rows;
                }
                if self.rows < self.height && !more() {
                    return Ok(None);
                }
            }
            self.end_rows()?;
            self.begin_tail()?;
        }
        while !self.text.done {
            self.text_batch()?;
            if !self.text.done && !more() {
                return Ok(None);
            }
        }
        self.done = true;
        let mut extras = self.extras();
        // As `decode_as_with` does for every format: a resolution the format lacks comes from EXIF or XMP.
        if extras.meta.dpi.is_none() {
            extras.meta.dpi = crate::resolution::from_metadata(extras.meta.exif.as_deref(), extras.meta.xmp.as_deref());
        }
        Ok(Some(extras))
    }

    /// Finishes the pixel reader and fixes where the metadata scan ends. Tolerate malformed
    /// tails once pixels are complete, but never swallow an allocation-limit failure.
    fn begin_tail(&mut self) -> Result<(), CodecError> {
        self.text_end = match &mut self.reader {
            Reader::Static(_) => self.bytes.as_ref().len(),
            Reader::Compatibility { decoder, at } => {
                if let Err(e @ png::DecodingError::LimitsExceeded) = decoder.finish() {
                    return Err(map_png_err(e));
                }
                usize::try_from(at.load(std::sync::atomic::Ordering::Relaxed)).map_err(|_| err("invalid PNG reader position"))?
            }
        };
        self.text.remaining = self.limits.alloc_usize();
        self.tail = true;
        Ok(())
    }

    /// Reads one bounded batch of the chunks after the pixels: up to [`TEXT_CHUNK_BATCH`] chunks,
    /// or one batch of one text chunk's CRC or value while either is mid-stream.
    fn text_batch(&mut self) -> Result<(), CodecError> {
        let bytes = self.bytes.clone();
        let bytes = bytes.as_ref();
        if let Some(pending) = self.text_pending.take() {
            match pending {
                TextPending::Crc(p) => self.crc_batch(p, bytes)?,
                TextPending::Value(p, mut decoder) => match inflate_text(p, bytes, decoder.as_deref_mut())? {
                    TextBatch::More(p) => self.text_pending = Some(TextPending::Value(p, decoder)),
                    TextBatch::Finished(p) => {
                        let (keyword, keyword_len, kind, text) = (p.keyword, p.keyword_len, p.kind, p.out);
                        self.text.accept(keyword, keyword_len, kind, text)?;
                    }
                    TextBatch::Invalid(produced) => self.text.charge(produced)?,
                },
            }
            return Ok(());
        }
        let mut chunks = 0;
        while chunks < TEXT_CHUNK_BATCH && !self.text.done {
            if self.scan_text_chunk(bytes)? {
                break;
            }
            chunks += 1;
        }
        Ok(())
    }

    /// Hashes one bounded batch of a text chunk's data. Only a fully CRC-valid chunk is parsed
    /// into a value, so a broken chunk is still dropped before its keyword or flags are used.
    fn crc_batch(&mut self, mut p: PendingCrc, bytes: &[u8]) -> Result<(), CodecError> {
        let Some(left) = p.data.end.checked_sub(p.at) else { return Ok(()) };
        let take = left.min(TEXT_BATCH);
        let Some(end) = p.at.checked_add(take) else { return Ok(()) };
        let Some(slice) = bytes.get(p.at..end) else { return Ok(()) };
        p.crc = nodalia_inflate::extend_crc32(p.crc, slice);
        p.at = end;
        if p.at < p.data.end {
            self.text_pending = Some(TextPending::Crc(p));
            return Ok(());
        }
        if p.crc != p.checksum {
            return Ok(());
        }
        let Some(data) = bytes.get(p.data.clone()) else { return Ok(()) };
        if let Some(value) = self.pending_text(p.kind, data, p.data.start)? {
            self.text_pending = Some(value);
        }
        Ok(())
    }

    /// The value of a CRC-valid text chunk, with its decoded keyword and where its bytes start.
    fn pending_text(&self, kind: [u8; 4], data: &[u8], data_at: usize) -> Result<Option<TextPending<B>>, CodecError> {
        // A keyword is 1..=79 Latin-1 bytes, so only the start of the chunk can hold it.
        let Some(nul) = data.iter().take(80).position(|&b| b == 0) else { return Ok(None) };
        let Some(keyword) = data.get(..nul) else { return Ok(None) };
        let Some(value_start) = nul.checked_add(1) else { return Ok(None) };
        let Some(value) = data.get(value_start..) else { return Ok(None) };
        if keyword.is_empty() {
            return Ok(None);
        }
        let (value, compressed, latin1, kind) = match &kind {
            b"tEXt" => (value, false, true, TextKind::Plain),
            b"zTXt" => {
                let Some((&0, value)) = value.split_first() else { return Ok(None) };
                (value, true, true, TextKind::Compressed)
            }
            _ => {
                let Some(([flag, method], value)) = value.split_first_chunk::<2>() else { return Ok(None) };
                if *flag > 1 || (*flag == 1 && *method != 0) {
                    return Ok(None);
                }
                let Some((language, value)) = split_nul(value) else { return Ok(None) };
                let Some((translated, value)) = split_nul(value) else { return Ok(None) };
                if !language.is_ascii() || std::str::from_utf8(translated).is_err() {
                    return Ok(None);
                }
                (value, *flag == 1, false, TextKind::International)
            }
        };
        let keyword_len = latin1_len(keyword).ok_or_else(text_limit)?;
        let keyword: String = keyword.iter().map(|&b| char::from(b)).collect();
        let Some(value_at) = data_at.checked_add(data.len().saturating_sub(value.len())) else { return Ok(None) };
        let Some(value_end) = value_at.checked_add(value.len()) else { return Ok(None) };
        let decoder = compressed.then(|| {
            let mut cursor = Cursor::new(self.bytes.clone());
            cursor.set_position(value_at as u64);
            Box::new(nodalia_zlib::ZlibDecoder::new(cursor.take(value.len() as u64)))
        });
        let pending = PendingText {
            kind,
            keyword,
            keyword_len,
            limit: self.text.remaining.saturating_sub(keyword_len),
            input: value_at..value_end,
            at: value_at,
            latin1,
            // An uncompressed iTXt value's UTF-8 is checked batch by batch, before its budget.
            utf8: (!compressed && !latin1).then(Utf8Check::default),
            over: false,
            out: Vec::new(),
        };
        Ok(Some(TextPending::Value(pending, decoder)))
    }

    /// Reads the header of the next chunk, starting a text chunk's CRC (which then reads its
    /// bytes in batches) or stepping over any other. False when the scan can go on in this
    /// batch; true when a text chunk was started and its bytes need their own batches. Sets
    /// [`TextScan::done`] at the end of the tail, at `IEND`, or at a malformed one, as the
    /// previous one-pass reader did.
    fn scan_text_chunk(&mut self, bytes: &[u8]) -> Result<bool, CodecError> {
        let Some(rest) = bytes.get(self.text_at..self.text_end) else {
            self.text.done = true;
            return Ok(false);
        };
        let Some((length, rest)) = rest.split_first_chunk::<4>() else {
            self.text.done = true;
            return Ok(false);
        };
        let length = u32::from_be_bytes(*length);
        // PNG chunk lengths are at most 2^31-1. Broken tails remain tolerated.
        if length > i32::MAX as u32 {
            self.text.done = true;
            return Ok(false);
        }
        let Ok(length) = usize::try_from(length) else {
            self.text.done = true;
            return Ok(false);
        };
        let Some((kind, rest)) = rest.split_first_chunk::<4>() else {
            self.text.done = true;
            return Ok(false);
        };
        let Some((_data, rest)) = rest.split_at_checked(length) else {
            self.text.done = true;
            return Ok(false);
        };
        let Some((checksum, _)) = rest.split_first_chunk::<4>() else {
            self.text.done = true;
            return Ok(false);
        };
        let Some(next) = self.text_at.checked_add(12).and_then(|at| at.checked_add(length)).filter(|&at| at <= self.text_end) else {
            self.text.done = true;
            return Ok(false);
        };
        let Some(data_at) = self.text_at.checked_add(8) else {
            self.text.done = true;
            return Ok(false);
        };
        self.text_at = next;
        if kind == b"IEND" {
            self.text.done = true;
            return Ok(false);
        }
        if !matches!(kind, b"tEXt" | b"zTXt" | b"iTXt") {
            return Ok(false);
        }
        let crc = nodalia_inflate::crc32(kind);
        let Some(data_end) = data_at.checked_add(length) else {
            self.text.done = true;
            return Ok(false);
        };
        // The CRC of a large chunk is hashed a bounded batch at a time too, so one metadata
        // step never scans the whole chunk.
        let pending = PendingCrc { kind: *kind, data: data_at..data_end, at: data_at, crc, checksum: u32::from_be_bytes(*checksum) };
        self.text_pending = Some(TextPending::Crc(pending));
        Ok(true)
    }

    /// What the file holds besides its pixels, with what the metadata scan accepted.
    fn extras(&mut self) -> PngExtras {
        let (icc, exif, density) = match &mut self.reader {
            Reader::Static(m) => (m.icc.take(), m.exif.take(), m.density),
            Reader::Compatibility { decoder, .. } => {
                let info = decoder.info();
                let density = info.pixel_dims.filter(|d| d.unit == png::Unit::Meter && d.xppu > 0 && d.yppu > 0).map(|d| (d.xppu, d.yppu));
                (info.icc_profile.as_deref().map(<[u8]>::to_vec), info.exif_metadata.as_deref().map(<[u8]>::to_vec), density)
            }
        };
        let dpi = density.map(|(x, y)| (dpi_of_ppm(x), dpi_of_ppm(y)));
        let mut meta = Metadata { exif, dpi, ..Default::default() };
        meta.text = std::mem::take(&mut self.text.plain);
        meta.text.extend(std::mem::take(&mut self.text.compressed));
        meta.text.extend(std::mem::take(&mut self.text.international));
        meta.xmp = self.text.xmp.take();
        let mut warnings = Vec::new();
        if self.images > 1 {
            warnings.push(DecodeWarning::MoreFrames { total: u32::try_from(self.images).ok() });
        }
        let orientation = meta.exif.as_deref().map_or(1, crate::orientation::exif_orientation);
        PngExtras { icc, meta, warnings, orientation }
    }

    /// The image itself, with what the metadata scan accepted.
    fn finish(&mut self) -> Result<Image, CodecError> {
        let height = u32::try_from(self.height).map_err(|_| err("image too large"))?;
        let mut img = Image::from_raw(self.width, height, self.layout, self.sample, std::mem::take(&mut self.buf))?;
        let extras = self.extras();
        img.icc = extras.icc;
        img.meta = extras.meta;
        img.warnings = extras.warnings;
        Ok(img)
    }
}

/// 16-bit samples from the file's big-endian bytes to the machine's.
fn to_native_endian(samples: &mut [u8]) {
    for c in samples.as_chunks_mut::<2>().0 {
        let v = u16::from_be_bytes([c[0], c[1]]);
        c.copy_from_slice(&v.to_ne_bytes());
    }
}

/// What a PNG holds besides its pixels. These can sit after the image data (`eXIf`, text), so
/// they are complete only once the pixels have been read.
pub struct PngExtras {
    pub icc: Option<Vec<u8>>,
    pub meta: Metadata,
    pub warnings: Vec<DecodeWarning>,
    /// The EXIF orientation (1-8) the pixels are stored in; 1 when there is none.
    pub orientation: u16,
}

/// Inspect APNG's declared images, including a separate default image, without decoding pixels.
pub(crate) fn has_additional_images(bytes: &[u8]) -> Result<bool, CodecError> {
    if prefix(bytes).is_ok() {
        return Ok(false);
    }
    let limits = Limits::default();
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits { bytes: limits.alloc_usize() });
    decoder.set_ignore_text_chunk(true);
    let reader = decoder.read_info().map_err(map_png_err)?;
    let info = reader.info();
    Ok(info.animation_control.is_some_and(|a| u64::from(a.num_frames) + u64::from(info.frame_control.is_none()) > 1))
}

/// The size and pixel format the rows of [`decode_rows`] come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PngHeader {
    pub width: u32,
    pub height: u32,
    pub layout: ChannelLayout,
    pub sample: SampleType,
}

/// Where [`decode_rows`] sends rows: the index of the first, then whole rows.
pub type PngRowSink<'a, E> = dyn FnMut(u32, &[u8]) -> Result<(), E> + 'a;

/// Decodes a PNG a group of rows at a time, so the caller never needs the whole decoded image:
/// `begin` gets the header once and says whether to go on (after the same size and plausibility checks [`decode`] makes),
/// then `rows(y0, data)` gets whole rows `y0..` in final order, `group` of them at a time (the
/// last group may be shorter; a `group` of 0 counts as 1), native-endian, exactly the samples [`decode`] would return. Returns the extras once the file
/// has been read to its end, or `None` (having called neither closure) when the rows can't be
/// had in final order: an interlaced (Adam7) file, and an APNG, whose first frame may be a
/// sub-rectangle. A damaged file fails with the error [`decode`] gives, after however many rows
/// were delivered. The limits are checked before the first row; an orientation, which an `eXIf`
/// after the image data may set, is for the caller to apply.
pub(crate) fn decode_rows<E: From<CodecError>>(
    bytes: &[u8],
    limits: &Limits,
    group: u32,
    begin: &mut dyn FnMut(&PngHeader) -> Result<bool, E>,
    rows: &mut PngRowSink<'_, E>,
) -> Result<Option<PngExtras>, E> {
    // The limits and plausibility checks are made here, before any row; the output is not reserved.
    let mut dec = PngDecodeRows::new_streaming(bytes, limits)?;
    if !dec.streamable() || !begin(&dec.header())? {
        return Ok(None);
    }
    // With a `more` that always says go on, the first call decodes the whole file.
    dec.step_stream(group, &mut || true, rows)
}

/// The colour table of a palette PNG (`PLTE`) and the one entry its `tRNS` makes transparent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngPalette {
    pub colors: Vec<[u8; 3]>,
    pub transparent: Option<u8>,
}

/// The colour table of a palette PNG (colour type 3), read from the headers without decoding
/// pixels. `None` for other colour types, and for a `tRNS` with partial alpha or several
/// transparent entries: an Indexed Color document holds one transparent entry.
pub fn palette(bytes: &[u8]) -> Result<Option<PngPalette>, CodecError> {
    if let Ok(pre) = prefix(bytes) {
        return Ok(pre.palette.and_then(|table| indexed_palette(table.colors, table.alpha)));
    }
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits::default());
    decoder.set_ignore_text_chunk(true);
    let reader = decoder.read_info().map_err(map_png_err)?;
    let info = reader.info();
    if info.color_type != png::ColorType::Indexed {
        return Ok(None);
    }
    let Some(plte) = info.palette.as_deref() else { return Ok(None) };
    Ok(indexed_palette(plte.as_chunks::<3>().0, info.trns.as_deref().unwrap_or_default()))
}

fn indexed_palette(colors: &[[u8; 3]], alpha: &[u8]) -> Option<PngPalette> {
    let mut transparent = None;
    for (i, &a) in alpha.iter().enumerate() {
        match a {
            255 => {}
            0 if transparent.is_none() && i < colors.len() => transparent = u8::try_from(i).ok(),
            _ => return None,
        }
    }
    Some(PngPalette { colors: colors.to_vec(), transparent })
}

/// The stereo pairing a PNG declares in its `sTER` chunk (PNG Extensions 1.4.0, §3.6), read
/// from the headers without decoding pixels. `None` when the file has no CRC-valid `sTER` with a
/// defined mode byte. The first valid chunk wins, as a later one would contradict it.
pub fn stereo(bytes: &[u8]) -> Option<PngStereo> {
    let mut rest = bytes.get(8..)?;
    while let Some((length, tail)) = rest.split_first_chunk::<4>() {
        let Some((kind, tail)) = tail.split_first_chunk::<4>() else { break };
        let length = u32::from_be_bytes(*length);
        if length > i32::MAX as u32 {
            break;
        }
        let Ok(length) = usize::try_from(length) else { break };
        let Some(data) = tail.get(..length) else { break };
        let Some((checksum, next)) = tail.get(length..).and_then(<[u8]>::split_first_chunk::<4>) else { break };
        rest = next;
        if kind == b"IEND" {
            break;
        }
        if kind != b"sTER" || data.len() != 1 {
            continue;
        }
        let crc = nodalia_inflate::extend_crc32(nodalia_inflate::crc32(kind), data);
        if crc != u32::from_be_bytes(*checksum) {
            continue;
        }
        return PngStereo::from_mode(data[0]);
    }
    None
}

fn raster_error(error: RasterError) -> CodecError {
    match error {
        RasterError::Limit => CodecError::LimitExceeded("PNG samples exceed the image budget".into()),
        RasterError::Checksum => err("invalid PNG chunk checksum"),
        _ => err("invalid PNG image data"),
    }
}

fn map_png_err(e: png::DecodingError) -> CodecError {
    match e {
        png::DecodingError::LimitsExceeded => CodecError::LimitExceeded("PNG decoder memory limit".into()),
        e => err(e),
    }
}

fn text_limit() -> CodecError {
    CodecError::LimitExceeded("PNG decoded text metadata exceeds max_alloc".into())
}

fn split_nul(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = bytes.iter().position(|&b| b == 0)?;
    Some((bytes.get(..at)?, bytes.get(at.checked_add(1)?..)?))
}

fn latin1_len(bytes: &[u8]) -> Option<usize> {
    bytes.len().checked_add(bytes.iter().filter(|&&b| b >= 128).count())
}

/// The text chunks after the pixels, accepted one bounded batch at a time: one shared budget for
/// decoded UTF-8 keywords and values (including overwritten XMP), the CRC and decompressor of a
/// chunk kept between batches. Invalid ancillary text stays optional, as it was with png's text
/// decoder.
#[derive(Default)]
struct TextScan {
    /// UTF-8 bytes left of [`Limits::max_alloc`] for the text.
    remaining: usize,
    plain: Vec<(String, String)>,
    compressed: Vec<(String, String)>,
    international: Vec<(String, String)>,
    xmp: Option<String>,
    done: bool,
}

impl TextScan {
    /// Charges `produced` bytes to the shared budget: what a chunk inflated counts even when its
    /// text is then dropped (bad UTF-8, a corrupt or truncated stream), or every rejected chunk
    /// could inflate up to the whole remaining budget again.
    fn charge(&mut self, produced: usize) -> Result<(), CodecError> {
        self.remaining = self.remaining.checked_sub(produced).ok_or_else(text_limit)?;
        Ok(())
    }

    /// Keeps a decoded value, charging the keyword and text to the shared budget; invalid UTF-8
    /// text is dropped, but what it inflated is still charged.
    fn accept(&mut self, keyword: String, keyword_len: usize, kind: TextKind, out: Vec<u8>) -> Result<(), CodecError> {
        let produced = out.len();
        let Ok(text) = String::from_utf8(out) else { return self.charge(produced) };
        self.remaining = self.remaining.checked_sub(keyword_len).and_then(|left| left.checked_sub(text.len())).ok_or_else(text_limit)?;
        match kind {
            // Some writers put XMP in Latin-1 text chunks instead of the usual iTXt.
            // Treat the reserved keyword consistently, after the same budget checks.
            _ if keyword == XMP_KEYWORD => self.xmp = Some(text),
            TextKind::Plain => self.plain.push((keyword, text)),
            TextKind::Compressed => self.compressed.push((keyword, text)),
            TextKind::International => self.international.push((keyword, text)),
        }
        Ok(())
    }
}

/// Which list a text chunk is kept in, as the previous decoder grouped them by chunk type.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextKind {
    Plain,
    Compressed,
    International,
}

// The cursor shares the file with the pixel reader. It cannot consume the
// CRC or the following chunk, even when the inflater reads ahead.
type TextDecoder<B> = nodalia_zlib::ZlibDecoder<io::Take<Cursor<SharedInput<B>>>>;

/// A text chunk being read: its CRC first, then (when valid) its value.
enum TextPending<B> {
    Crc(PendingCrc),
    Value(PendingText, Option<Box<TextDecoder<B>>>),
}

/// The CRC of a text chunk's data, hashed a bounded batch at a time before the chunk is parsed.
struct PendingCrc {
    kind: [u8; 4],
    /// The chunk's data in the file, and the next byte a batch hashes.
    data: std::ops::Range<usize>,
    at: usize,
    crc: u32,
    checksum: u32,
}

/// A text chunk's value being read, with its position in the file and (when compressed) the
/// inflator kept between batches.
struct PendingText {
    kind: TextKind,
    keyword: String,
    keyword_len: usize,
    /// The most decoded bytes this value may take: the budget left minus its keyword.
    limit: usize,
    /// The value's bytes in the file (the compressed ones for zTXt and compressed iTXt).
    input: std::ops::Range<usize>,
    /// Position for uncompressed text. Compressed text has its own cursor.
    at: usize,
    latin1: bool,
    /// Some for an uncompressed iTXt value: its UTF-8 is checked before its bytes are charged.
    utf8: Option<Utf8Check>,
    /// The value has outgrown the budget but its UTF-8 validity is still being checked, so an
    /// invalid value is still dropped instead of failing the decode.
    over: bool,
    out: Vec<u8>,
}

/// Incremental UTF-8 validation across batches, so a value that spans batches is checked as a
/// whole before it can fail the budget. A sequence straddling two batches keeps its expected
/// continuation range here.
#[derive(Default)]
struct Utf8Check {
    /// Continuation bytes still needed, and the range the next one may take.
    need: u8,
    min: u8,
    max: u8,
}

impl Utf8Check {
    /// Feeds the next bytes of the value; false at the first one that isn't valid UTF-8.
    fn feed(&mut self, bytes: &[u8]) -> bool {
        for &b in bytes {
            if self.need > 0 {
                if b < self.min || b > self.max {
                    return false;
                }
                self.need -= 1;
                (self.min, self.max) = (0x80, 0xBF);
            } else {
                match b {
                    0x00..=0x7f => {}
                    0xc2..=0xdf => {
                        self.need = 1;
                        (self.min, self.max) = (0x80, 0xBF);
                    }
                    0xe0 => {
                        self.need = 2;
                        (self.min, self.max) = (0xa0, 0xBF);
                    }
                    0xe1..=0xec | 0xee..=0xef => {
                        self.need = 2;
                        (self.min, self.max) = (0x80, 0xBF);
                    }
                    0xed => {
                        self.need = 2;
                        (self.min, self.max) = (0x80, 0x9f);
                    }
                    0xf0 => {
                        self.need = 3;
                        (self.min, self.max) = (0x90, 0xBF);
                    }
                    0xf1..=0xf3 => {
                        self.need = 3;
                        (self.min, self.max) = (0x80, 0xBF);
                    }
                    0xf4 => {
                        self.need = 3;
                        (self.min, self.max) = (0x80, 0x8f);
                    }
                    _ => return false,
                }
            }
        }
        true
    }

    /// Whether the bytes so far end on a whole character.
    fn complete(&self) -> bool {
        self.need == 0
    }
}

/// What one batch of a text value produced.
enum TextBatch {
    /// The value needs another batch.
    More(PendingText),
    /// Every byte of the value was read; `out` is its UTF-8 text.
    Finished(PendingText),
    /// A broken chunk: drop it, as the previous reader did.
    /// The bytes it inflated, which are charged to the budget even though the text is dropped.
    Invalid(usize),
}

/// How much of one text value one batch reads or inflates.
const TEXT_BATCH: usize = 8192;
/// How many chunks one batch scans when it isn't continuing a text value.
const TEXT_CHUNK_BATCH: usize = 64;

/// Reads one batch of a text value. Inflation uses a fixed scratch buffer and checks each batch
/// against the budget before growing the output, so no input-sized allocation is made first.
fn inflate_text(mut p: PendingText, bytes: &[u8], decoder: Option<&mut impl Read>) -> Result<TextBatch, CodecError> {
    let Some(input) = bytes.get(p.input.clone()) else { return Ok(TextBatch::Invalid(p.out.len())) };
    let mut scratch = [0; TEXT_BATCH];
    if let Some(reader) = decoder {
        // Foundation yields a valid prefix before reporting a damaged trailer.
        // Every produced byte has therefore already been charged when a read fails.
        let made = match reader.read(&mut scratch) {
            Ok(0) => return Ok(TextBatch::Finished(p)),
            Ok(n) => n,
            Err(_) => return Ok(TextBatch::Invalid(p.out.len())),
        };
        let Some(batch) = scratch.get(..made) else { return Ok(TextBatch::Invalid(p.out.len())) };
        if !append_checked(&mut p.out, &mut p.utf8, &mut p.over, batch, p.latin1, p.limit)? {
            return Ok(TextBatch::Invalid(p.out.len()));
        }
    } else {
        let remaining = input.len().saturating_sub(p.at.saturating_sub(p.input.start));
        let take = remaining.min(TEXT_BATCH);
        let start = p.at.saturating_sub(p.input.start);
        let Some(batch) = input.get(start..start.saturating_add(take)) else { return Ok(TextBatch::Invalid(0)) };
        p.at = p.at.saturating_add(take);
        if !append_checked(&mut p.out, &mut p.utf8, &mut p.over, batch, p.latin1, p.limit)? {
            // Stored text isn't inflated: nothing is charged for it.
            return Ok(TextBatch::Invalid(0));
        }
        if take == remaining {
            if p.utf8.as_ref().is_some_and(|check| !check.complete()) {
                return Ok(TextBatch::Invalid(0));
            }
            if p.over {
                return Err(text_limit());
            }
            return Ok(TextBatch::Finished(p));
        }
    }
    Ok(TextBatch::More(p))
}

/// Appends one batch of decoded bytes, refusing to grow past the budget. Every Latin-1 code
/// point fits in at most two UTF-8 bytes.
///
/// An uncompressed iTXt value is UTF-8 checked batch by batch before it is charged: an invalid
/// value is dropped even when it is over the budget, as the previous whole-value check did.
/// Its budget error is deferred until every byte has been seen and found valid.
fn append_checked(out: &mut Vec<u8>, utf8: &mut Option<Utf8Check>, over: &mut bool, bytes: &[u8], latin1: bool, limit: usize) -> Result<bool, CodecError> {
    if let Some(check) = utf8.as_mut()
        && !check.feed(bytes)
    {
        return Ok(false);
    }
    if *over {
        return Ok(true);
    }
    let added = if latin1 { latin1_len(bytes).ok_or_else(text_limit)? } else { bytes.len() };
    if out.len().checked_add(added).is_none_or(|len| len > limit) {
        if utf8.is_some() {
            *over = true;
            return Ok(true);
        }
        return Err(text_limit());
    }
    out.try_reserve(added).map_err(|_| text_limit())?;
    if latin1 {
        let mut buf = [0; 2];
        for &b in bytes {
            out.extend_from_slice(char::from(b).encode_utf8(&mut buf).as_bytes());
        }
    } else {
        out.extend_from_slice(bytes);
    }
    Ok(true)
}

fn is_latin1_keyword(k: &str) -> bool {
    !k.is_empty() && k.len() <= 79 && k.chars().all(|c| (' '..='~').contains(&c) || ('\u{a1}'..='\u{ff}').contains(&c))
}

/// Makes the PNG writer's output growth report an encode error on allocation failure.
struct FallibleOutput<'a>(&'a mut Vec<u8>);

impl Write for FallibleOutput<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.try_reserve(bytes.len()).map_err(|_| io::Error::other("not enough memory for PNG output"))?;
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn encode(src: &Image, plan: Plan, opts: &EncodeOptions) -> Result<Vec<u8>, CodecError> {
    let img = src.converted(plan.layout, plan.sample);
    encode_buffer(img.dimensions(), (img.layout(), img.sample_type()), img.data(), img.icc.as_deref(), &img.meta, opts)
}

/// Encode tightly packed, native-endian gray or RGB samples, with optional straight alpha
/// and an optional ICC profile. The default PNG settings match [`crate::encode`].
/// U8 samples go directly to the row filters. U16 samples need a byte swap on little-endian
/// hosts. For other layouts or depths, use [`crate::encode`] to convert the image first.
pub fn encode_samples(width: u32, height: u32, layout: ChannelLayout, sample: SampleType, data: &[u8], icc: Option<&[u8]>) -> Result<Vec<u8>, CodecError> {
    crate::image::check_buffer(width, height, layout, sample, data.len())?;
    if width == 0 || height == 0 {
        return Err(CodecError::InvalidImage("cannot encode an empty image".into()));
    }
    encode_buffer((width, height), (layout, sample), data, icc, &Metadata::default(), &EncodeOptions::default())
}

fn encode_buffer(
    (w, h): (u32, u32),
    (layout, sample): (ChannelLayout, SampleType),
    data: &[u8],
    icc: Option<&[u8]>,
    meta: &Metadata,
    opts: &EncodeOptions,
) -> Result<Vec<u8>, CodecError> {
    let bpp = layout.channels() * sample.bytes();
    let mut out = Vec::new();
    {
        let mut output = FallibleOutput(&mut out);
        let mut writer = start(&mut output, (w, h), (layout, sample), icc, meta, opts)?;
        let mut swapped = Vec::new();
        let data = if sample == SampleType::U16 && cfg!(target_endian = "little") {
            swapped.try_reserve_exact(data.len()).map_err(|_| CodecError::encode(F, "not enough memory for 16-bit PNG samples"))?;
            swapped.extend_from_slice(data);
            to_big_endian(&mut swapped);
            swapped.as_slice()
        } else {
            data
        };
        if opts.png_interlaced {
            adam7_idat(data, w as usize, h as usize, bpp, opts.png_compression, |bytes| write_idat(&mut writer, bytes, 1 << 20))?;
        } else if let Some(idat) = parallel_idat(data, w as usize, h as usize, bpp, opts.png_compression) {
            write_idat(&mut writer, &idat, MAX_IDAT)?;
        } else {
            serial_idat(&mut writer, data, w as usize * bpp, bpp, 8, opts.png_compression)?;
        }
        writer.finish().map_err(|e| CodecError::encode(F, e))?;
    }
    Ok(out)
}

/// 16-bit native-endian samples to PNG's big-endian order, in place.
fn to_big_endian(data: &mut [u8]) {
    for c in data.as_chunks_mut::<2>().0 {
        let v = u16::from_ne_bytes([c[0], c[1]]);
        c.copy_from_slice(&v.to_be_bytes());
    }
}

/// Writes the signature and every chunk ahead of the image data for a `w` × `h` PNG of
/// `layout` and `sample` (already the encode plan's), with its profile and metadata.
fn start<W: Write>(
    out: W,
    (w, h): (u32, u32),
    (layout, sample): (ChannelLayout, SampleType),
    icc: Option<&[u8]>,
    meta: &Metadata,
    opts: &EncodeOptions,
) -> Result<PngWriter<W>, CodecError> {
    use nodalia_raster::encode::Layout;
    let layout = match layout {
        ChannelLayout::Gray => Layout::Gray,
        ChannelLayout::GrayA => Layout::GrayAlpha,
        ChannelLayout::Rgb => Layout::Rgb,
        ChannelLayout::Rgba => Layout::Rgba,
        l => return Err(CodecError::encode(F, format!("unsupported layout {l:?}"))),
    };
    let deep = match sample {
        SampleType::U8 => false,
        SampleType::U16 => true,
        s => return Err(CodecError::encode(F, format!("unsupported sample {s:?}"))),
    };
    // The pixels are in display order. Normalize orientation and resolution
    // while continuing to borrow unchanged metadata and the original profile.
    let exif = meta.exif.as_ref().filter(|_| opts.embed_metadata).map(|bytes| crate::resolution::export_exif(bytes, meta.dpi));
    let fields = WireMetadata {
        icc: icc.filter(|_| opts.embed_icc),
        exif: exif.as_deref(),
        density: meta.dpi.filter(|_| opts.embed_metadata).and_then(physical_dimensions),
        stereo: opts.png_stereo.map(PngStereo::mode),
    };
    let mut writer = PngWriter::new(out, w, h, WireFormat::Direct { layout, deep }, opts.png_interlaced, fields).map_err(|e| CodecError::encode(F, e))?;
    if opts.embed_metadata {
        for (k, v) in &meta.text {
            if is_latin1_keyword(k) {
                writer.text(k, v, false).map_err(|e| CodecError::encode(F, e))?;
            }
        }
        if let Some(xmp) = &meta.xmp {
            writer.text(XMP_KEYWORD, &crate::resolution::export_xmp(xmp, meta.dpi), true).map_err(|e| CodecError::encode(F, e))?;
        }
    }
    Ok(writer)
}

/// Largest IDAT chunk written. A chunk holds at most 2^31 - 1 bytes, so a zlib stream past that
/// (a multi-gigapixel image) is split over several IDAT chunks, which readers join back.
const MAX_IDAT: usize = 1 << 30;

/// `zlib` as IDAT chunks of at most `max` bytes.
fn write_idat<W: Write>(writer: &mut PngWriter<W>, zlib: &[u8], max: usize) -> Result<(), CodecError> {
    writer.image_data(zlib, max).map_err(|e| CodecError::encode(F, e))
}

/// A PNG encoded a band of rows at a time, for images too large to hold whole (a multi-gigapixel
/// print): each band is converted to the encode plan, filtered and deflated on all cores as it
/// arrives and written as IDAT chunks, so only about one band is ever held. The deflate bands are
/// [`parallel_idat`]'s, so the zlib stream is the one [`crate::encode`] writes for a large image.
/// Never interlaced (Adam7 needs the whole image).
pub struct PngRows<W: Write> {
    writer: PngWriter<W>,
    plan: Plan,
    width: u32,
    height: u32,
    /// Rows received so far.
    rows: u32,
    level: PngCompression,
    /// Converted, big-endian rows that don't fill a deflate band yet.
    pending: Vec<u8>,
    /// The last row deflated: the row above `pending` for the filters.
    prev: Vec<u8>,
    adler: u32,
    /// Whether the zlib header is written.
    started: bool,
}

impl<W: Write> PngRows<W> {
    /// Writes the header of a `first.width()` × `height` PNG to `out`. The layout, sample type,
    /// profile and metadata come from `first`, the first band (not written yet: [`Self::push`]
    /// it like the others), through the same plan as [`crate::encode`].
    pub fn new(out: W, first: &Image, height: u32, opts: &EncodeOptions) -> Result<Self, CodecError> {
        if opts.png_interlaced {
            return Err(CodecError::unsupported(F, "an interlaced PNG can't be written a band of rows at a time"));
        }
        let width = first.width();
        if width == 0 || height == 0 {
            return Err(CodecError::InvalidImage("cannot encode an empty image".into()));
        }
        let plan = crate::fidelity::plan(first, F, opts);
        let writer = start(out, (width, height), (plan.layout, plan.sample), first.icc.as_deref(), &first.meta, opts)?;
        Ok(Self { writer, plan, width, height, rows: 0, level: opts.png_compression, pending: Vec::new(), prev: Vec::new(), adler: 1, started: false })
    }

    /// Encodes the next rows of the image: `band` is as wide as the image, in any layout and
    /// sample type (converted like the first band).
    pub fn push(&mut self, band: &Image) -> Result<(), CodecError> {
        if band.width() != self.width {
            return Err(CodecError::InvalidImage(format!("a {} px wide band for a {} px wide image", band.width(), self.width)));
        }
        let rows = self.rows.checked_add(band.height()).filter(|&r| r <= self.height);
        let Some(rows) = rows else {
            return Err(CodecError::InvalidImage(format!("more than the image's {} rows", self.height)));
        };
        let img = band.converted(self.plan.layout, self.plan.sample);
        let at = self.pending.len();
        self.pending.try_reserve(img.data().len()).map_err(|_| CodecError::encode(F, "not enough memory for a band of rows"))?;
        self.pending.extend_from_slice(img.data());
        if self.plan.sample == SampleType::U16 {
            to_big_endian(self.pending.get_mut(at..).unwrap_or_default());
        }
        self.rows = rows;
        self.deflate_pending()
    }

    /// Deflates the whole bands held, and the rest once every row is in.
    fn deflate_pending(&mut self) -> Result<(), CodecError> {
        let bpp = self.plan.layout.channels() * self.plan.sample.bytes();
        let stride = self.width as usize * bpp;
        let per_band = band_rows(stride);
        let held = self.pending.len() / stride.max(1);
        let finish = self.rows == self.height;
        let take = if finish { held } else { held / per_band * per_band };
        if take == 0 {
            return Ok(());
        }
        let rows = self.pending.get(..take * stride).unwrap_or_default();
        let prev = (!self.prev.is_empty()).then_some(self.prev.as_slice());
        let parts = deflate_rows(rows, prev, stride, bpp, per_band, deflate_level(self.level), finish, encode_threads())
            .ok_or_else(|| CodecError::encode(F, "a band of rows could not be compressed"))?;
        let mut zlib = Vec::new();
        zlib.try_reserve_exact(parts.iter().map(|p| p.z.len()).sum::<usize>() + 6).map_err(|_| CodecError::encode(F, "not enough memory for PNG data"))?;
        if !self.started {
            zlib.extend_from_slice(&zlib_header(self.level));
            self.started = true;
        }
        for p in &parts {
            zlib.extend_from_slice(&p.z);
            self.adler = adler32_combine(self.adler, p.adler, p.len);
        }
        if finish {
            zlib.extend_from_slice(&self.adler.to_be_bytes());
        }
        write_idat(&mut self.writer, &zlib, MAX_IDAT)?;
        self.prev.clear();
        self.prev.extend_from_slice(rows.get(rows.len() - stride..).unwrap_or_default());
        self.pending.drain(..take * stride);
        Ok(())
    }

    /// Ends the file. Fails when fewer rows than the image's height were pushed.
    pub fn finish(self) -> Result<(), CodecError> {
        if self.rows != self.height || !self.pending.is_empty() {
            return Err(CodecError::InvalidImage(format!("{} of the image's {} rows were written", self.rows, self.height)));
        }
        self.writer.finish().map_err(|e| CodecError::encode(F, e))
    }
}

/// For large images, trial both encodings on four small strips. Noise can
/// compress better with a constant filter byte and untouched colour channels.
/// Each strip resets the predictor. A tie favours a single unfiltered row.
fn prefer_raw_rows(data: &[u8], stride: usize, bpp: usize, level: PngCompression) -> bool {
    if level == PngCompression::None {
        return true;
    }
    if data.len() < 1 << 20 || stride == 0 || !matches!(bpp, 1 | 2 | 3 | 4 | 6 | 8) {
        return false;
    }
    let h = data.len() / stride;
    let width = stride.min(128 * bpp);
    if h < 8 {
        return false;
    }
    let mut raw = Vec::new();
    let mut adaptive = Vec::new();
    for i in 0..4 {
        let start = (h - 8) / 3 * i * stride + ((stride - width) / bpp / 3 * i) * bpp;
        let mut strip = Vec::with_capacity(width * 8);
        for y in 0..8 {
            let at = start + y * stride;
            let row = &data[at..at + width];
            strip.extend_from_slice(row);
            raw.push(0);
            raw.extend_from_slice(row);
        }
        if nodalia_raster::filters::filter_rows(&strip, width, bpp, |tag, row| {
            adaptive.push(tag);
            adaptive.extend_from_slice(row);
        })
        .is_err()
        {
            return true;
        }
    }
    let effort = deflate_level(level);
    nodalia_zlib::compress(&raw, effort).len() <= nodalia_zlib::compress(&adaptive, effort).len()
}

/// Stream the seven Adam7 passes. Each pass gets a fresh predictor, while
/// IDAT chunks share a single zlib stream and trailer across all passes.
fn adam7_idat(
    data: &[u8],
    w: usize,
    h: usize,
    bpp: usize,
    level: PngCompression,
    mut write: impl FnMut(&[u8]) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    const PASSES: [(usize, usize, usize, usize); 7] = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];
    if w == 0 || h == 0 || bpp == 0 || w.checked_mul(h).and_then(|n| n.checked_mul(bpp)) != Some(data.len()) {
        return Err(CodecError::encode(F, "invalid interlaced PNG dimensions"));
    }
    let stride = w * bpp;
    let raw = prefer_raw_rows(data, stride, bpp, level);
    let mut encoder = nodalia_zlib::Encoder::new(deflate_level(level));
    let mut pending = Vec::new();
    for (x0, y0, dx, dy) in PASSES {
        if x0 >= w || y0 >= h {
            continue;
        }
        let rows = (h - y0).div_ceil(dy);
        let width = (w - x0).div_ceil(dx) * bpp;
        let fill = |i: usize, row: &mut [u8]| {
            let start = (y0 + i * dy) * stride;
            let source = &data[start + x0 * bpp..start + stride];
            for (dst, src) in row.chunks_exact_mut(bpp).zip(source.chunks_exact(bpp).step_by(dx)) {
                dst.copy_from_slice(src);
            }
        };
        let mut push = |tag: u8, row: &[u8]| {
            encoder.push(&mut pending, &[tag]);
            encoder.push(&mut pending, row);
            if pending.len() >= 1 << 20 {
                write(&pending)?;
                pending.clear();
            }
            Ok::<(), CodecError>(())
        };
        if raw {
            let mut line = Vec::new();
            line.try_reserve_exact(width).map_err(|_| CodecError::encode(F, "not enough memory for PNG row"))?;
            line.resize(width, 0);
            for i in 0..rows {
                fill(i, &mut line);
                push(0, &line)?;
            }
        } else {
            let mut status = Ok(());
            nodalia_raster::filters::filter_generated_rows(rows, width, bpp, fill, |tag, row| {
                if status.is_ok() {
                    status = push(tag, row);
                }
            })
            .map_err(|e| CodecError::encode(F, format!("cannot filter PNG pass: {e:?}")))?;
            status?;
        }
    }
    encoder.finish(&mut pending);
    write(&pending)
}

/// Images at least this large (bytes) are filtered and deflated on all cores.
const PARALLEL_MIN_BYTES: usize = 4 << 20;

/// Apply the same adaptive row filters and independent bands on every platform.
/// Small images and web builds stay on one thread. Use the serial writer as
/// the fallback for uncompressed data and allocation failures.
fn parallel_idat(data: &[u8], w: usize, h: usize, bpp: usize, level: PngCompression) -> Option<Vec<u8>> {
    if level == PngCompression::None || w == 0 || h == 0 {
        return None;
    }
    let threads = if data.len() < PARALLEL_MIN_BYTES { 1 } else { encode_threads() };
    banded_idat(data, w, h, bpp, level, threads)
}

/// Filtered bytes per deflate band. The bands depend only on the image, never on the number of
/// threads, so the same image and options give the same bytes whatever the machine's core count.
const BAND_BYTES: usize = 512 << 10;

/// The deflate effort for `level`.
fn deflate_level(level: PngCompression) -> u8 {
    match level {
        PngCompression::None => 0,
        PngCompression::Fast => 3,
        PngCompression::Default => 6,
        PngCompression::Best => 9,
    }
}

/// The zlib stream header: deflate, 32 K window; FLEVEL only advertises the effort.
fn zlib_header(level: PngCompression) -> [u8; 2] {
    match level {
        PngCompression::None | PngCompression::Fast => [0x78, 0x01],
        PngCompression::Best => [0x78, 0xDA],
        PngCompression::Default => [0x78, 0x9C],
    }
}

/// Rows per deflate band for rows of `stride` bytes.
fn band_rows(stride: usize) -> usize {
    (BAND_BYTES / stride.saturating_add(1)).max(1)
}

/// Worker threads for the banded encoders: one on wasm (no threads), else the machine's cores.
fn encode_threads() -> usize {
    if cfg!(target_arch = "wasm32") { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 32) }
}

/// [`parallel_idat`] on `threads` worker threads.
fn banded_idat(data: &[u8], w: usize, h: usize, bpp: usize, level: PngCompression, threads: usize) -> Option<Vec<u8>> {
    let stride = w * bpp;
    let parts = deflate_rows(data.get(..h * stride)?, None, stride, bpp, band_rows(stride), deflate_level(level), true, threads)?;
    let mut out = Vec::new();
    out.try_reserve_exact(parts.iter().map(|p| p.z.len()).sum::<usize>() + 6).ok()?;
    out.extend_from_slice(&zlib_header(level));
    let mut adler = 1u32;
    for p in &parts {
        out.extend_from_slice(&p.z);
        adler = adler32_combine(adler, p.adler, p.len);
    }
    out.extend_from_slice(&adler.to_be_bytes());
    Some(out)
}

/// One band of rows filtered and deflated: the raw deflate bytes, and the Adler-32 and length of
/// the filtered bytes they hold.
struct Deflated {
    z: Vec<u8>,
    adler: u32,
    len: usize,
}

/// `rows` (whole rows of `stride` bytes; `prev` is the row above the first, if any) filtered and
/// deflated in independent bands of `band_rows` rows on up to `threads` workers (inline for one).
/// The last band finishes the deflate stream when `finish`; every other band ends on a sync flush.
/// Returns `None` if the buffers for a band could not be reserved.
#[allow(clippy::too_many_arguments)]
fn deflate_rows(
    rows: &[u8],
    prev: Option<&[u8]>,
    stride: usize,
    bpp: usize,
    band_rows: usize,
    effort: u8,
    finish: bool,
    threads: usize,
) -> Option<Vec<Deflated>> {
    let h = rows.len() / stride.max(1);
    let bands: Vec<(usize, usize)> = (0..h).step_by(band_rows.max(1)).map(|y| (y, (y + band_rows).min(h))).collect();
    let band = |&(y0, y1): &(usize, usize)| -> Option<Deflated> {
        let mut filtered = Vec::new();
        filtered.try_reserve_exact((y1 - y0) * (stride + 1)).ok()?;
        let above = if y0 == 0 { prev } else { Some(rows.get((y0 - 1) * stride..y0 * stride)?) };
        nodalia_raster::filters::filter_band(rows.get(y0 * stride..y1 * stride)?, above, stride, bpp, |tag, row| {
            filtered.push(tag);
            filtered.extend_from_slice(row);
        })
        .ok()?;
        let adler = adler32(1, &filtered);
        let z = deflate_band(&filtered, effort, finish && y1 == h)?;
        Some(Deflated { z, adler, len: filtered.len() })
    };
    if threads <= 1 || bands.len() <= 1 {
        return bands.iter().map(band).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut parts: Vec<(usize, Deflated)> = std::thread::scope(|sc| {
        let workers: Vec<_> = (0..threads.min(bands.len()))
            .map(|_| {
                sc.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(b) = bands.get(i) else { break };
                        let Some(d) = band(b) else { return Vec::new() };
                        out.push((i, d));
                    }
                    out
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    if parts.len() != bands.len() {
        return None;
    }
    parts.sort_by_key(|p| p.0);
    Some(parts.into_iter().map(|p| p.1).collect())
}

/// Every non-final band ends at a byte boundary without setting BFINAL.
/// Only the last worker emits an end-of-stream marker.
fn deflate_band(filtered: &[u8], effort: u8, last: bool) -> Option<Vec<u8>> {
    let mut z = Vec::new();
    let capacity = filtered.len().checked_add(filtered.len() / 8)?.checked_add(1024)?;
    z.try_reserve_exact(capacity).ok()?;
    let mut encoder = nodalia_deflate::Encoder::new(effort);
    encoder.push(&mut z, filtered);
    if last {
        encoder.finish(&mut z);
    } else {
        encoder.sync(&mut z);
    }
    Some(z)
}

const ADLER_MOD: u32 = 65_521;

fn adler32(start: u32, data: &[u8]) -> u32 {
    nodalia_inflate::extend_adler32(start, data)
}

/// Adler-32 of A ‖ B from adler(A), adler(B) and |B| (zlib's `adler32_combine`).
fn adler32_combine(a1: u32, a2: u32, len2: usize) -> u32 {
    let rem = (len2 % ADLER_MOD as usize) as u64;
    let m = u64::from(ADLER_MOD);
    let (s1a, s2a) = (u64::from(a1 & 0xffff), u64::from(a1 >> 16));
    let (s1b, s2b) = (u64::from(a2 & 0xffff), u64::from(a2 >> 16));
    let s1 = (s1a + s1b + m - 1) % m;
    let s2 = (s2a + s2b + (rem * s1a) % m + m - rem) % m;
    ((s2 as u32) << 16) | s1 as u32
}

/// Encode borrowed rows when parallel compression is unavailable. For a small
/// palette, pack one index per source byte into the filter's zeroed row.
/// One zlib stream spans every IDAT. Stride and distance refer to the source.
fn serial_idat<W: Write>(
    writer: &mut PngWriter<W>,
    bytes: &[u8],
    stride: usize,
    distance: usize,
    bits: usize,
    level: PngCompression,
) -> Result<(), CodecError> {
    const LIMIT: usize = 1 << 20;
    if !matches!(bits, 1 | 2 | 4 | 8) || stride == 0 || bytes.is_empty() || !bytes.len().is_multiple_of(stride) {
        return Err(CodecError::encode(F, "invalid PNG row length"));
    }
    let mut encoder = nodalia_zlib::Encoder::new(deflate_level(level));
    let mut pending = Vec::new();
    let mut status = Ok(());
    let mut emit = |tag: u8, row: &[u8]| {
        if status.is_err() {
            return;
        }
        encoder.push(&mut pending, &[tag]);
        encoder.push(&mut pending, row);
        if pending.len() >= LIMIT {
            status = write_idat(writer, &pending, LIMIT);
            pending.clear();
        }
    };
    if bits < 8 {
        let per_byte = 8 / bits;
        let fill = |y: usize, packed: &mut [u8]| {
            let row = &bytes[y * stride..(y + 1) * stride];
            for (dest, group) in packed.iter_mut().zip(row.chunks(per_byte)) {
                for (i, index) in group.iter().enumerate() {
                    *dest |= *index << (8 - bits * (i + 1));
                }
            }
        };
        nodalia_raster::filters::filter_generated_rows(bytes.len() / stride, stride.div_ceil(per_byte), 1, fill, emit)
    } else if level == PngCompression::None {
        for row in bytes.chunks_exact(stride) {
            emit(0, row);
        }
        Ok(())
    } else {
        nodalia_raster::filters::filter_rows(bytes, stride, distance, emit)
    }
    .map_err(|e| CodecError::encode(F, format!("cannot filter PNG rows: {e:?}")))?;
    status?;
    encoder.finish(&mut pending);
    write_idat(writer, &pending, LIMIT)
}

/// Writes a palette PNG (1/2/4/8 bits): `indices` row-major, `palette` RGB entries (≤ 256),
/// optional fully transparent entry (`tRNS`) and optional resolution in dpi (`pHYs`, written when
/// both axes are positive and finite). Used for Indexed Color documents.
pub fn encode_indexed(
    width: u32,
    height: u32,
    indices: &[u8],
    palette: &[[u8; 3]],
    transparent: Option<u8>,
    dpi: Option<(f32, f32)>,
    stereo: Option<PngStereo>,
) -> Result<Vec<u8>, CodecError> {
    if width == 0 || height == 0 || (width as usize).checked_mul(height as usize) != Some(indices.len()) {
        return Err(CodecError::InvalidImage("index data does not match the size".into()));
    }
    if palette.is_empty() || palette.len() > 256 || indices.iter().any(|&i| usize::from(i) >= palette.len()) {
        return Err(CodecError::InvalidImage("palette must have 1..=256 entries covering every index".into()));
    }
    let bits = match palette.len() {
        1..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => 8,
    };
    let format = WireFormat::Indexed { bits, palette, transparent: transparent.filter(|&t| usize::from(t) < palette.len()) };
    let fields = WireMetadata { density: dpi.and_then(physical_dimensions), stereo: stereo.map(PngStereo::mode), ..Default::default() };
    let mut out = Vec::new();
    {
        let mut writer = PngWriter::new(FallibleOutput(&mut out), width, height, format, false, fields).map_err(|e| CodecError::encode(F, e))?;
        serial_idat(&mut writer, indices, width as usize, 1, usize::from(bits), PngCompression::Default)?;
        writer.finish().map_err(|e| CodecError::encode(F, e))?;
    }
    Ok(out)
}

#[cfg(test)]
mod stereo_tests {
    use super::*;

    /// One CRC-valid chunk as it appears in a file.
    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
        out
    }

    fn png_with(stereo: &[u8]) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend_from_slice(&chunk(b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 1, 8, 2, 0, 0, 0]));
        if !stereo.is_empty() {
            out.extend_from_slice(&chunk(b"sTER", stereo));
        }
        out.extend_from_slice(&chunk(b"IDAT", &[0x78, 0x01, 0x01, 0x00, 0xff, 0xff, 0, 3, 1, 0, 0]));
        out.extend_from_slice(&chunk(b"IEND", &[]));
        out
    }

    #[test]
    fn reads_both_defined_views() {
        assert_eq!(stereo(&png_with(&[0])), Some(PngStereo::CrossFuse));
        assert_eq!(stereo(&png_with(&[1])), Some(PngStereo::DivergingFuse));
        assert_eq!(stereo(&png_with(&[])), None);
        // Reserved and unknown mode bytes are not a pairing we can keep.
        assert_eq!(stereo(&png_with(&[2])), None);
        assert_eq!(stereo(&png_with(&[255])), None);
        // A two-byte payload is not sTER data.
        assert_eq!(stereo(&png_with(&[0, 0])), None);
        assert_eq!(stereo(b"not a png"), None);
    }

    #[test]
    fn ster_mode_bytes_describe_eye_order_not_vertical_packing() {
        // PNG Extensions 1.4.0 §3.6: both views occupy horizontal halves.
        // Each view is eight columns, so the second starts on an eight-column boundary.
        for (mode, left_pixel, right_pixel) in [(0, [0, 0, 255], [255, 0, 0]), (1, [255, 0, 0], [0, 0, 255])] {
            let pixels: Vec<u8> = [left_pixel; 8].into_iter().chain([right_pixel; 8]).flatten().collect();
            let img = Image::from_raw(16, 1, ChannelLayout::Rgb, SampleType::U8, pixels.clone()).unwrap();
            let pairing = if mode == 0 { PngStereo::CrossFuse } else { PngStereo::DivergingFuse };
            let opts = EncodeOptions { png_stereo: Some(pairing), ..Default::default() };
            let bytes = crate::encode(&img, Format::Png, &opts).unwrap();
            let chunk = bytes.windows(4).position(|w| w == b"sTER").unwrap();
            assert_eq!(bytes[chunk + 4], mode, "the specification's literal mode byte");
            let decoded = decode(&bytes, &Limits::default()).unwrap();
            assert_eq!(decoded.dimensions(), (16, 1));
            assert_eq!(decoded.data(), pixels);
        }
    }

    #[test]
    fn a_broken_crc_is_not_a_stereo_mark() {
        let mut bytes = png_with(&[0]);
        let kind = bytes.windows(4).position(|w| w == b"sTER").unwrap();
        // The CRC trails the type and the one-byte payload of the chunk.
        bytes[kind + 8] ^= 0xff;
        assert_eq!(stereo(&bytes), None);
    }

    #[test]
    fn encode_writes_the_chunk_before_idat_and_it_reads_back() {
        let img = Image::from_raw(2, 1, ChannelLayout::Rgb, SampleType::U8, vec![9; 6]).unwrap();
        for view in [PngStereo::CrossFuse, PngStereo::DivergingFuse] {
            let opts = EncodeOptions { png_stereo: Some(view), ..Default::default() };
            let bytes = crate::encode(&img, Format::Png, &opts).unwrap();
            assert_eq!(stereo(&bytes), Some(view));
            let back = decode(&bytes, &Limits::default()).unwrap();
            assert_eq!(back.data(), img.data());
            let ter = bytes.windows(4).position(|w| w == b"sTER").unwrap();
            let idat = bytes.windows(4).position(|w| w == b"IDAT").unwrap();
            assert!(ter < idat, "sTER before IDAT");
        }
        let plain = crate::encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
        assert_eq!(stereo(&plain), None);
    }

    #[test]
    fn interlaced_and_indexed_encoders_keep_the_mark() {
        let img = Image::from_raw(2, 2, ChannelLayout::Rgb, SampleType::U8, vec![9; 12]).unwrap();
        let opts = EncodeOptions { png_stereo: Some(PngStereo::DivergingFuse), png_interlaced: true, ..Default::default() };
        let bytes = crate::encode(&img, Format::Png, &opts).unwrap();
        assert_eq!(stereo(&bytes), Some(PngStereo::DivergingFuse));
        let pal = [[255, 0, 0], [0, 0, 255]];
        let bytes = encode_indexed(2, 1, &[0, 1], &pal, None, None, Some(PngStereo::CrossFuse)).unwrap();
        assert_eq!(stereo(&bytes), Some(PngStereo::CrossFuse));
        assert_eq!(palette(&bytes).unwrap().map(|p| p.colors), Some(pal.to_vec()));
    }
}

#[cfg(test)]
mod indexed_tests {
    use super::*;

    #[test]
    fn indexed_and_continuous_axes_agree_in_whole_and_fractional_dpi() {
        let dpi = (300., 101.6);
        let bytes = encode_indexed(2, 1, &[0, 1], &[[1, 2, 3], [4, 5, 6]], None, Some(dpi), None).unwrap();
        assert_eq!(nodalia_raster::png::pixels_per_metre(&bytes), Some((11811, 4000)));
        assert_eq!(decode(&bytes, &Limits::default()).unwrap().meta.dpi, Some(dpi));
        for v in [f32::NAN, f32::INFINITY, f32::MAX, 0.001, -1.] {
            assert!(physical_dimensions((v, 72.)).is_none());
            assert!(physical_dimensions((72., v)).is_none());
        }
    }

    #[test]
    fn png8_roundtrips_through_the_decoder() {
        let pal = [[255, 0, 0], [0, 0, 255], [0, 0, 0]];
        let idx = [0u8, 1, 2, 1, 0, 2];
        let bytes = encode_indexed(3, 2, &idx, &pal, Some(2), None, None).unwrap();
        let img = decode(&bytes, &Limits::default()).unwrap();
        assert_eq!(img.dimensions(), (3, 2));
        let px = img.convert(ChannelLayout::Rgba, SampleType::U8);
        assert_eq!(&px.data()[..8], &[255, 0, 0, 255, 0, 0, 255, 255]);
        assert_eq!(px.data()[11], 0, "transparent entry");
        assert!(encode_indexed(3, 2, &[9; 6], &pal, None, None, None).is_err());
        assert!(encode_indexed(3, 3, &idx, &pal, None, None, None).is_err());
    }

    #[test]
    fn indexed_depth_tracks_the_full_palette_with_odd_rows() {
        for (count, bits) in [(1, 1), (2, 1), (3, 2), (4, 2), (5, 4), (16, 4), (17, 8), (256, 8)] {
            let pal: Vec<_> = (0..count).map(|i| [i as u8, 41, 79]).collect();
            for w in [1, 3, 7, 8, 9, 17, 257] {
                let indices: Vec<_> = (0..w * 5).map(|i| ((i * 13 + i / w) % count) as u8).collect();
                let png = encode_indexed(w as u32, 5, &indices, &pal, Some(0), None, None).unwrap();
                assert_eq!(png[24], bits);
                assert_eq!(palette(&png).unwrap().unwrap().colors, pal);
                let rgba = image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap().to_rgba8();
                assert_eq!(rgba.dimensions(), (w as u32, 5));
                for (pixel, &index) in rgba.pixels().zip(&indices) {
                    assert_eq!(pixel.0, [index, 41, 79, if index == 0 { 0 } else { 255 }]);
                }
            }
        }
        assert!(encode_indexed(u32::MAX, u32::MAX, &[0], &[[0; 3]], None, None, None).is_err());
    }

    #[test]
    fn plain_rows_use_one_stream_with_zero_filter_tags() {
        let pixels: Vec<_> = (0..2 * 1024 * 1024).map(|i| (i / 7) as u8).collect();
        let img = Image::from_raw(1024, 512, ChannelLayout::Rgba, SampleType::U8, pixels.clone()).unwrap();
        let opts = EncodeOptions { png_compression: PngCompression::None, ..Default::default() };
        let png = crate::encode(&img, Format::Png, &opts).unwrap();
        let parts: Vec<_> = nodalia_raster::png::chunks(&png).filter(|(k, _)| *k == b"IDAT").map(|(_, v)| v).collect();
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|v| v.len() <= 1 << 20));
        let stream = parts.concat();
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(stream.as_slice()).read_to_end(&mut raw).unwrap();
        assert_eq!(raw.len(), pixels.len() + 512);
        for (row, source) in raw.as_chunks::<4097>().0.iter().zip(pixels.as_chunks::<4096>().0) {
            assert_eq!(row[0], 0);
            assert_eq!(&row[1..], source.as_slice());
        }
    }

    fn png(color: png::ColorType, trns: Option<&[u8]>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, 2, 1);
        e.set_color(color);
        e.set_depth(png::BitDepth::Eight);
        e.set_palette(vec![1, 2, 3, 4, 5, 6]);
        if let Some(t) = trns {
            e.set_trns(t.to_vec());
        }
        let data = if color == png::ColorType::Rgb { vec![0; 6] } else { vec![0, 1] };
        e.write_header().unwrap().write_image_data(&data).unwrap();
        out
    }

    #[test]
    fn palette_reads_the_table_and_its_one_transparent_entry() {
        let bytes = encode_indexed(2, 1, &[0, 1], &[[1, 2, 3], [4, 5, 6]], Some(1), None, None).unwrap();
        let colors = vec![[1, 2, 3], [4, 5, 6]];
        assert_eq!(palette(&bytes).unwrap(), Some(PngPalette { colors: colors.clone(), transparent: Some(1) }));
        assert_eq!(palette(&png(png::ColorType::Indexed, None)).unwrap(), Some(PngPalette { colors, transparent: None }));
        // A truecolour PNG's suggested palette is not a colour table.
        assert_eq!(palette(&png(png::ColorType::Rgb, None)).unwrap(), None);
        // Partial alpha or two transparent entries don't fit one transparent index.
        assert_eq!(palette(&png(png::ColorType::Indexed, Some(&[255, 128]))).unwrap(), None);
        assert_eq!(palette(&png(png::ColorType::Indexed, Some(&[0, 0]))).unwrap(), None);
    }
}

#[cfg(test)]
mod parallel_tests {
    use super::*;

    fn filter_row(row: &[u8], prev: Option<&[u8]>, bpp: usize, _: &mut [u8], out: &mut Vec<u8>) {
        nodalia_raster::filters::filter_band(row, prev, row.len(), bpp, |tag, bytes| {
            out.push(tag);
            out.extend_from_slice(bytes);
        })
        .unwrap();
    }

    #[test]
    fn borrowed_png_samples_match_owned_images_at_both_depths() {
        for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
            for sample in [SampleType::U8, SampleType::U16] {
                let len = 5 * 3 * layout.channels() * sample.bytes();
                let pixels: Vec<_> = (0..len).map(|i| (i * 43 + 17) as u8).collect();
                for icc in [None, Some(b"fixture-profile".as_slice())] {
                    let img = Image::from_raw(5, 3, layout, sample, pixels.clone()).unwrap().with_icc(icc.map(<[u8]>::to_vec));
                    let bytes = crate::encode_png_samples(5, 3, layout, sample, &pixels, icc).unwrap();
                    assert_eq!(bytes, crate::encode(&img, F, &EncodeOptions::default()).unwrap());
                    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
                    assert_eq!(decoded.as_bytes(), pixels);
                    let reader = png::Decoder::new(Cursor::new(&bytes)).read_info().unwrap();
                    assert_eq!(reader.info().icc_profile.as_deref(), icc);
                }
            }
        }
    }

    #[test]
    fn borrowed_png_samples_keep_hidden_rgb_and_reject_bad_buffers() {
        let rgba = |w, h, data: &[u8]| encode_samples(w, h, ChannelLayout::Rgba, SampleType::U8, data, None);
        let pixels = [17, 27, 37, 0, 110, 150, 200, 128, 5, 4, 3, 255];
        let bytes = rgba(3, 1, &pixels).unwrap();
        let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
        assert_eq!(decoded.to_rgba8().as_raw(), &pixels);
        for (w, h, len) in [(0, 1, 0), (1, 0, 0), (u32::MAX, u32::MAX, 0), (2, 1, 7), (2, 1, 9)] {
            assert!(matches!(rgba(w, h, &pixels[..len]), Err(CodecError::InvalidImage(_))));
        }
        assert!(encode_samples(1, 1, ChannelLayout::Cmyk, SampleType::U8, &[0; 4], None).is_err());
        assert!(encode_samples(1, 1, ChannelLayout::Gray, SampleType::F32, &[0; 4], None).is_err());
    }

    #[test]
    fn interlaced_rows_round_trip_thin_and_odd_sizes() {
        for (w, h) in [(1, 1), (1, 19), (17, 1), (19, 13)] {
            for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
                for sample in [SampleType::U8, SampleType::U16] {
                    let len = w as usize * h as usize * layout.channels() * sample.bytes();
                    let pixels = (0..len).map(|i| (i * 37 + i / 11) as u8).collect();
                    let img = Image::from_raw(w, h, layout, sample, pixels).unwrap();
                    let opts = EncodeOptions { png_interlaced: true, ..Default::default() };
                    let encoded = crate::encode(&img, Format::Png, &opts).unwrap();
                    assert_eq!(encoded[28], 1);
                    let back = decode(&encoded, &Limits::default()).unwrap();
                    assert_eq!(back.data(), img.data());
                }
            }
        }
    }

    #[test]
    fn large_adam7_preflight_keeps_noise_raw_and_filters_gradients() {
        let level = PngCompression::Default;
        let mut seed = 1_234_567_u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        let mut pixels: Vec<_> = (0..512 * 512).flat_map(|_| [random(), random(), random(), 255]).collect();
        assert!(prefer_raw_rows(&pixels, 512 * 4, 4, level));
        for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *pixel = [(i % 512 / 2) as u8, (i / 1024) as u8, (i % 512 / 3 + i / 2048) as u8, 255];
        }
        assert!(!prefer_raw_rows(&pixels, 512 * 4, 4, level));
        assert!(prefer_raw_rows(&pixels, 512 * 4, 4, PngCompression::None));
    }

    #[test]
    fn invalid_adam7_geometry_and_output_failure_propagate() {
        assert!(adam7_idat(&[], usize::MAX, 2, 4, PngCompression::Fast, |_| Ok(())).is_err());
        assert!(adam7_idat(&[1, 2, 3], 1, 1, 3, PngCompression::None, |_| Err(CodecError::encode(F, "write failed"))).is_err());
    }

    #[test]
    #[ignore = "manual 24 MP release benchmark"]
    fn benchmark_filter_selection() {
        use std::{hint::black_box, time::Instant};
        for pattern in ["zero", "identical", "varied"] {
            let row: Vec<u8> = (0..6000 * 4).map(|i| if pattern == "zero" { 0 } else { (i * 17 + i / 13) as u8 }).collect();
            let prev: Vec<_> = row.iter().map(|v| if pattern == "identical" { *v } else { v.wrapping_add(3) }).collect();
            let mut scratch = vec![0; row.len()];
            let mut out = Vec::with_capacity(row.len() + 1);
            for trial in 0..6 {
                type Filter = fn(&[u8], Option<&[u8]>, usize, &mut [u8], &mut Vec<u8>);
                let mut paths: [(&str, Filter); 2] = [("main", previous_filter_row), ("foundation", filter_row)];
                if trial % 2 == 1 {
                    paths.reverse();
                }
                for (name, path) in paths {
                    let t = Instant::now();
                    for _ in 0..4000 {
                        out.clear();
                        black_box(path)(black_box(&row), Some(black_box(&prev)), 4, &mut scratch, &mut out);
                        black_box(&out);
                    }
                    println!("filter,{pattern},{trial},{name},{:.6}", t.elapsed().as_secs_f64() * 1000.0);
                }
            }
        }
    }

    // The main-branch implementation before this refactor.
    fn previous_filter_row(row: &[u8], prev: Option<&[u8]>, bpp: usize, scratch: &mut [u8], out: &mut Vec<u8>) {
        let n = row.len();
        let up = |i: usize| prev.map_or(0, |p| p[i]);
        let left = |i: usize| if i >= bpp { row[i - bpp] } else { 0 };
        let ul = |i: usize| if i >= bpp { prev.map_or(0, |p| p[i - bpp]) } else { 0 };
        let paeth = |a: u8, b: u8, c: u8| {
            let p = i16::from(a) + i16::from(b) - i16::from(c);
            let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
            if pa <= pb && pa <= pc {
                a
            } else if pb <= pc {
                b
            } else {
                c
            }
        };
        let cost = |v: &[u8]| v.iter().map(|&b| u64::from((b as i8).unsigned_abs())).sum::<u64>();
        let mut best = (cost(row), 0u8);
        for kind in 1u8..=4 {
            for i in 0..n {
                let x = row[i];
                scratch[i] = match kind {
                    1 => x.wrapping_sub(left(i)),
                    2 => x.wrapping_sub(up(i)),
                    3 => x.wrapping_sub(((u16::from(left(i)) + u16::from(up(i))) / 2) as u8),
                    _ => x.wrapping_sub(paeth(left(i), up(i), ul(i))),
                };
            }
            let c = cost(&scratch[..n]);
            if c < best.0 {
                best = (c, kind);
            }
        }
        out.push(best.1);
        if best.1 == 0 {
            out.extend_from_slice(row);
            return;
        }
        for i in 0..n {
            let x = row[i];
            scratch[i] = match best.1 {
                1 => x.wrapping_sub(left(i)),
                2 => x.wrapping_sub(up(i)),
                3 => x.wrapping_sub(((u16::from(left(i)) + u16::from(up(i))) / 2) as u8),
                _ => x.wrapping_sub(paeth(left(i), up(i), ul(i))),
            };
        }
        out.extend_from_slice(&scratch[..n]);
    }

    #[test]
    fn adaptive_filter_preserves_minimum_cost_and_ties() {
        for bpp in [1, 2, 3, 4, 6, 8] {
            for seed in 0..32usize {
                let row: Vec<u8> = (0..137 * bpp).map(|i| (i * seed + i / 5) as u8).collect();
                let shifted: Vec<_> = row.iter().map(|v| v.wrapping_add(seed as u8)).collect();
                for prev in [None, Some(row.as_slice()), Some(shifted.as_slice())] {
                    let mut expected = vec![99];
                    let mut actual = expected.clone();
                    let mut scratch = vec![0; row.len()];
                    previous_filter_row(&row, prev, bpp, &mut scratch, &mut expected);
                    filter_row(&row, prev, bpp, &mut scratch, &mut actual);
                    assert_eq!(actual, expected, "bpp={bpp}, seed={seed}");
                }
            }
        }
        let mut out = Vec::new();
        filter_row(&[0; 16], None, 4, &mut [0; 16], &mut out);
        assert_eq!(out, vec![0; 17]);
        out.clear();
        filter_row(&[1; 16], Some(&[0; 16]), 1, &mut [0; 16], &mut out);
        assert_eq!(out, [vec![1, 1], vec![0; 15]].concat());
    }

    #[test]
    fn adler_combine_matches_one_pass() {
        let a: Vec<u8> = (0..100_000u32).map(|i| (i * 7 + i / 13) as u8).collect();
        let b: Vec<u8> = (0..70_001u32).map(|i| (i * 31) as u8).collect();
        let whole: Vec<u8> = a.iter().chain(&b).copied().collect();
        assert_eq!(adler32_combine(adler32(1, &a), adler32(1, &b), b.len()), adler32(1, &whole));
    }

    #[test]
    fn concatenated_bands_cross_block_boundaries_with_one_last_flag() {
        for effort in [0, 3, 6, 9] {
            let mut expected = Vec::new();
            let mut packed = Vec::new();
            for len in [1, 8192, 262143, 262144, 262145] {
                let bytes: Vec<u8> = (0..len).map(|i| (i * 13 + i / 37) as u8).collect();
                packed.extend(deflate_band(&bytes, effort, false).unwrap());
                expected.extend(bytes);
            }
            packed.extend(deflate_band(b"end", effort, true).unwrap());
            expected.extend_from_slice(b"end");
            let mut decoded = Vec::new();
            flate2::read::DeflateDecoder::new(packed.as_slice()).read_to_end(&mut decoded).unwrap();
            assert!(decoded == expected);
        }
    }

    #[test]
    fn bands_that_end_just_past_a_block_keep_all_their_data() {
        // Deflate output ~0.6 of the input, cut just past one of miniz_oxide's block
        // boundaries: a sync flush that fills the output buffer there used to lose the
        // last lookahead bytes, corrupting every band after it.
        for (k, len) in [(20u32, 136_916usize), (20, 345_044), (24, 195_796), (28, 189_142)] {
            let mut x = 0x9E37_79B9u32 ^ k;
            let data: Vec<u8> = (0..len)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    ((x >> 8) % k) as u8
                })
                .collect();
            for last in [false, true] {
                let z = deflate_band(&data, 6, last).unwrap();
                let mut d = flate2::Decompress::new(false);
                let mut back = Vec::with_capacity(len + 1);
                d.decompress_vec(&z, &mut back, flate2::FlushDecompress::Sync).unwrap();
                assert!(back == data, "k {k} len {len} last {last}: {} of {len} bytes", back.len());
            }
        }
    }

    /// The bytes depend on the image, not on the machine: one, two, seven and 32 worker threads
    /// (and the machine's own count, through `encode`) give the same stream.
    #[test]
    fn the_parallel_encoder_gives_the_same_bytes_on_any_thread_count() {
        let (w, h, bpp) = (1201usize, 1013usize, 4usize);
        let px: Vec<u8> =
            (0..w * h * bpp).map(|i| ((i / 5) as u32).wrapping_mul(2_654_435_761).rotate_left(i as u32 % 11) as u8 / 5 + (i % 89) as u8).collect();
        assert!(px.len() >= PARALLEL_MIN_BYTES && px.len() > 2 * BAND_BYTES);
        for level in [PngCompression::Fast, PngCompression::Default, PngCompression::Best] {
            let one = banded_idat(&px, w, h, bpp, level, 1).unwrap();
            for threads in [2, 7, 32] {
                assert!(banded_idat(&px, w, h, bpp, level, threads).unwrap() == one, "{level:?}: {threads} threads differ from one");
            }
            assert!(parallel_idat(&px, w, h, bpp, level).unwrap() == one, "{level:?}: this machine's thread count differs from one");
            let img = Image::from_raw(w as u32, h as u32, ChannelLayout::Rgba, SampleType::U8, px.clone()).unwrap();
            let opts = EncodeOptions { png_compression: level, ..Default::default() };
            let png = crate::encode(&img, Format::Png, &opts).unwrap();
            assert!(png.windows(one.len()).any(|c| c == one.as_slice()), "{level:?}: the file carries the stream");
            assert_eq!(decode(&png, &Limits::default()).unwrap().data(), img.data());
        }
    }

    #[test]
    fn large_images_roundtrip_through_the_parallel_encoder() {
        for (layout, sample, ch, bytes) in [(ChannelLayout::Rgb, SampleType::U8, 3usize, 1usize), (ChannelLayout::Rgba, SampleType::U16, 4, 2)] {
            let (w, h) = (1531u32, 977u32);
            let n = w as usize * h as usize * ch * bytes;
            let px: Vec<u8> = (0..n).map(|i| ((i / 3) as u32).wrapping_mul(2_654_435_761).rotate_left(i as u32 % 7) as u8 / 3 + (i % 97) as u8).collect();
            let img = Image::from_raw(w, h, layout, sample, px.clone()).unwrap();
            assert!(n >= PARALLEL_MIN_BYTES || sample == SampleType::U8);
            for level in [PngCompression::Fast, PngCompression::Default] {
                let opts = EncodeOptions { png_compression: level, ..Default::default() };
                let bytes = crate::encode(&img, Format::Png, &opts).unwrap();
                let back = decode(&bytes, &Limits::default()).unwrap();
                assert_eq!(back.dimensions(), (w, h));
                assert_eq!(back.convert(layout, sample).data(), img.data(), "{layout:?} {sample:?} {level:?}");
                // The oracle decoder agrees.
                let o = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
                assert_eq!((o.width(), o.height()), (w, h));
            }
        }
    }
}

#[cfg(test)]
mod streamed_tests {
    use super::*;

    /// (bytes ahead of the first IDAT, the IDAT payloads joined, how many IDAT chunks).
    fn split(png: &[u8]) -> (Vec<u8>, Vec<u8>, usize) {
        let (mut at, mut head, mut zlib, mut count) = (8, None, Vec::new(), 0);
        while at + 12 <= png.len() {
            let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            if &png[at + 4..at + 8] == b"IDAT" {
                head.get_or_insert_with(|| png[..at].to_vec());
                zlib.extend_from_slice(&png[at + 8..at + 8 + len]);
                count += 1;
            }
            at += 12 + len;
        }
        (head.unwrap(), zlib, count)
    }

    fn noise(n: usize, seed: u32) -> Vec<u8> {
        (0..n).map(|i| ((i / 3) as u32 ^ seed).wrapping_mul(2_654_435_761).rotate_left(i as u32 % 7) as u8 / 3 + (i % 97) as u8).collect()
    }

    /// `img` pushed in bands of `heights` rows (the last one takes the rest).
    fn streamed(img: &Image, heights: &[u32], opts: &EncodeOptions) -> Vec<u8> {
        let (w, h) = img.dimensions();
        let row = img.data().len() / h as usize;
        let mut bands = Vec::new();
        let mut y = 0;
        for &n in heights.iter().chain(std::iter::once(&u32::MAX)) {
            let n = n.min(h - y);
            if n == 0 {
                continue;
            }
            let data = img.data()[y as usize * row..(y + n) as usize * row].to_vec();
            bands.push(Image::from_raw(w, n, img.layout(), img.sample_type(), data).unwrap().with_icc(img.icc.clone()).with_meta(img.meta.clone()));
            y += n;
        }
        let mut out = Vec::new();
        let mut rows = PngRows::new(&mut out, &bands[0], h, opts).unwrap();
        for b in &bands {
            rows.push(b).unwrap();
        }
        rows.finish().unwrap();
        out
    }

    /// Bands of any height give the zlib stream, header chunks and pixels the whole-image encoder
    /// gives, at 8 and 16 bits, with a profile, resolution, text and XMP.
    #[test]
    fn streamed_rows_match_the_whole_image_encoder() {
        for (layout, sample, ch, bytes) in [(ChannelLayout::Rgba, SampleType::U8, 4usize, 1usize), (ChannelLayout::Rgb, SampleType::U16, 3, 2)] {
            let (w, h) = (1201u32, 1013u32);
            let meta = Metadata {
                dpi: Some((300.0, 300.0)),
                text: vec![("Title".into(), "Tent".into())],
                xmp: Some("<x:xmpmeta xmlns:x='adobe:ns:meta/'/>".into()),
                ..Default::default()
            };
            let img = Image::from_raw(w, h, layout, sample, noise(w as usize * h as usize * ch * bytes, 7))
                .unwrap()
                .with_icc(Some((0..600u32).map(|i| (i % 251) as u8).collect()))
                .with_meta(meta);
            for level in [PngCompression::Fast, PngCompression::Default] {
                let opts = EncodeOptions { png_compression: level, ..Default::default() };
                let whole = crate::encode(&img, Format::Png, &opts).unwrap();
                let (head, zlib, _) = split(&whole);
                for heights in [&[1u32, 77, 300][..], &[256, 256, 256], &[1013]] {
                    let png = streamed(&img, heights, &opts);
                    let (h2, z2, _) = split(&png);
                    assert!(h2 == head, "{layout:?} {level:?} {heights:?}: header chunks differ");
                    assert!(z2 == zlib, "{layout:?} {level:?} {heights:?}: zlib stream differs");
                    assert_eq!(decode(&png, &Limits::default()).unwrap().data(), img.data());
                }
            }
        }
    }

    /// Small images, no compression and bands in another sample type (converted by the plan).
    #[test]
    fn small_uncompressed_and_converted_bands_round_trip() {
        let img = Image::from_raw(3, 5, ChannelLayout::GrayA, SampleType::U8, noise(30, 3)).unwrap();
        for level in [PngCompression::None, PngCompression::Best] {
            let opts = EncodeOptions { png_compression: level, ..Default::default() };
            let png = streamed(&img, &[2, 1], &opts);
            assert_eq!(decode(&png, &Limits::default()).unwrap().data(), img.data(), "{level:?}");
        }
        // Float bands are written with 16 bits, as `encode` writes them.
        let f = img.convert(ChannelLayout::GrayA, SampleType::F32);
        let png = streamed(&f, &[4], &EncodeOptions::default());
        let back = decode(&png, &Limits::default()).unwrap();
        assert_eq!(back.sample_type(), SampleType::U16);
        assert_eq!(back.convert(ChannelLayout::GrayA, SampleType::U8).data(), img.data());
    }

    /// A zlib stream longer than one chunk may hold is split over IDAT chunks that read back.
    #[test]
    fn long_streams_split_over_several_idat_chunks() {
        let img = Image::from_raw(64, 40, ChannelLayout::Rgb, SampleType::U8, noise(64 * 40 * 3, 9)).unwrap();
        let whole = crate::encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
        let (_, zlib, _) = split(&whole);
        let mut out = Vec::new();
        let mut w = start(&mut out, (64, 40), (ChannelLayout::Rgb, SampleType::U8), None, &Metadata::default(), &EncodeOptions::default()).unwrap();
        write_idat(&mut w, &zlib, 100).unwrap();
        w.finish().unwrap();
        let (_, joined, count) = split(&out);
        assert_eq!(count, zlib.len().div_ceil(100));
        assert!(joined == zlib);
        assert_eq!(decode(&out, &Limits::default()).unwrap().data(), img.data());
    }

    /// Bands that don't fit the image, missing rows and interlacing are errors, not panics.
    #[test]
    fn bands_that_dont_fit_are_errors() {
        let band = Image::from_raw(4, 2, ChannelLayout::Rgb, SampleType::U8, vec![0; 24]).unwrap();
        let opts = EncodeOptions::default();
        assert!(PngRows::new(Vec::new(), &band, 0, &opts).is_err());
        assert!(PngRows::new(Vec::new(), &band, 3, &EncodeOptions { png_interlaced: true, ..Default::default() }).is_err());
        let mut rows = PngRows::new(Vec::new(), &band, 3, &opts).unwrap();
        rows.push(&band).unwrap();
        // Two more rows than the image holds.
        assert!(rows.push(&band).is_err());
        let narrow = Image::from_raw(3, 1, ChannelLayout::Rgb, SampleType::U8, vec![0; 9]).unwrap();
        assert!(rows.push(&narrow).is_err());
        // Two of three rows.
        assert!(rows.finish().is_err());
    }
}

#[cfg(test)]
mod rows_tests {
    use super::*;

    /// The pixels `decode` read before it was built on [`PngDecodeRows`]: the whole image in one
    /// `next_frame` call, then the byte order of 16-bit samples.
    fn one_call(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), CodecError> {
        let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits { bytes: Limits::default().alloc_usize() });
        decoder.set_transformations(png::Transformations::EXPAND);
        decoder.set_ignore_text_chunk(true);
        let mut reader = decoder.read_info().map_err(map_png_err)?;
        let mut buf = vec![0u8; reader.output_buffer_size().ok_or_else(|| err("image too large"))?];
        let out = reader.next_frame(&mut buf).map_err(map_png_err)?;
        buf.truncate(out.buffer_size());
        if reader.output_color_type().1 == png::BitDepth::Sixteen {
            to_native_endian(&mut buf);
        }
        Ok((out.width, out.height, buf))
    }

    fn image(w: u32, h: u32, layout: ChannelLayout, sample: SampleType) -> Image {
        let len = w as usize * h as usize * layout.channels() * sample.bytes();
        let data: Vec<u8> = (0..len).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        Image::from_raw(w, h, layout, sample, data).unwrap()
    }

    #[test]
    fn rows_give_the_pixels_of_a_single_call() {
        for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
            for sample in [SampleType::U8, SampleType::U16] {
                for interlaced in [false, true] {
                    let img = image(33, 21, layout, sample);
                    let opts = EncodeOptions { png_interlaced: interlaced, ..Default::default() };
                    let bytes = crate::encode(&img, Format::Png, &opts).unwrap();
                    let (w, h, pixels) = one_call(&bytes).unwrap();
                    let whole = decode(&bytes, &Limits::default()).unwrap();
                    assert_eq!(whole.data(), pixels.as_slice(), "whole {layout:?} {sample:?} interlaced={interlaced}");
                    for per_call in [1usize, 7, usize::MAX] {
                        let mut rows = PngDecodeRows::new(bytes.as_slice(), &Limits::default()).unwrap();
                        let mut left = per_call;
                        let got = loop {
                            left -= 1;
                            let mut more = || {
                                left = left.saturating_sub(1);
                                left > 0
                            };
                            if let Some(img) = rows.step(&mut more).unwrap() {
                                break img;
                            }
                            left = per_call;
                        };
                        assert_eq!((got.width(), got.height()), (w, h));
                        assert_eq!(got.data(), pixels.as_slice(), "{layout:?} {sample:?} interlaced={interlaced} per_call={per_call}");
                        assert_eq!(got.data(), img.data());
                    }
                }
            }
        }
    }

    #[test]
    fn foundation_rows_resume_and_report_the_same_damaged_chunk() {
        let img = image(23, 9, ChannelLayout::Rgba, SampleType::U16);
        let mut bytes = crate::encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
        let limits = Limits::default();
        {
            let mut rows = PngDecodeRows::new_streaming(bytes.as_slice(), &limits).unwrap();
            let mut pixels = Vec::new();
            while rows
                .step_stream::<CodecError>(2, &mut || false, &mut |_, data| {
                    pixels.extend_from_slice(data);
                    Ok(())
                })
                .unwrap()
                .is_none()
            {
                if rows.rows < 9 {
                    assert!(rows.native_rows.is_some());
                }
                assert!(rows.buf.len() <= 2 * rows.line);
            }
            assert_eq!(pixels, img.data());
        }
        let data = bytes.windows(4).position(|w| w == b"IDAT").unwrap() + 4;
        bytes[data] ^= 1;
        let whole = decode(&bytes, &limits).err().unwrap().to_string();
        let streamed = decode_rows::<CodecError>(&bytes, &limits, 2, &mut |_| Ok(true), &mut |_, _| Ok(())).err().unwrap().to_string();
        assert_eq!(whole, streamed);
        assert!(whole.contains("checksum"));
    }

    #[test]
    fn independent_reader_checks_exported_profile_text_and_sample_bytes() {
        let icc: Vec<u8> = (0..=255).collect();
        let img = image(7, 5, ChannelLayout::Rgba, SampleType::U16).with_icc(Some(icc.clone())).with_meta(Metadata {
            dpi: Some((150., 300.)),
            text: vec![("Título".into(), "café".into()), ("Note".into(), "図面".into())],
            ..Default::default()
        });
        for interlaced in [false, true] {
            let opts = EncodeOptions { embed_icc: true, embed_metadata: true, png_interlaced: interlaced, ..Default::default() };
            let bytes = crate::encode(&img, Format::Png, &opts).unwrap();
            let reader = png::Decoder::new(Cursor::new(&bytes)).read_info().unwrap();
            let info = reader.info();
            assert_eq!(info.icc_profile.as_deref(), Some(icc.as_slice()));
            assert_eq!(info.uncompressed_latin1_text[0].keyword, "Título");
            assert_eq!(info.uncompressed_latin1_text[0].text, "café");
            assert_eq!(info.utf8_text[0].get_text().unwrap(), "図面");
            assert_eq!(info.interlaced, interlaced);
            assert_eq!(one_call(&bytes).unwrap().2, img.data());
        }
    }

    #[test]
    fn static_reader_retains_profile_and_orientation_on_both_sides_of_idat() {
        use nodalia_raster::encode::{Color, rgba8};
        let exif = [b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0];
        let icc = b"fixture-profile";
        for late in [false, true] {
            let mut bytes = rgba8(1, 1, &[3, 4, 5, 6], Color::Profile { icc, cicp: [12, 13, 0, 1] }).unwrap();
            let at = if late { bytes.len() - 12 } else { bytes.windows(4).position(|w| w == b"IDAT").unwrap() - 4 };
            let mut chunk = (exif.len() as u32).to_be_bytes().to_vec();
            chunk.extend_from_slice(b"eXIf");
            chunk.extend_from_slice(&exif);
            chunk.extend_from_slice(&nodalia_inflate::crc32(&chunk[4..]).to_be_bytes());
            bytes.splice(at..at, chunk);
            let mut limits = Limits { max_alloc: (exif.len() + icc.len()) as u64, ..Limits::default() };
            let mut rows = PngDecodeRows::new_streaming(bytes.as_slice(), &limits).unwrap();
            assert!(matches!(rows.reader, Reader::Static(_)));
            assert_eq!(rows.streamable(), late);
            if late {
                let extras = rows
                    .step_stream::<CodecError>(1, &mut || true, &mut |_, row| {
                        assert_eq!(row, [3, 4, 5, 6]);
                        Ok(())
                    })
                    .unwrap()
                    .unwrap();
                assert_eq!(extras.orientation, 6);
                assert_eq!(extras.icc.as_deref(), Some(icc.as_slice()));
                assert_eq!(extras.meta.exif.as_deref(), Some(exif.as_slice()));
            }
            let image = decode(&bytes, &limits).unwrap();
            assert_eq!(image.meta.exif.as_deref(), Some(exif.as_slice()));
            assert_eq!(image.icc.as_deref(), Some(icc.as_slice()));
            limits.max_alloc -= 1;
            assert!(matches!(decode(&bytes, &limits), Err(CodecError::LimitExceeded(_))));
        }
    }

    #[test]
    fn apng_keeps_its_frame_reader_and_warning() {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_animated(2, 0).unwrap();
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[3, 4, 5, 255]).unwrap();
            writer.write_image_data(&[6, 7, 8, 255]).unwrap();
            writer.finish().unwrap();
        }
        let limits = Limits::default();
        let rows = PngDecodeRows::new_streaming(bytes.as_slice(), &limits).unwrap();
        assert!(rows.reader.animated());
        assert!(!rows.streamable());
        assert!(has_additional_images(&bytes).unwrap());
        let img = decode(&bytes, &limits).unwrap();
        assert!(matches!(img.warnings.as_slice(), [DecodeWarning::MoreFrames { total: Some(2) }]));
    }

    #[test]
    fn foundation_reads_the_frame_once_before_metadata_yields() {
        for interlaced in [false, true] {
            let text = "Nodalia".repeat(12_000);
            let img = image(13, 9, ChannelLayout::Rgba, SampleType::U16).with_meta(Metadata {
                dpi: Some((150.0, 300.0)),
                text: vec![("Comment".into(), text.clone())],
                ..Default::default()
            });
            let opts = EncodeOptions { png_interlaced: interlaced, ..Default::default() };
            let bytes = crate::encode(&img, Format::Png, &opts).unwrap();
            let mut rows = PngDecodeRows::new(bytes.as_slice(), &Limits::default()).unwrap();
            assert!(rows.static_frame().unwrap());
            let mut steps = 0;
            let got = loop {
                steps += 1;
                assert!(steps < 10000);
                if let Some(img) = rows.step(&mut || false).unwrap() {
                    break img;
                }
            };
            assert_eq!(rows.pixel_finalizations, 1);
            assert_eq!(got.data(), img.data());
            assert_eq!(got.meta.dpi, Some((150.0, 300.0)));
            assert!(got.meta.text.iter().any(|(key, value)| key == "Comment" && value == &text));
        }
    }

    /// A metadata yield after the last row must not finish the pixel reader again on every call.
    #[test]
    fn metadata_yields_do_not_finalize_the_pixels_again() {
        let text = "A".repeat(20_000);
        let img = image(8, 6, ChannelLayout::Rgb, SampleType::U8).with_meta(Metadata { text: vec![("Comment".into(), text.clone())], ..Default::default() });
        let bytes = crate::encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
        let mut rows = PngDecodeRows::new(bytes.as_slice(), &Limits::default()).unwrap();
        let mut calls = 0;
        let got = loop {
            calls += 1;
            if let Some(img) = rows.step(&mut || false).unwrap() {
                break img;
            }
            assert!(calls < 10_000, "the decoder never finished");
        };
        assert!(calls > 1, "the metadata took more than the pixel step");
        assert_eq!(rows.pixel_finalizations, 1, "a metadata yield must not finalize the pixels again");
        assert_eq!(got.meta.text, vec![("Comment".into(), text)]);
    }
    /// A compressed iTXt chunk whose text inflates to `len` bytes of invalid UTF-8.
    fn bad_itxt(len: usize) -> Vec<u8> {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&vec![0xff; len]).unwrap();
        let mut data = b"Comment\0\x01\x00\0\0".to_vec();
        data.extend_from_slice(&z.finish().unwrap());
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(b"iTXt");
        out.extend_from_slice(&data);
        let mut crc = flate2::Crc::new();
        crc.update(b"iTXt");
        crc.update(&data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
        out
    }

    /// A small PNG with `chunks` placed before its `IEND`.
    fn png_with(chunks: &[u8]) -> Vec<u8> {
        let png = crate::encode(&image(4, 4, ChannelLayout::Rgb, SampleType::U8), Format::Png, &EncodeOptions::default()).unwrap();
        let (head, iend) = png.split_at(png.len() - 12);
        [head, chunks, iend].concat()
    }

    #[test]
    fn dropped_text_still_counts_against_the_budget() {
        let limits = Limits { max_alloc: 1 << 20, ..Limits::default() };
        let decode = |bytes: &[u8]| PngDecodeRows::new(bytes, &limits)?.step(&mut || true)?.ok_or_else(|| err("unfinished"));
        let one = decode(&png_with(&bad_itxt(100_000))).unwrap();
        assert!(one.meta.text.is_empty(), "invalid UTF-8 is dropped");
        // Twenty chunks inflate 2 MB between them: each is dropped, but the work is charged.
        assert!(matches!(decode(&png_with(&bad_itxt(100_000).repeat(20))), Err(CodecError::LimitExceeded(_))));
    }
}
