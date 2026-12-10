//! Editing one text object of the open document, or adding a new one, with a
//! preview that can be kept or discarded (the "Keep" / "Discard" of the
//! editing bar).

use crate::edit::EditMethod;
use crate::inspect::rect;
pub use crate::lines::Paragraph;
use crate::lines::{Piece, paragraph_in, visual_lines};
use crate::render::with_open;
use crate::{Error, reserve_for_pdfium_copy};
use pdfium_render::prelude::*;
use serde::Serialize;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// One text object on a page, for finding what the user clicked.
#[derive(Debug, Clone, Serialize)]
pub struct TextLine {
    pub object_index: usize,
    pub text: String,
    /// Left, bottom, right, top in PDF points.
    pub bounds: [f32; 4],
}

/// The state of a previewed (not yet kept) edit.
#[derive(Debug, Clone, Serialize)]
pub struct EditPreview {
    pub method: EditMethod,
    /// The text PDFium reads back from the edited object.
    pub text: String,
    pub bounds: [f32; 4],
}

/// A new text object added as a preview (D-026).
#[derive(Debug, Clone, Serialize)]
pub struct AddPreview {
    /// Where the new object sits in the page's object list.
    pub object_index: usize,
    pub preview: EditPreview,
    /// The text that didn't fit above the page's bottom margin, for [`continue_on_new_pages`].
    pub rest: Option<String>,
}

/// What is needed to undo a previewed edit: the original objects, taken off
/// the page untouched (none for added text). They are put back on discard
/// (exactly as they were) and freed on keep.
struct Pending {
    page: u16,
    index: usize,
    /// Objects taken off the page with the place each had in the object list
    /// (ascending), to put back there.
    removed: Vec<(usize, PdfPageObject<'static>)>,
    /// How many objects the preview put at `index` (the text, plus its
    /// underline when underlined).
    added: usize,
    /// The text box (D-081) the new text belongs to when kept: the one the replaced text was in, or
    /// [`NEW_TEXT_BOX`] for added text.
    text_box: Option<i32>,
    /// The box's wrap width in points, kept in its tag (for reading its text back, [`text_box_text`]).
    width: Option<f32>,
    /// The box's text as typed, kept in its tag too ([`text_box_text`]).
    source: Option<String>,
}

/// A text box number not given yet: added text becomes a new box when kept.
const NEW_TEXT_BOX: i32 = -1;

/// The text box (D-081) of the object at `index` on the page.
fn text_box_at(pdf_page: &PdfPage, index: usize) -> Option<i32> {
    let bindings = crate::pdfium().bindings();
    // SAFETY: the object handle comes from this open page and is only read.
    unsafe {
        let object = bindings.FPDFPage_GetObject(pdf_page.page_handle(), index as i32);
        (!object.is_null())
            .then(|| crate::marks::text_box(bindings, object))
            .flatten()
    }
}

thread_local! {
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
    /// Fallback fonts embedded in the open document, by the characters their
    /// subset holds (D-028), so the same characters reuse the same font.
    static FALLBACK: RefCell<HashMap<String, PdfFontToken>> = RefCell::new(HashMap::new());
}

/// Called when the open document changes: pending edits and the cached font
/// belong to the old document.
pub(crate) fn forget_document() {
    PENDING.with_borrow_mut(|pending| *pending = None);
    FALLBACK.with_borrow_mut(|fonts| fonts.clear());
}

/// Lists the text objects on page `page` of the open document.
pub fn text_lines(page: u16) -> Result<Vec<TextLine>, Error> {
    with_open(|document| {
        let page = document.pages().get(page.into())?;
        let mut lines = Vec::new();
        for (object_index, object) in page.objects().iter().enumerate() {
            if let Some(text) = object.as_text_object() {
                lines.push(TextLine {
                    object_index,
                    text: text.text(),
                    bounds: rect(object.bounds()?),
                });
            }
        }
        Ok(lines)
    })
}

/// The paragraph block containing the text line at (`x`, `y`) PDF points on
/// `page`, if any, over visual lines (see [`crate::lines`]). The clicked
/// line is grown up and down while the neighbour shares its left margin and
/// font size, is spaced like a text line, and the line it wraps from is "full"
/// (reaches near the block's right margin) — so a wrapped sentence groups into
/// one block, but a short standalone line, a blank-line gap, or a
/// differently-placed line ends it.
pub fn paragraph_at(page: u16, x: f32, y: f32) -> Result<Option<Paragraph>, Error> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        Ok(paragraph_in(visual_lines(pieces(&pdf_page)?), x, y))
    })
}

/// A line of text as it looks: the text objects on one baseline that touch,
/// joined (see [`crate::lines`]).
#[derive(Debug, Clone, PartialEq)]
pub struct VisualLine {
    /// Its text objects, left to right.
    pub object_indices: Vec<usize>,
    pub text: String,
    /// Left, bottom, right, top in PDF points.
    pub bounds: [f32; 4],
}

/// The page's visual lines, top to bottom, left to right. Find and replace
/// over these finds a phrase the PDF split into several objects.
pub fn visual_text_lines(page: u16) -> Result<Vec<VisualLine>, Error> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        let mut lines: Vec<VisualLine> = visual_lines(pieces(&pdf_page)?)
            .into_iter()
            .map(|line| VisualLine {
                object_indices: line.indices().to_vec(),
                text: line.text().to_owned(),
                bounds: line.bounds(),
            })
            .collect();
        lines.sort_by(|a, b| {
            b.bounds[3]
                .total_cmp(&a.bounds[3])
                .then(a.bounds[0].total_cmp(&b.bounds[0]))
        });
        Ok(lines)
    })
}

/// The page's text objects as pieces for [`visual_lines`].
fn pieces(pdf_page: &PdfPage<'_>) -> Result<Vec<Piece>, Error> {
    let mut pieces = Vec::new();
    for (index, object) in pdf_page.objects().iter().enumerate() {
        if let Some(text) = object.as_text_object() {
            pieces.push(Piece {
                index,
                text: text.text(),
                bounds: rect(object.bounds()?),
                baseline: object.matrix()?.f(),
                size: text.scaled_font_size().value,
            });
        }
    }
    Ok(pieces)
}

/// Which font a line uses (D-027).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum FontChoice {
    /// The font the document already uses for that text (Noto Sans if it
    /// cannot show the characters).
    Document,
    /// The bundled Noto Sans.
    NotoSans,
    /// A bundled font from the menu, passed as [`Fonts::look_alike`] (Noto Sans if it cannot show the characters).
    LiberationSans,
    LiberationSerif,
    LiberationMono,
    Carlito,
    Caladea,
    Roboto,
    OpenSans,
    Montserrat,
    Lato,
}

/// How a text line looks (D-027). Bold and italic are simulated: bold is the
/// fill plus a thin stroke in the same colour, italic is a slant.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TextStyle {
    pub font: FontChoice,
    /// Font size in points, as it appears on the page.
    pub size: f32,
    pub color: [u8; 3],
    pub bold: bool,
    pub italic: bool,
    /// A pdit underline: a thin bar under upright text, in the text colour.
    pub underline: bool,
}

/// What the PDF says about a text object's font (D-028), for choosing a
/// look-alike when that font cannot show new text.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FontTraits {
    /// The font's name without a subset prefix (`ABCDEF+Arial-BoldMT` →
    /// `Arial-BoldMT`).
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub fixed_pitch: bool,
    /// Symbol and dingbat fonts: no look-alike applies.
    pub symbolic: bool,
}

impl FontTraits {
    fn of(font: &PdfFont<'_>) -> Self {
        let full = font.name();
        let name = match full.split_once('+') {
            Some((prefix, rest))
                if prefix.len() == 6 && prefix.chars().all(|c| c.is_ascii_uppercase()) =>
            {
                rest.to_owned()
            }
            _ => full,
        };
        let lower = name.to_ascii_lowercase();
        let heavy_name = ["bold", "black", "heavy", "semibold", "demi"]
            .iter()
            .any(|w| lower.contains(w));
        let heavy_weight = match font.weight() {
            Ok(PdfFontWeight::Weight600)
            | Ok(PdfFontWeight::Weight700Bold)
            | Ok(PdfFontWeight::Weight800)
            | Ok(PdfFontWeight::Weight900) => true,
            Ok(PdfFontWeight::Custom(weight)) => weight >= 600,
            _ => false,
        };
        FontTraits {
            bold: heavy_name || heavy_weight || font.is_bold_reenforced(),
            italic: font.is_italic()
                || font.italic_angle().is_ok_and(|angle| angle != 0)
                || lower.contains("italic")
                || lower.contains("oblique"),
            serif: font.is_serif(),
            fixed_pitch: font.is_fixed_pitch(),
            symbolic: font.is_symbolic(),
            name,
        }
    }
}

/// The fonts new or replaced text can fall back to when a PDF font cannot
/// show it: a bundled look-alike of that font (D-028), then Noto Sans.
#[derive(Debug, Clone, Copy)]
pub struct Fonts<'a> {
    pub look_alike: Option<LookAlike<'a>>,
    pub noto_sans: &'a [u8],
}

impl<'a> Fonts<'a> {
    /// Noto Sans only.
    pub fn noto(noto_sans: &'a [u8]) -> Self {
        Fonts {
            look_alike: None,
            noto_sans,
        }
    }
}

/// A bundled look-alike face and whether it is a real bold / italic face (so
/// those are not simulated on top).
#[derive(Debug, Clone, Copy)]
pub struct LookAlike<'a> {
    pub bytes: &'a [u8],
    pub bold: bool,
    pub italic: bool,
}

/// Slant of simulated italic: tan(12°).
const ITALIC_SLANT: f32 = 0.2126;
/// Stroke width of simulated bold, as a share of the font size.
const BOLD_STROKE: f32 = 0.03;
/// pdit's underline: its top sits this far below the baseline, and it is this
/// thick, as shares of the font size.
const UNDERLINE_GAP: f32 = 0.08;
const UNDERLINE_THICKNESS: f32 = 0.05;

/// The look a new or replaced text object starts from: copied from an existing
/// object, or the defaults for a page without text.
#[derive(Clone)]
struct Base {
    /// The object's matrix without pdit's italic slant.
    matrix: PdfMatrix,
    fill: PdfColor,
    /// Font size before the matrix scales it.
    size: PdfPoints,
    font: Option<PdfFontToken>,
    /// The embedded font program, to check it has a glyph for new characters:
    /// a subset can map a character yet have no glyph for it, so it reads back
    /// right but draws nothing.
    font_data: Option<Rc<Vec<u8>>>,
    /// The font's traits (none for the defaults of a page without text).
    traits: Option<FontTraits>,
    /// Drawn with pdit's simulated bold (fill + stroke).
    stroked: bool,
    /// Drawn with pdit's simulated italic slant (removed from `matrix`).
    slanted: bool,
    /// Set by [`with_underline`] when the next object is pdit's underline.
    underline: bool,
    /// Invisible text over a scan (OCR, D-055): the words are printed in the picture underneath.
    hidden: bool,
}

impl Base {
    fn of(object: &PdfPageObject<'_>) -> Result<Option<Self>, Error> {
        let Some(text) = object.as_text_object() else {
            return Ok(None);
        };
        let mut matrix = object.matrix()?;
        // pdit's own simulated italic (see make_text): unslant it, so it can be
        // turned off and is never applied twice.
        let slant_c = matrix.c() - matrix.a() * ITALIC_SLANT;
        let slant_d = matrix.d() - matrix.b() * ITALIC_SLANT;
        // Cosine of the angle between the text's x and y axes: 0 for upright
        // text, about 0.2 with pdit's slant.
        let (a, b) = (matrix.a(), matrix.b());
        let cosine = |c: f32, d: f32| (a * c + b * d) / (a.hypot(b) * c.hypot(d)).max(f32::EPSILON);
        let slanted =
            cosine(matrix.c(), matrix.d()).abs() > 0.1 && cosine(slant_c, slant_d).abs() < 0.01;
        if slanted {
            matrix.set_c(slant_c);
            matrix.set_d(slant_d);
        }
        let hidden = text.render_mode() == PdfPageTextRenderMode::Invisible;
        // OCR text is stretched to its word's box; new words aren't.
        if hidden && is_upright(&matrix) {
            matrix.set_a(matrix.d());
        }
        Ok(Some(Base {
            matrix,
            fill: object.fill_color()?,
            size: text.unscaled_font_size(),
            font: Some(text.font().token()),
            font_data: text
                .font()
                .data()
                .ok()
                .filter(|d| !d.is_empty())
                .map(Rc::new),
            traits: Some(FontTraits::of(&text.font())),
            stroked: text.render_mode() == PdfPageTextRenderMode::FilledThenStroked,
            slanted,
            underline: false,
            hidden,
        }))
    }

    /// How much the matrix scales text vertically.
    fn scale(&self) -> f32 {
        let scale = self.matrix.c().hypot(self.matrix.d());
        if scale > 0.0 { scale } else { 1.0 }
    }

    fn style(&self) -> TextStyle {
        TextStyle {
            font: FontChoice::Document,
            size: self.size.value * self.scale(),
            color: [self.fill.red(), self.fill.green(), self.fill.blue()],
            bold: self.stroked || self.traits.as_ref().is_some_and(|t| t.bold),
            italic: self.slanted || self.traits.as_ref().is_some_and(|t| t.italic),
            underline: self.underline,
        }
    }
}

/// Whether text object `index` on `page` is invisible text over a scan (OCR, D-055).
pub fn is_scan_text(page: u16, index: usize) -> bool {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        let object = pdf_page.objects().get(index)?;
        Ok(object
            .as_text_object()
            .is_some_and(|t| t.render_mode() == PdfPageTextRenderMode::Invisible))
    })
    .unwrap_or(false)
}

/// The traits of text object `index`'s font on `page`.
pub fn font_traits(page: u16, index: usize) -> Result<Option<FontTraits>, Error> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        Ok(with_underline(&pdf_page, index)?.traits)
    })
}

/// The traits of the font new text at (`x`, `y`) on `page` would copy (the
/// nearest text's), if the page has text.
pub fn font_traits_near(page: u16, x: f32, y: f32) -> Result<Option<FontTraits>, Error> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        Ok(nearest_base(&pdf_page, x, y)?.traits)
    })
}

/// The current look of text object `index` on `page`.
pub fn text_style(page: u16, index: usize) -> Result<TextStyle, Error> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        Ok(with_underline(&pdf_page, index)?.style())
    })
}

/// The text object `index` on `page` as a [`Base`], noting whether the object
/// after it is pdit's underline for it.
fn with_underline(pdf_page: &PdfPage<'_>, index: usize) -> Result<Base, Error> {
    let objects = pdf_page.objects();
    let object = objects.get(index)?;
    let mut base =
        Base::of(&object)?.ok_or_else(|| Error::Pdfium(format!("object {index} is not text")))?;
    if index + 1 < objects.len() {
        let text_bounds = rect(object.bounds()?);
        base.underline = is_underline_for(&base, text_bounds, &objects.get(index + 1)?)?;
    }
    Ok(base)
}

/// pdit marks nothing inside the file, so its underline is recognised by
/// shape: a filled bar right after upright text, in the text's colour, as wide
/// as the text, just under the baseline.
fn is_underline_for(
    base: &Base,
    text: [f32; 4],
    candidate: &PdfPageObject<'_>,
) -> Result<bool, Error> {
    if candidate.as_path_object().is_none() || !is_upright(&base.matrix) {
        return Ok(false);
    }
    let [left, bottom, right, top] = rect(candidate.bounds()?);
    let size = base.size.value * base.scale();
    let baseline = base.matrix.f();
    let fill = candidate.fill_color()?;
    Ok((left - text[0]).abs() < 1.5
        && (right - text[2]).abs() < 1.5
        && top - bottom <= size * 0.12
        && top <= baseline
        && top >= baseline - size * 0.3
        && (fill.red(), fill.green(), fill.blue())
            == (base.fill.red(), base.fill.green(), base.fill.blue()))
}

/// Text that runs left to right without rotation (a slant is fine).
fn is_upright(matrix: &PdfMatrix) -> bool {
    matrix.a() > 0.0 && matrix.b().abs() < 1e-3 * matrix.a()
}

/// Covers the words printed in a scan under edited OCR text (P-050): a patch the colour of the paper around
/// `bounds`, put at `index`. Returns how many objects it added (1).
fn cover_scan(
    document: &PdfDocument<'static>,
    pdf_page: &mut PdfPage<'static>,
    index: usize,
    [left, bottom, right, top]: [f32; 4],
) -> Result<usize, Error> {
    let pad = 0.15 * (top - bottom);
    let bounds = [left - pad, bottom - pad, right + pad, top + pad];
    let paper = paper_around(pdf_page, bounds).unwrap_or(PdfColor::WHITE);
    let patch = PdfPagePathObject::new_rect(
        document,
        PdfRect::new_from_values(bounds[1], bounds[0], bounds[3], bounds[2]),
        None,
        None,
        Some(paper),
    )?;
    pdf_page
        .objects_mut()
        .insert_object_at_index(index, PdfPageObject::Path(patch))?;
    Ok(1)
}

/// The paper's colour in a thin band around `bounds` on the page as drawn (the median of each channel).
/// ponytail: one flat colour; on a scan with a strong light gradient the patch shows at its ends (sample per side
/// and draw a gradient if that matters).
fn paper_around(pdf_page: &PdfPage<'_>, [left, bottom, right, top]: [f32; 4]) -> Option<PdfColor> {
    let area = pdf_page.boundaries().bounding().ok()?.bounds;
    let (ox, oy) = (area.left().value, area.bottom().value);
    let (width, height) = (area.width().value, area.height().value);
    // About 1 px per point: enough for a colour, quick to draw.
    let bitmap = pdf_page
        .render_with_config(&PdfRenderConfig::new().set_target_width(width.round() as Pixels))
        .ok()?;
    let (w, h) = (bitmap.width(), bitmap.height());
    let k = w as f32 / width.max(1.0);
    let px = |x: f32| ((x - ox) * k).round() as i32;
    let py = |y: f32| ((oy + height - y) * k).round() as i32;
    let band = 3;
    let (l, r, t, b) = (px(left), px(right), py(top), py(bottom));
    let rgba = bitmap.as_rgba_bytes();
    let mut channels: [Vec<u8>; 3] = Default::default();
    for y in (t - band).max(0)..(b + band).min(h) {
        for x in (l - band).max(0)..(r + band).min(w) {
            if (l..r).contains(&x) && (t..b).contains(&y) {
                continue;
            }
            let i = ((y * w + x) * 4) as usize;
            for (c, values) in channels.iter_mut().enumerate() {
                values.push(rgba[i + c]);
            }
        }
    }
    let median = |values: &mut Vec<u8>| {
        values.sort_unstable();
        values.get(values.len() / 2).copied()
    };
    let [red, green, blue] = &mut channels;
    Some(PdfColor::new(
        median(red)?,
        median(green)?,
        median(blue)?,
        255,
    ))
}

/// Text that [`insert_text`] placed on the page.
struct Placed {
    method: EditMethod,
    bounds: [f32; 4],
    /// Objects added at the index: the text, plus its underline if any.
    added: usize,
}

/// Makes a text object in `style`, placed by `base`'s matrix. Bold and italic
/// are simulated only where the font face isn't already bold / italic.
fn make_text(
    document: &PdfDocument<'static>,
    text: &str,
    font: PdfFontToken,
    (face_bold, face_italic): (bool, bool),
    base: &Base,
    style: &TextStyle,
) -> Result<PdfPageTextObject<'static>, Error> {
    let scale = base.scale();
    let mut matrix = base.matrix;
    if style.italic && !face_italic {
        // Shear in text space: x' = x + slant * y.
        matrix.set_c(matrix.c() + matrix.a() * ITALIC_SLANT);
        matrix.set_d(matrix.d() + matrix.b() * ITALIC_SLANT);
    }
    let size = PdfPoints::new(style.size / scale);
    let [red, green, blue] = style.color;
    let color = PdfColor::new(red, green, blue, base.fill.alpha());
    let mut object = PdfPageTextObject::new(document, text, font, size)?;
    object.reset_matrix(matrix)?;
    object.set_fill_color(color)?;
    if style.bold && !face_bold {
        object.set_render_mode(PdfPageTextRenderMode::FilledThenStroked)?;
        object.set_stroke_color(color)?;
        object.set_stroke_width(PdfPoints::new(size.value * BOLD_STROKE))?;
    }
    Ok(object)
}

/// Inserts `text` at `index`, trying the base's own font and then Noto Sans
/// (only Noto Sans when the style asks for it), keeping the first whose
/// readback matches. Returns the method and bounds, or what the last attempt
/// read back.
fn insert_text(
    document: &mut PdfDocument<'static>,
    pdf_page: &mut PdfPage<'static>,
    index: usize,
    text: &str,
    base: &Base,
    style: Option<&TextStyle>,
    fonts: &Fonts<'_>,
) -> Result<Result<Placed, String>, Error> {
    let style = style.copied().unwrap_or(base.style());
    // The fonts to try, in order: the object's own font (unless it is bold or
    // italic and the style turns that off), the look-alike, then Noto Sans.
    let wants_noto = style.font == FontChoice::NotoSans;
    let traits = base.traits.as_ref();
    let (own_bold, own_italic) = traits.map_or((false, false), |t| (t.bold, t.italic));
    let own_fits = !(own_bold && !style.bold) && !(own_italic && !style.italic);
    let mut candidates = Vec::new();
    let own_draws = base
        .font_data
        .as_ref()
        .is_none_or(|data| !crate::subset::lacks_glyph(data, text));
    if let (Some(font), FontChoice::Document, true, true) =
        (base.font, style.font, own_fits, own_draws)
    {
        candidates.push((EditMethod::Native, Some(font), None, (own_bold, own_italic)));
    }
    if let (Some(look), false) = (fonts.look_alike, wants_noto) {
        candidates.push((
            EditMethod::LookAlike,
            None,
            Some(look.bytes),
            (look.bold, look.italic),
        ));
    }
    candidates.push((
        EditMethod::FallbackFont,
        None,
        Some(fonts.noto_sans),
        (false, false),
    ));
    let mut read_back = String::new();
    for (method, own, bytes, face) in candidates {
        let font = match (own, bytes) {
            (Some(font), _) => font,
            (None, Some(bytes)) => fallback_font_token(document, bytes, text)?,
            (None, None) => continue,
        };
        let object = make_text(document, text, font, face, base, &style)?;
        let objects = pdf_page.objects_mut();
        let inserted = objects.insert_object_at_index(index, PdfPageObject::Text(object))?;
        read_back = inserted
            .as_text_object()
            .map(|t| t.text())
            .unwrap_or_default();
        // PDFium can read a space-only object next to it as a trailing space.
        if read_back.trim_end() == text.trim_end() {
            let bounds = rect(inserted.bounds()?);
            drop(inserted);
            let mut added = 1;
            if style.underline && is_upright(&base.matrix) {
                let [red, green, blue] = style.color;
                let color = PdfColor::new(red, green, blue, base.fill.alpha());
                let top = base.matrix.f() - style.size * UNDERLINE_GAP;
                let bar = PdfPagePathObject::new_rect(
                    document,
                    PdfRect::new_from_values(
                        top - style.size * UNDERLINE_THICKNESS,
                        bounds[0],
                        top,
                        bounds[2],
                    ),
                    None,
                    None,
                    Some(color),
                )?;
                objects.insert_object_at_index(index + 1, PdfPageObject::Path(bar))?;
                added = 2;
            }
            return Ok(Ok(Placed {
                method,
                bounds,
                added,
            }));
        }
        drop(inserted);
        objects.remove_object_at_index(index)?;
    }
    Ok(Err(read_back))
}

/// Replaces the whole text of text object `index` on `page` with `new_text`, as
/// a preview. Any earlier preview is discarded first.
///
/// The original object is never modified: it is taken off the page and kept,
/// and a new object with the same size, transform, colour and z-order takes its
/// place, in the original's font if that font can show the text, otherwise in
/// a look-alike or Noto Sans (`fonts`). Discarding puts the untouched original back, so the page
/// looks exactly as before. If no font can show the text, the original is put
/// back and [`Error::UnsupportedCharacters`] is returned.
pub fn preview_edit(
    page: u16,
    index: usize,
    new_text: &str,
    fonts: &Fonts<'_>,
) -> Result<EditPreview, Error> {
    preview_replace(page, index, new_text, None, fonts)
}

/// Like [`preview_edit`], with the line restyled to `style` (D-027). The style
/// always starts from the untouched original, so repeated changes don't stack.
pub fn preview_styled(
    page: u16,
    index: usize,
    new_text: &str,
    style: &TextStyle,
    fonts: &Fonts<'_>,
) -> Result<EditPreview, Error> {
    preview_replace(page, index, new_text, Some(style), fonts)
}

fn preview_replace(
    page: u16,
    index: usize,
    new_text: &str,
    style: Option<&TextStyle>,
    fonts: &Fonts<'_>,
) -> Result<EditPreview, Error> {
    crate::history::before_change()?;
    with_open(|document| {
        let mut pdf_page = document.pages().get(page.into())?;
        let base = with_underline(&pdf_page, index)?;
        let old_bounds = rect(pdf_page.objects().get(index)?.bounds()?);
        let text_box = text_box_at(&pdf_page, index);
        let mut removed = vec![(index, pdf_page.objects_mut().remove_object_at_index(index)?)];
        if base.underline {
            // The old underline goes too; a new one follows the new text.
            removed.push((
                index + 1,
                pdf_page.objects_mut().remove_object_at_index(index)?,
            ));
        }
        let cover = match base.hidden {
            true => cover_scan(document, &mut pdf_page, index, old_bounds)?,
            false => 0,
        };
        match insert_text(
            document,
            &mut pdf_page,
            index + cover,
            new_text,
            &base,
            style,
            fonts,
        )? {
            Ok(Placed {
                method,
                bounds,
                added,
            }) => {
                PENDING.with_borrow_mut(|pending| {
                    *pending = Some(Pending {
                        page,
                        index,
                        removed,
                        added: added + cover,
                        text_box,
                        width: None,
                        source: None,
                    })
                });
                Ok(EditPreview {
                    method,
                    text: new_text.to_owned(),
                    bounds,
                })
            }
            Err(read_back) => {
                for _ in 0..cover {
                    pdf_page.objects_mut().remove_object_at_index(index)?;
                }
                put_back(&mut pdf_page, removed)?;
                Err(Error::UnsupportedCharacters {
                    intended: new_text.to_owned(),
                    reads_back_as: read_back,
                })
            }
        }
    })
}

/// Width in points of `text` placed with `base`/`style`, measured by inserting a
/// throwaway object at the end of the page and reading its bounds. Returns
/// `None` when no font can show it.
fn measure_width(
    document: &mut PdfDocument<'static>,
    pdf_page: &mut PdfPage<'static>,
    base: &Base,
    style: &TextStyle,
    fonts: &Fonts<'_>,
    text: &str,
) -> Result<Option<f32>, Error> {
    let index = pdf_page.objects().len();
    let mut placed = insert_text(document, pdf_page, index, text, base, Some(style), fonts)?;
    // PDFium's text reading drops text drawn twice in one place, so a word over the same word in the line that lends
    // its look reads back empty: then try again a few lines away.
    if placed.is_err() {
        let mut beside = base.clone();
        beside.matrix.set_f(base.matrix.f() + 3.0 * style.size);
        placed = insert_text(document, pdf_page, index, text, &beside, Some(style), fonts)?;
    }
    let Ok(Placed { bounds, added, .. }) = placed else {
        return Ok(None);
    };
    for _ in 0..added {
        pdf_page.objects_mut().remove_object_at_index(index)?;
    }
    Ok(Some(bounds[2] - bounds[0]))
}

/// Greedily wraps `text` into lines no wider than `wrap_width`, using per-word
/// widths measured in the block's font. A word wider than the column gets its
/// own (overflowing) line. Returns `None` if a word can't be shown.
fn wrap_lines(
    document: &mut PdfDocument<'static>,
    pdf_page: &mut PdfPage<'static>,
    base: &Base,
    style: &TextStyle,
    fonts: &Fonts<'_>,
    text: &str,
    wrap_width: f32,
) -> Result<Option<Vec<String>>, Error> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Ok(Some(vec![String::new()]));
    }
    // Space width ≈ width("a a") − 2·width("a").
    let one = measure_width(document, pdf_page, base, style, fonts, "a")?;
    let two = measure_width(document, pdf_page, base, style, fonts, "a a")?;
    let space_w = match (one, two) {
        (Some(o), Some(t)) => (t - 2.0 * o).max(0.0),
        _ => 0.0,
    };
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0.0_f32;
    for word in words {
        let Some(word_w) = measure_width(document, pdf_page, base, style, fonts, word)? else {
            return Ok(None);
        };
        if cur.is_empty() {
            cur.push_str(word);
            cur_w = word_w;
        } else if cur_w + space_w + word_w > wrap_width {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
            cur_w = word_w;
        } else {
            cur.push(' ');
            cur.push_str(word);
            cur_w += space_w + word_w;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    Ok(Some(lines))
}

/// Replaces a wrapped paragraph (the text objects `indices`, from
/// [`paragraph_at`]) with `new_text` re-wrapped across lines at the block's
/// column width, as one preview (reflow). Each line keeps the block's left
/// margin, baseline spacing, font, size and colour. The block's objects may
/// be several per line and need not be next to each other in the page's object
/// list. Discarding restores the originals; keeping frees them.
pub fn preview_reflow(
    page: u16,
    indices: &[usize],
    new_text: &str,
    style: Option<&TextStyle>,
    fonts: &Fonts<'_>,
) -> Result<EditPreview, Error> {
    reflow(page, indices, new_text, style, fonts, true, None)
}

/// Replaces one visual line (its text objects `indices`, from
/// [`visual_text_lines`]) with `new_text` as a single text object at the
/// line's left, in its left-most piece's look, without wrapping — find and
/// replace across pieces the PDF split the line into. A single object is
/// edited as one line ([`preview_edit`]).
pub fn preview_line(
    page: u16,
    indices: &[usize],
    new_text: &str,
    fonts: &Fonts<'_>,
) -> Result<EditPreview, Error> {
    reflow(page, indices, new_text, None, fonts, false, None)
}

fn reflow(
    page: u16,
    indices: &[usize],
    new_text: &str,
    style: Option<&TextStyle>,
    fonts: &Fonts<'_>,
    wrap: bool,
    width: Option<f32>,
) -> Result<EditPreview, Error> {
    crate::history::before_change()?;
    let mut idx: Vec<usize> = indices.to_vec();
    idx.sort_unstable();
    idx.dedup();
    let Some(&min) = idx.first() else {
        return Err(Error::Pdfium("no lines to reflow".into()));
    };
    // A single object is edited as one line (unless the new text has line breaks).
    if idx.len() < 2 && !new_text.contains('\n') {
        return preview_replace(page, min, new_text, style, fonts);
    }
    with_open(|document| {
        let mut pdf_page = document.pages().get(page.into())?;
        // Geometry: each line's baseline (matrix f), left (matrix e), right edge.
        let (mut left_x, mut max_right) = (f32::MAX, f32::MIN);
        let mut old_bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let mut baselines = Vec::new();
        let mut top_index = min;
        let mut top_baseline = f32::MIN;
        for &i in &idx {
            let object = pdf_page.objects().get(i)?;
            let matrix = object.matrix()?;
            baselines.push(matrix.f());
            left_x = left_x.min(matrix.e());
            let [l, b, r, t] = rect(object.bounds()?);
            max_right = max_right.max(r);
            old_bounds = [
                old_bounds[0].min(l),
                old_bounds[1].min(b),
                old_bounds[2].max(r),
                old_bounds[3].max(t),
            ];
            if matrix.f() > top_baseline {
                top_baseline = matrix.f();
                top_index = i;
            }
        }
        // One line: its look and baseline come from its left-most piece.
        if !wrap {
            let mut left_most = (f32::MAX, min);
            for &i in &idx {
                let matrix = pdf_page.objects().get(i)?.matrix()?;
                if matrix.e() < left_most.0 {
                    left_most = (matrix.e(), i);
                    top_baseline = matrix.f();
                }
            }
            top_index = left_most.1;
        }
        let mut base = with_underline(&pdf_page, top_index)?;
        base.underline = false; // v1: reflow doesn't carry per-line underlines.
        let style = style.copied().unwrap_or(base.style());
        baselines.sort_by(|a, b| b.total_cmp(a));
        // Pieces of one line share its baseline: one per line.
        baselines.dedup_by(|a, b| (*b - *a).abs() < 0.3 * base.size.value * base.scale());
        // The smallest step between lines (a blank line between paragraphs is two).
        let line_height = if baselines.len() >= 2 {
            baselines
                .windows(2)
                .map(|w| w[0] - w[1])
                .fold(f32::MAX, f32::min)
                .max(base.size.value * base.scale())
        } else {
            base.size.value * base.scale() * 1.2
        };
        // A text box keeps its own width; other text wraps at its widest line.
        let bindings = crate::pdfium().bindings();
        // SAFETY: the object handles come from this open page and are only read.
        let box_width = idx
            .iter()
            .filter_map(|&i| unsafe {
                crate::marks::box_width(
                    bindings,
                    bindings.FPDFPage_GetObject(pdf_page.page_handle(), i as i32),
                )
            })
            .max()
            .map(|w| w as f32);
        let wrap_width = if wrap {
            width.or(box_width).unwrap_or(max_right - left_x).max(1.0)
        } else {
            f32::INFINITY
        };
        // Take the block's objects off the page (last first, so the places
        // stay right), to restore on discard or free on keep. First, so the
        // words measured below aren't read over identical old text (PDFium's
        // text reading drops text drawn twice in one place).
        let text_box = idx.iter().find_map(|&i| text_box_at(&pdf_page, i));
        let mut removed = Vec::new();
        for &i in idx.iter().rev() {
            removed.push((i, pdf_page.objects_mut().remove_object_at_index(i)?));
        }
        removed.reverse();
        // Wrap the new text to the column; each typed line break starts a new line.
        let mut lines = Vec::new();
        for paragraph in new_text.split('\n') {
            if paragraph.trim().is_empty() {
                lines.push(String::new());
                continue;
            }
            let Some(wrapped) = wrap_lines(
                document,
                &mut pdf_page,
                &base,
                &style,
                fonts,
                paragraph,
                wrap_width,
            )?
            else {
                put_back(&mut pdf_page, removed)?;
                return Err(Error::UnsupportedCharacters {
                    intended: new_text.to_owned(),
                    reads_back_as: String::new(),
                });
            };
            lines.extend(wrapped);
        }
        // Draw the new lines where the block's last-drawn piece was: anything
        // drawn between its pieces (a white box, a table) stays under the text,
        // as it was under that piece.
        let at = idx[idx.len() - 1] + 1 - idx.len();
        // Place each wrapped line at the block's left, one line-height apart.
        let mut method = EditMethod::Native;
        let mut added = match base.hidden {
            true => cover_scan(document, &mut pdf_page, at, old_bounds)?,
            false => 0,
        };
        let (mut l, mut b, mut r, mut t) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (i, line) in lines.iter().enumerate() {
            base.matrix.set_e(left_x);
            base.matrix.set_f(top_baseline - i as f32 * line_height);
            // An empty line is only space between paragraphs.
            if line.trim().is_empty() {
                continue;
            }
            match insert_text(
                document,
                &mut pdf_page,
                at + added,
                line,
                &base,
                Some(&style),
                fonts,
            )? {
                Ok(Placed {
                    method: m,
                    bounds,
                    added: a,
                }) => {
                    if method == EditMethod::Native {
                        method = m;
                    }
                    added += a;
                    l = l.min(bounds[0]);
                    b = b.min(bounds[1]);
                    r = r.max(bounds[2]);
                    t = t.max(bounds[3]);
                }
                Err(read_back) => {
                    // Put the block back untouched and report the failure.
                    for _ in 0..added {
                        pdf_page.objects_mut().remove_object_at_index(at)?;
                    }
                    put_back(&mut pdf_page, removed)?;
                    return Err(Error::UnsupportedCharacters {
                        intended: new_text.to_owned(),
                        reads_back_as: read_back,
                    });
                }
            }
        }
        PENDING.with_borrow_mut(|pending| {
            *pending = Some(Pending {
                page,
                index: at,
                removed,
                added,
                text_box,
                width: wrap_width.is_finite().then_some(wrap_width),
                source: wrap_width.is_finite().then(|| new_text.to_owned()),
            })
        });
        Ok(EditPreview {
            method,
            text: new_text.to_owned(),
            bounds: [l, b, r, t],
        })
    })
}

/// Adds `text` on `page` at (`x`, `y`) in PDF points, as a preview. Any earlier
/// preview is discarded first.
///
/// The new text copies the nearest text object's font, size, colour and
/// transform (D-026), restyled by `style` when given (D-027), starting at `x`
/// and vertically centred on `y`. If that font cannot show the text, or the
/// page has no text, `fonts` are used (black, 12 pt, when there is
/// nothing to copy). If no font can show the text, nothing is added and
/// [`Error::UnsupportedCharacters`] is returned. Each line of `text` is a line.
pub fn preview_add(
    page: u16,
    x: f32,
    y: f32,
    text: &str,
    style: Option<&TextStyle>,
    fonts: &Fonts<'_>,
) -> Result<AddPreview, Error> {
    preview_add_wrapped(page, x, y, text, style, fonts, f32::INFINITY)
}

/// [`preview_add`] in a box `width` points wide (P-050, a text box): each paragraph (line of `text`) wraps into
/// lines no wider than that, one line-height (1.2 × size) apart, as the new text's objects.
pub fn preview_add_wrapped(
    page: u16,
    x: f32,
    y: f32,
    text: &str,
    style: Option<&TextStyle>,
    fonts: &Fonts<'_>,
    width: f32,
) -> Result<AddPreview, Error> {
    crate::history::before_change()?;
    with_open(|document| {
        let mut pdf_page = document.pages().get(page.into())?;
        let mut base = nearest_base(&pdf_page, x, y)?;
        // The baseline sits about a third of the text height below the point.
        let height = style.map_or(base.size.value * base.scale(), |s| s.size);
        let first_baseline = y - height * 0.35;
        let line_style = style.copied().unwrap_or(base.style());
        // Lines below the page's bottom margin go to the next page; `starts` marks a paragraph's first line.
        let bottom = pdf_page.boundaries().bounding()?.bounds.bottom().value + PAGE_MARGIN_PT;
        let mut lines = Vec::new();
        let mut starts = Vec::new();
        for paragraph in text.split('\n') {
            starts.push(true);
            if !width.is_finite() || paragraph.trim().is_empty() {
                lines.push(paragraph.trim_end_matches('\r').to_owned());
                continue;
            }
            let wrapped = wrap_lines(
                document,
                &mut pdf_page,
                &base,
                &line_style,
                fonts,
                paragraph,
                width,
            )?
            .ok_or_else(|| Error::UnsupportedCharacters {
                intended: text.to_owned(),
                reads_back_as: String::new(),
            })?;
            starts.resize(starts.len() + wrapped.len().saturating_sub(1), false);
            lines.extend(wrapped);
        }
        let fits = (1..lines.len())
            .find(|&i| first_baseline - i as f32 * height * 1.2 < bottom)
            .unwrap_or(lines.len());
        let rest =
            (fits < lines.len() && lines[fits..].iter().any(|l| !l.trim().is_empty())).then(|| {
                let mut rest = lines[fits].clone();
                for (line, &start) in lines[fits + 1..].iter().zip(&starts[fits + 1..]) {
                    rest.push(if start { '\n' } else { ' ' });
                    rest.push_str(line);
                }
                rest
            });
        lines.truncate(fits);
        let index = pdf_page.objects().len();
        let mut added = 0usize;
        let mut method = EditMethod::Native;
        let (mut l, mut b, mut r, mut t) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (i, line) in lines.iter().enumerate() {
            base.matrix.set_e(x);
            base.matrix.set_f(first_baseline - i as f32 * height * 1.2);
            // An empty line is only space between paragraphs.
            if line.trim().is_empty() {
                continue;
            }
            match insert_text(
                document,
                &mut pdf_page,
                index + added,
                line,
                &base,
                style,
                fonts,
            )? {
                Ok(Placed {
                    method: m,
                    bounds,
                    added: a,
                }) => {
                    if method == EditMethod::Native {
                        method = m;
                    }
                    added += a;
                    l = l.min(bounds[0]);
                    b = b.min(bounds[1]);
                    r = r.max(bounds[2]);
                    t = t.max(bounds[3]);
                }
                Err(read_back) => {
                    for _ in 0..added {
                        pdf_page.objects_mut().remove_object_at_index(index)?;
                    }
                    return Err(Error::UnsupportedCharacters {
                        intended: text.to_owned(),
                        reads_back_as: read_back,
                    });
                }
            }
        }
        if added == 0 {
            return Err(Error::Pdfium("nothing to add".into()));
        }
        PENDING.with_borrow_mut(|pending| {
            *pending = Some(Pending {
                page,
                index,
                removed: Vec::new(),
                added,
                text_box: Some(NEW_TEXT_BOX),
                width: width.is_finite().then_some(width),
                source: Some(text.to_owned()),
            })
        });
        Ok(AddPreview {
            object_index: index,
            preview: EditPreview {
                method,
                text: text.to_owned(),
                bounds: [l, b, r, t],
            },
            rest,
        })
    })
}

/// The space kept free at a page's bottom (new text continues on the next page) and above continued text.
const PAGE_MARGIN_PT: f32 = 72.0;

/// Puts `rest`, text that didn't fit on `page` ([`AddPreview::rest`]), on new pages after it: each the same size,
/// the text at `x` from the top margin, `width` wide, in `style`. Each part is kept as its own text box.
/// Returns the last page used.
pub fn continue_on_new_pages(
    mut page: u16,
    x: f32,
    mut rest: String,
    style: Option<&TextStyle>,
    fonts: &Fonts<'_>,
    width: f32,
) -> Result<u16, Error> {
    loop {
        keep_edit();
        crate::page_ops::insert_blank_page(page)?;
        page += 1;
        let top = with_open(|d| {
            Ok(d.pages()
                .get(page.into())?
                .boundaries()
                .bounding()?
                .bounds
                .top()
                .value)
        })?;
        let size = style.map_or(12.0, |s| s.size);
        let added = preview_add_wrapped(
            page,
            x,
            top - PAGE_MARGIN_PT - size * 0.6,
            &rest,
            style,
            fonts,
            width,
        )?;
        keep_edit();
        match added.rest {
            Some(more) => rest = more,
            None => return Ok(page),
        }
    }
}

/// The style new text at (`x`, `y`) on `page` starts with: the nearest text's
/// (D-026), or black 12 pt Noto Sans on a page without text.
pub fn style_near(page: u16, x: f32, y: f32) -> Result<TextStyle, Error> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        let base = nearest_base(&pdf_page, x, y)?;
        let mut style = base.style();
        if base.font.is_none() {
            style.font = FontChoice::NotoSans;
        }
        Ok(style)
    })
}

/// The look of the text object nearest to (`x`, `y`), or the defaults for a
/// page without text.
fn nearest_base(pdf_page: &PdfPage<'_>, x: f32, y: f32) -> Result<Base, Error> {
    let mut nearest = None;
    let mut nearest_distance = f32::INFINITY;
    for object in pdf_page.objects().iter() {
        let Some(base) = Base::of(&object)? else {
            continue;
        };
        let [left, bottom, right, top] = rect(object.bounds()?);
        let dx = (left - x).max(x - right).max(0.0);
        let dy = (bottom - y).max(y - top).max(0.0);
        let distance = dx.hypot(dy);
        if distance < nearest_distance {
            nearest_distance = distance;
            nearest = Some(base);
        }
    }
    Ok(nearest.unwrap_or(Base {
        matrix: PdfMatrix::IDENTITY,
        fill: PdfColor::BLACK,
        size: PdfPoints::new(12.0),
        font: None,
        font_data: None,
        traits: None,
        stroked: false,
        slanted: false,
        underline: false,
        hidden: false,
    }))
}

/// Keeps the previewed edit in the document.
pub fn keep_edit() {
    // Dropping the pending state frees the removed original object.
    let Some(pending) = PENDING.with_borrow_mut(|pending| pending.take()) else {
        return;
    };
    if let Some(text_box) = pending.text_box
        && let Err(error) = tag_text_box(
            pending.page,
            pending.index,
            pending.added,
            text_box,
            pending.width,
            pending.source.as_deref(),
        )
    {
        log::warn!("pdit: could not tag the text box: {error}");
    }
}

/// Tags the kept text objects `index..index + added` on `page` as text box `text_box` (a new number for
/// [`NEW_TEXT_BOX`]), so the box can be picked, moved and resized (D-081).
fn tag_text_box(
    page: u16,
    index: usize,
    added: usize,
    text_box: i32,
    width: Option<f32>,
    source: Option<&str>,
) -> Result<(), Error> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        let bindings = crate::pdfium().bindings();
        let handle = pdf_page.page_handle();
        // SAFETY: the handles come from this open document and page.
        unsafe {
            let count = bindings.FPDFPage_CountObjects(handle);
            let text_box = match text_box {
                NEW_TEXT_BOX => next_text_box(bindings, handle),
                n => n,
            };
            for i in index..(index + added).min(count as usize) {
                let object = bindings.FPDFPage_GetObject(handle, i as i32);
                if bindings.FPDFPageObj_GetType(object) == FPDF_PAGEOBJ_TEXT as i32 {
                    crate::marks::tag(
                        bindings,
                        document.handle(),
                        object,
                        crate::marks::TEXT_BOX,
                        Some(text_box),
                        width.map(|w| w.round() as i32),
                    );
                    // The typed text goes on the box's first line only.
                    if let Some(source) = source.filter(|_| i == index) {
                        crate::marks::set_box_source(bindings, document.handle(), object, source);
                    }
                }
            }
            if !bindings.is_true(bindings.FPDFPage_GenerateContent(handle)) {
                return Err(Error::Pdfium("could not write the page".into()));
            }
        }
        Ok(())
    })
}

/// The text box for text that the desktop's MuPDF writes (D-081): the box the edited text object `index` is in
/// (`None` when it is in none), or for new text (`index` `None`) a new box's number.
pub fn text_box_for(page: u16, index: Option<usize>) -> Option<i32> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        Ok(match index {
            Some(index) => text_box_at(&pdf_page, index),
            // SAFETY: the page handle comes from this open page.
            None => {
                Some(unsafe { next_text_box(crate::pdfium().bindings(), pdf_page.page_handle()) })
            }
        })
    })
    .ok()
    .flatten()
}

/// The text objects of the text box (D-081) the object at `index` is in; just `index` when it is in none.
pub fn text_box_objects(page: u16, index: usize) -> Vec<usize> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        Ok(match text_box_at(&pdf_page, index) {
            Some(n) => (0..pdf_page.objects().len())
                .filter(|&i| text_box_at(&pdf_page, i) == Some(n))
                .collect(),
            None => vec![index],
        })
    })
    .unwrap_or_else(|_| vec![index])
}

/// Text box `number`'s text (D-081), read back from its lines: a line ends its paragraph when the next line's
/// first word would have fitted on it, and a gap of a line or more is a blank line. For [`rewrap_text_box`].
pub fn text_box_text(page: u16, number: i32) -> Result<String, Error> {
    with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        let mine: Vec<Piece> = pieces(&pdf_page)?
            .into_iter()
            .filter(|p| text_box_at(&pdf_page, p.index) == Some(number))
            .collect();
        let bindings = crate::pdfium().bindings();
        // SAFETY: the object handles come from this open page and are only read.
        let stored = mine
            .iter()
            .filter_map(|p| unsafe {
                crate::marks::box_width(
                    bindings,
                    bindings.FPDFPage_GetObject(pdf_page.page_handle(), p.index as i32),
                )
            })
            .max();
        let indices: Vec<usize> = mine.iter().map(|p| p.index).collect();
        let mut lines: Vec<(String, [f32; 4])> = visual_lines(mine)
            .into_iter()
            .map(|l| (l.text().trim().to_owned(), l.bounds()))
            .collect();
        lines.sort_by(|a, b| b.1[3].total_cmp(&a.1[3]));
        // The text as typed, when the tag keeps it and the box still shows those letters.
        let letters = |t: &str| {
            t.chars()
                .filter(|c| !c.is_whitespace() && *c != '-')
                .collect::<String>()
        };
        let shown: String = lines.iter().map(|(t, _)| letters(t)).collect();
        // SAFETY: as above.
        let source = indices.iter().find_map(|&i| unsafe {
            crate::marks::box_source(
                bindings,
                bindings.FPDFPage_GetObject(pdf_page.page_handle(), i as i32),
            )
        });
        if let Some(source) = source.filter(|s| letters(s) == shown) {
            return Ok(source);
        }
        // The box's width as kept in its tag; else (MuPDF's boxes) its widest line.
        let widest = stored.map_or_else(
            || lines.iter().map(|(_, b)| b[2] - b[0]).fold(0.0, f32::max),
            |w| w as f32,
        );
        let mut text = String::new();
        for (i, (line, b)) in lines.iter().enumerate() {
            if i > 0 {
                let (prev, p) = &lines[i - 1];
                let height = p[3] - p[1];
                // ponytail: the first word's width is guessed from its share of the line's letters.
                let chars = line.chars().count().max(1) as f32;
                let first = line
                    .split_whitespace()
                    .next()
                    .map_or(0, |w| w.chars().count()) as f32;
                let first_width = (b[2] - b[0]) * first / chars;
                text.push_str(if p[1] - b[3] > 0.8 * height {
                    "\n\n"
                } else if (p[2] - p[0]) + 0.3 * height + first_width <= widest {
                    "\n"
                } else if prev.ends_with('-') {
                    ""
                } else {
                    " "
                });
            }
            text.push_str(line);
        }
        Ok(text)
    })
}

/// Re-wraps text box `number` (its `text`, from [`text_box_text`]) to `width` points wide at its left edge — a
/// side handle: the letters keep their size. Kept at once; returns the box's new bounds.
pub fn rewrap_text_box(
    page: u16,
    number: i32,
    text: &str,
    width: f32,
    fonts: &Fonts<'_>,
) -> Result<[f32; 4], Error> {
    let objects = with_open(|document| {
        let pdf_page = document.pages().get(page.into())?;
        Ok((0..pdf_page.objects().len())
            .filter(|&i| text_box_at(&pdf_page, i) == Some(number))
            .collect::<Vec<_>>())
    })?;
    let preview = reflow(page, &objects, text, None, fonts, true, Some(width))?;
    keep_edit();
    Ok(preview.bounds)
}

/// One more than the highest text box number on the page.
pub(crate) unsafe fn next_text_box(bindings: &dyn PdfiumLibraryBindings, page: FPDF_PAGE) -> i32 {
    // SAFETY: the caller's page handle is open; its objects are only read.
    unsafe {
        (0..bindings.FPDFPage_CountObjects(page))
            .filter_map(|i| crate::marks::text_box(bindings, bindings.FPDFPage_GetObject(page, i)))
            .max()
            .unwrap_or(0)
            + 1
    }
}

/// Undoes the previewed edit, if there is one, putting the original object back
/// exactly as it was.
pub fn discard_edit() -> Result<(), Error> {
    let Some(pending) = PENDING.with_borrow_mut(|pending| pending.take()) else {
        return Ok(());
    };
    with_open(|document| {
        let mut page = document.pages().get(pending.page.into())?;
        for _ in 0..pending.added {
            page.objects_mut().remove_object_at_index(pending.index)?;
        }
        put_back(&mut page, pending.removed)
    })
}

/// Puts objects taken off `page` back at their places (ascending).
fn put_back(
    page: &mut PdfPage<'static>,
    removed: Vec<(usize, PdfPageObject<'static>)>,
) -> Result<(), Error> {
    for (at, object) in removed {
        page.objects_mut().insert_object_at_index(at, object)?;
    }
    Ok(())
}

/// Saves the open document (including kept edits) to bytes.
pub fn save_document() -> Result<Vec<u8>, Error> {
    with_open(|document| Ok(document.save_to_bytes()?))
}

/// The fallback font for `text`, embedded as a subset holding only the glyphs
/// `text` needs (D-028). If subsetting fails, the whole font is embedded once
/// and reused.
fn fallback_font_token(
    document: &mut PdfDocument<'static>,
    font: &[u8],
    text: &str,
) -> Result<PdfFontToken, Error> {
    let mut chars: Vec<char> = text.chars().collect();
    chars.sort_unstable();
    chars.dedup();
    // Which font (the app keeps each font's bytes alive, so its address and
    // length identify it), then which characters.
    let face = format!("{:x}:{}:", font.as_ptr() as usize, font.len());
    let key: String = face.clone() + &chars.into_iter().collect::<String>();
    if let Some(token) = FALLBACK.with_borrow(|fonts| fonts.get(&key).copied()) {
        return Ok(token);
    }
    let (key, bytes) = match crate::subset::subset_for_text(font, text) {
        Ok(subset) => (key, subset),
        Err(_) => {
            // The whole font, under a key no text produces.
            let whole = face + "\u{0}whole";
            if let Some(token) = FALLBACK.with_borrow(|fonts| fonts.get(&whole).copied()) {
                return Ok(token);
            }
            (whole, font.to_vec())
        }
    };
    reserve_for_pdfium_copy(bytes.len());
    let token = document
        .fonts_mut()
        .load_true_type_from_bytes(&bytes, true)?;
    FALLBACK.with_borrow_mut(|fonts| fonts.insert(key, token));
    Ok(token)
}

/// A recognised word to lay over a scan: its text and box
/// [left, bottom, right, top] in PDF points.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerWord {
    pub text: String,
    pub rect: [f32; 4],
}

/// Makes a scanned page searchable (D-055): each word goes on the page as
/// invisible text (render mode 3) in Noto Sans, sized and stretched to its box,
/// so Find, select and copy work and other apps can search it too. Words Noto
/// Sans can't show (Arabic script) are left out. Returns how many were added.
pub fn add_text_layer(page: u16, words: &[LayerWord], noto_sans: &[u8]) -> Result<usize, Error> {
    crate::history::before_change()?;
    let words: Vec<&LayerWord> = words
        .iter()
        .filter(|w| !w.text.trim().is_empty() && crate::subset::covers(noto_sans, &w.text))
        .collect();
    if words.is_empty() {
        return Ok(0);
    }
    let all: String = words.iter().map(|w| w.text.as_str()).collect();
    with_open(|document| {
        let font = fallback_font_token(document, noto_sans, &all)?;
        let mut pdf_page = document.pages().get(page.into())?;
        for word in &words {
            let [left, bottom, right, top] = word.rect;
            let height = (top - bottom).max(1.0);
            let mut object =
                PdfPageTextObject::new(document, &word.text, font, PdfPoints::new(height))?;
            object.set_render_mode(PdfPageTextRenderMode::Invisible)?;
            // Stretch the word to its box; its baseline about a fifth of the height
            // above the box's bottom (below it hang the descenders).
            let natural = object.bounds().map_or(0.0, |b| b.width().value);
            let stretch = if natural > 0.0 {
                (right - left) / natural
            } else {
                1.0
            };
            object.reset_matrix(PdfMatrix::new(
                stretch,
                0.0,
                0.0,
                1.0,
                left,
                bottom + height * 0.2,
            ))?;
            pdf_page.objects_mut().add_text_object(object)?;
        }
        Ok(words.len())
    })
}
