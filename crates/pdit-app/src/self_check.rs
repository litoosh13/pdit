//! Development-only check that the PDF engine works inside the app. Runs the two
//! synthetic fixtures through `replace_text_verified`, then an edit session
//! (preview / discard / keep) on the open-document API, and logs the outcome to
//! the browser console. Not compiled into release builds.

use std::cell::Cell;

thread_local! {
    /// Checks passed and failed this run (for the summary, and the CI run's exit code).
    static COUNTS: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
}

/// Logs a self-check line, counting its PASS / FAIL.
fn log(message: &str) {
    COUNTS.with(|c| {
        let (pass, fail) = c.get();
        if message.starts_with("pdit self-check PASS") {
            c.set((pass + 1, fail));
        } else if message.starts_with("pdit self-check FAIL") {
            c.set((pass, fail + 1));
        }
    });
    crate::log(message);
}
use pdit_core::{EditMethod, Error, FontChoice, TextStyle, replace_text_verified};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

const RENTAL: &[u8] = include_bytes!("../../../fixtures/synthetic-rental.pdf");
const SUBSET: &[u8] = include_bytes!("../../../fixtures/synthetic-subset-font.pdf");
const IMAGE: &[u8] = include_bytes!("../../../fixtures/synthetic-image.png");
const WRAPPED: &[u8] = include_bytes!("../../../fixtures/synthetic-wrapped.pdf");
const FORM: &[u8] = include_bytes!("../../../fixtures/synthetic-form.pdf");
const SPLIT: &[u8] = include_bytes!("../../../fixtures/synthetic-split-lines.pdf");
const SCAN: &[u8] = include_bytes!("../../../fixtures/synthetic-scan.pdf");
const ROWS: &[u8] = include_bytes!("../../../fixtures/synthetic-rows.pdf");

pub async fn run(font_url: &str) {
    let font = match fetch_bytes(font_url).await {
        Ok(font) => font,
        Err(error) => {
            return log(&format!(
                "pdit self-check: could not load fallback font: {error:?}"
            ));
        }
    };
    let cases = [
        ("standard font", RENTAL, "890", "999", EditMethod::Native),
        (
            "subset font, new characters",
            SUBSET,
            "890",
            "750",
            EditMethod::FallbackFont,
        ),
    ];
    for (name, pdf, find, replacement, expected) in cases {
        let outcome = replace_text_verified(pdf.to_vec(), find, replacement, &font);
        let message = match outcome {
            Ok(result) => {
                let report = &result.reports[0];
                let ok = report.method == expected && report.final_text.contains(replacement);
                format!(
                    "pdit self-check {}: {name}: {:?}, reads {:?}, {} bytes",
                    if ok { "PASS" } else { "FAIL" },
                    report.method,
                    report.final_text,
                    result.bytes.len()
                )
            }
            Err(error) => format!("pdit self-check FAIL: {name}: {error}"),
        };
        log(&message);
    }
    edit_session(&font);
    style_session(&font);
    paragraph_session(&font);
    form_session();
    shape_session();
    table_session(&font);
    signature_session();
    annotation_session();
    annotation2_session();
    doc_content_session();
    links_session(&font);
    bookmarks_session(&font);
    form_edit_session();
    menus_session(&font);
    placed_text_session(&font);
    copy_paste_session(&font);
    find_session(&font);
    split_replace_session(&font);
    print_session();
    clean_scan_session();
    history_session();
    scan_edit_session(&font);
    crop_session();
    image_crop_session();
    remove_background_session();
    split_session();
    export_session();
    save_names();
    bundled_fonts().await;
    look_alike_session(&font).await;
    fields_session().await;
    scan_session().await;
    ask_session().await;
    fill_session().await;
    mupdf_session().await;
    mupdf_text_box_session(&font).await;
    compress_session().await;
    redact_session().await;
    labels_session().await;
    office_session().await;
    about_session().await;
    page_session();
    expose_page_ops();
    finish().await;
}

/// The summary line; in the desktop app also `self_check_done`, which ends a CI run (selfcheck.yml) with the
/// result as its exit code.
async fn finish() {
    let (pass, fail) = COUNTS.with(Cell::get);
    log(&format!(
        "pdit self-check summary: {pass} passed, {fail} failed"
    ));
    if crate::ai_ui::desktop::available() {
        let args = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&args, &"pass".into(), &pass.into());
        let _ = js_sys::Reflect::set(&args, &"fail".into(), &fail.into());
        let _ = crate::ai_ui::desktop::invoke("self_check_done", &args).await;
    }
}

/// Paragraph grouping + reflow (D-035 later item): on the synthetic wrapped
/// fixture, clicking a line of a wrapped paragraph groups its whole block, a
/// short standalone line stays on its own, and editing a block re-wraps the new
/// text across lines at the block's column width.
fn paragraph_session(font: &[u8]) {
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: paragraph: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(WRAPPED.to_vec()) {
        return check("open", false, error.to_string());
    }
    // Paragraph A: three wrapped lines (baselines 740/724/708), ends "period."
    let a = pdit_core::paragraph_at(0, 100.0, 743.0);
    check(
        "wrapped block groups its 3 lines",
        matches!(&a, Ok(Some(p)) if p.object_indices.len() == 3
            && p.text.starts_with("This wrapped clause")
            && p.text.trim_end().ends_with("period.")),
        format!("{a:?}"),
    );
    // Standalone short line (baseline 672): its own block, not joined to A or C.
    let b = pdit_core::paragraph_at(0, 100.0, 675.0);
    check(
        "standalone line stays alone",
        matches!(&b, Ok(Some(p)) if p.object_indices.len() == 1
            && p.text == "A separate short note stands alone."),
        format!("{b:?}"),
    );
    // Paragraph C: two wrapped lines (baselines 636/620).
    let c = pdit_core::paragraph_at(0, 100.0, 639.0);
    check(
        "second wrapped block groups its 2 lines",
        matches!(&c, Ok(Some(p)) if p.object_indices.len() == 2),
        format!("{c:?}"),
    );

    // Reflow A to a long paragraph: it should re-wrap to several lines.
    let fonts = pdit_core::Fonts::noto(font);
    let long = "This considerably longer replacement paragraph is written on purpose so that when it is reflowed to the original column width it wraps onto three separate lines on the page.";
    let _ = pdit_core::preview_reflow(0, &[0, 1, 2], long, None, &fonts);
    pdit_core::keep_edit();
    let after_long = pdit_core::paragraph_at(0, 100.0, 743.0);
    check(
        "reflow to a longer paragraph wraps to several lines",
        matches!(&after_long, Ok(Some(p)) if p.object_indices.len() >= 2 && p.text == long),
        format!("{after_long:?}"),
    );

    // Fresh copy: reflow A to a short sentence collapses it to one line.
    if pdit_core::open_document(WRAPPED.to_vec()).is_ok() {
        let short = "Short replacement sentence.";
        let _ = pdit_core::preview_reflow(0, &[0, 1, 2], short, None, &fonts);
        pdit_core::keep_edit();
        let after_short = pdit_core::paragraph_at(0, 100.0, 743.0);
        check(
            "reflow to a short sentence collapses to one line",
            matches!(&after_short, Ok(Some(p)) if p.object_indices.len() == 1 && p.text == short),
            format!("{after_short:?}"),
        );
    }

    // Lines split into pieces, even inside words, with a shape between two
    // pieces (fixtures/synthetic-split-lines.pdf): grouped as they look.
    if let Err(error) = pdit_core::open_document(SPLIT.to_vec()) {
        return check("split: open", false, error.to_string());
    }
    let sentence = "The garden club keeps a shared shed where members borrow tools, provided each tool is cleaned and hung on its hook before dusk.";
    let p = pdit_core::paragraph_at(0, 420.0, 742.0);
    check(
        "split: a click on a piece picks the whole wrapped sentence",
        matches!(&p, Ok(Some(p)) if p.object_indices == [0, 2, 3, 4] && p.text == sentence),
        format!("{p:?}"),
    );
    let v = pdit_core::paragraph_at(0, 150.0, 692.0);
    check(
        "split: a line in three pieces is one line",
        matches!(&v, Ok(Some(p)) if p.object_indices == [5, 6, 7] && p.text == "Visitors sign the book."),
        format!("{v:?}"),
    );
    let objects = || pdit_core::text_lines(0).map(|l| l.len()).unwrap_or(0);
    let before = objects();
    let edited = "Members borrow tools for one day.";
    let preview = pdit_core::preview_reflow(0, &[0, 2, 3, 4], edited, None, &fonts);
    let _ = pdit_core::discard_edit();
    let back = pdit_core::paragraph_at(0, 420.0, 742.0);
    check(
        "split: discard puts every piece back",
        preview.is_ok()
            && objects() == before
            && matches!(&back, Ok(Some(p)) if p.object_indices == [0, 2, 3, 4] && p.text == sentence),
        format!("{preview:?}; {before} → {} objects; {back:?}", objects()),
    );
    let _ = pdit_core::preview_reflow(0, &[0, 2, 3, 4], edited, None, &fonts);
    pdit_core::keep_edit();
    let kept = pdit_core::paragraph_at(0, 100.0, 742.0);
    let visitors = pdit_core::paragraph_at(0, 150.0, 692.0);
    check(
        "split: keep leaves one line at the top, the next line untouched",
        matches!(&kept, Ok(Some(p)) if p.text == edited && (p.bounds[3] - 746.0).abs() < 3.0)
            && matches!(&visitors, Ok(Some(p)) if p.text == "Visitors sign the book."),
        format!("{kept:?}; {visitors:?}"),
    );
    pdit_core::close_document();
}

/// Shapes (D-023, feature parity): draw a rectangle, ellipse, line and arrow on
/// a blank page and confirm they embed (the saved file grows).
fn shape_session() {
    use pdit_core::ShapeKind;
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: shapes: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(pages::blank_document()).is_err() {
        return check("open", false, "blank".into());
    }
    let base = pdit_core::save_document().map(|b| b.len()).unwrap_or(0);
    let drawn = [
        pages::add_shape(
            0,
            ShapeKind::Rectangle,
            100.0,
            700.0,
            300.0,
            760.0,
            [31, 33, 36],
            2.0,
            Some([207, 227, 255]),
        ),
        pages::add_shape(
            0,
            ShapeKind::Ellipse,
            100.0,
            600.0,
            300.0,
            660.0,
            [31, 33, 36],
            2.0,
            None,
        ),
        pages::add_shape(
            0,
            ShapeKind::Line,
            100.0,
            560.0,
            300.0,
            560.0,
            [31, 33, 36],
            2.0,
            None,
        ),
        pages::add_shape(
            0,
            ShapeKind::Arrow,
            100.0,
            520.0,
            300.0,
            480.0,
            [211, 58, 44],
            3.0,
            None,
        ),
    ];
    let after = pdit_core::save_document().map(|b| b.len()).unwrap_or(0);
    check(
        "draw rectangle, ellipse, line, arrow",
        drawn.iter().all(|r| r.is_ok()) && after > base,
        format!("{base} -> {after} bytes; {drawn:?}"),
    );
    pdit_core::close_document();
}

/// Table tool (D-023, D-038): a 3 × 4 grid drawn on a blank page, bad sizes
/// (0 rows) clamped instead of failing; a 1 × 1 table grown to 1 × 2 keeps one
/// grid (the new one lands at the same index); widening its first column moves
/// the text in the second cell with it; a stale index is refused instead of
/// deleting other content.
fn table_session(font: &[u8]) {
    use pdit_core::TableLayout;
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: table: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(pages::blank_document()).is_err() {
        return check("open", false, "blank".into());
    }
    let ink = [31, 33, 36];
    let base = pdit_core::save_document().map(|b| b.len()).unwrap_or(0);
    let grid = pages::add_table(0, 72.0, 500.0, 520.0, 700.0, 3, 4, ink, 1.0);
    let clamped = pages::add_table(0, 72.0, 300.0, 520.0, 400.0, 0, 2, ink, 1.0);
    let after = pdit_core::save_document().map(|b| b.len()).unwrap_or(0);
    check(
        "draw 3x4 grid, clamp 0 rows",
        grid.is_ok() && clamped.is_ok() && after > base,
        format!("{base} -> {after} bytes; {grid:?} {clamped:?}"),
    );
    let layout = |cols: Vec<f32>| TableLayout {
        left: 72.0,
        top: 200.0,
        col_widths: cols,
        row_heights: vec![50.0],
    };
    let one = pages::add_table(0, 72.0, 150.0, 272.0, 200.0, 1, 1, ink, 1.0);
    let grown = one.as_ref().ok().map(|&i| {
        pages::replace_table(
            0,
            i,
            &layout(vec![200.0]),
            &layout(vec![100.0, 100.0]),
            ink,
            1.0,
        )
    });
    check(
        "grow 1x1 to 1x2 replaces the grid",
        matches!((&one, &grown), (Ok(i), Some(Ok(j))) if i == j),
        format!("{one:?} -> {grown:?}"),
    );
    // Text in the second cell, then widen the first column by 40 pt.
    let _ = pdit_core::preview_add(0, 180.0, 186.0, "Cell", None, &pdit_core::Fonts::noto(font));
    pdit_core::keep_edit();
    let left_of = || {
        pdit_core::text_lines(0).ok().and_then(|l| {
            l.into_iter()
                .find(|l| l.text == "Cell")
                .map(|l| l.bounds[0])
        })
    };
    let before = left_of();
    let resized = match &grown {
        Some(Ok(i)) => pages::replace_table(
            0,
            *i,
            &layout(vec![100.0, 100.0]),
            &layout(vec![140.0, 60.0]),
            ink,
            1.0,
        ),
        _ => Err(pdit_core::Error::Pdfium("no table".into())),
    };
    let after = left_of();
    check(
        "resize moves cell text with its cell",
        resized.is_ok()
            && matches!((before, after), (Some(b), Some(a)) if (a - b - 40.0).abs() < 0.5),
        format!("{resized:?}; text left {before:?} -> {after:?}"),
    );
    // A stale index (object 0 is the 3x4 grid, not this table) is refused.
    let stale = pages::replace_table(
        0,
        0,
        &layout(vec![140.0, 60.0]),
        &layout(vec![70.0; 3]),
        ink,
        1.0,
    );
    check(
        "stale index is refused",
        stale.is_err(),
        format!("{stale:?}"),
    );
    pdit_core::close_document();
}

/// Signature (D-039): the pad's exporter makes a transparent PNG, and placing
/// it keeps the transparency (PDFium writes a soft mask), so a signature never
/// covers the page with a white box.
fn signature_session() {
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: signature: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    let Some(png) = crate::signature_ui::sample_png() else {
        return check("export PNG", false, "no PNG".into());
    };
    if pdit_core::open_document(pages::blank_document()).is_err() {
        return check("open", false, "blank".into());
    }
    let added = pages::add_image(0, png.clone(), 100.0, 700.0, 120.0);
    let saved = pdit_core::save_document().unwrap_or_default();
    let soft_mask = saved.windows(6).any(|w| w == b"/SMask");
    check(
        "transparent PNG keeps its transparency",
        added.is_ok() && soft_mask,
        format!(
            "{} PNG bytes; {added:?}; /SMask in PDF: {soft_mask}",
            png.len()
        ),
    );
    pdit_core::close_document();
}

/// Annotations part 1 (D-040) on the synthetic rental fixture: the page's
/// words; highlight, underline and strikeout over a word; a sticky note; edit
/// the note and recolour a mark; delete one; a stale index is refused; the
/// marks survive saving and reopening.
fn annotation_session() {
    use pdit_core::annotations::{self as annots, AnnotationKind, MarkupKind};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: annotations: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(RENTAL.to_vec()) {
        return check("open", false, error.to_string());
    }
    let words = annots::words(0).unwrap_or_default();
    let monthly = words.iter().find(|w| w.text == "Monthly").cloned();
    check(
        "words with boxes",
        monthly
            .as_ref()
            .is_some_and(|w| w.bounds[2] > w.bounds[0] && w.bounds[3] > w.bounds[1]),
        format!("{} words; {monthly:?}", words.len()),
    );
    let Some(word) = monthly else {
        return pdit_core::close_document();
    };
    let yellow = [255, 225, 77];
    let added = [
        annots::add_markup(0, MarkupKind::Highlight, &[word.bounds], yellow),
        annots::add_markup(0, MarkupKind::Underline, &[word.bounds], [31, 157, 85]),
        annots::add_markup(0, MarkupKind::Strikeout, &[word.bounds], [214, 51, 127]),
        annots::add_note(0, 400.0, 760.0, "Check this figure"),
    ];
    let listed = annots::annotations(0).unwrap_or_default();
    let kinds: Vec<_> = listed.iter().map(|a| a.kind).collect();
    check(
        "add highlight, underline, strikeout, note",
        added.iter().all(|r| r.is_ok())
            && kinds
                == [
                    AnnotationKind::Markup(MarkupKind::Highlight),
                    AnnotationKind::Markup(MarkupKind::Underline),
                    AnnotationKind::Markup(MarkupKind::Strikeout),
                    AnnotationKind::Note,
                ]
            && listed[0].rects.len() == 1
            && listed[3].text == "Check this figure",
        format!("{added:?}; {listed:?}"),
    );
    let note = annots::set_note_text(0, 3, "Checked");
    let recolour = annots::set_markup_color(0, 0, [124, 196, 255]);
    let after = annots::annotations(0).unwrap_or_default();
    check(
        "edit note, recolour highlight",
        note.is_ok()
            && recolour.is_ok()
            && after.get(3).is_some_and(|a| a.text == "Checked")
            && after.first().is_some_and(|a| a.color == [124, 196, 255]),
        format!("{note:?} {recolour:?}"),
    );
    let stale = annots::set_note_text(0, 0, "not a note");
    check(
        "stale index is refused",
        stale.is_err(),
        format!("{stale:?}"),
    );
    let deleted = annots::delete_annotation(0, 1);
    let left = annots::annotations(0).map(|a| a.len()).unwrap_or(0);
    check(
        "delete the underline",
        deleted.is_ok() && left == 3,
        format!("{deleted:?}; {left} left"),
    );
    let saved = pdit_core::save_document().unwrap_or_default();
    let has = |needle: &[u8]| saved.windows(needle.len()).any(|w| w == needle);
    // For looking at the result: `window.__pditAnnotPdf` (debug builds only).
    let array = js_sys::Uint8Array::from(saved.as_slice());
    let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditAnnotPdf".into(), &array);
    pdit_core::close_document();
    let reopened = pdit_core::open_document(saved.clone())
        .ok()
        .and_then(|_| annots::annotations(0).ok())
        .map(|a| a.len());
    check(
        "saved and reopened",
        reopened == Some(3) && has(b"/Highlight") && has(b"/StrikeOut") && has(b"/Text"),
        format!(
            "{reopened:?} annotations; appearance streams (/AP) in file: {}",
            has(b"/AP")
        ),
    );
    pdit_core::close_document();
}

/// Annotations part 2 (D-041): a pen stroke and a stamp on a blank page are
/// listed, saved with appearance streams (`/AP`) and the stroke's `/InkList`,
/// and survive reopening. `window.__pditAnnot2Pdf` holds the result.
fn annotation2_session() {
    use pdit_core::annotations::{self as annots, AnnotationKind};
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: annotations 2: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(pages::blank_document()).is_err() {
        return check("open", false, "blank".into());
    }
    let stroke: Vec<(f32, f32)> = (0..=24)
        .map(|i| {
            let a = i as f32 / 24.0 * std::f32::consts::TAU;
            (200.0 + 80.0 * a.cos(), 600.0 + 30.0 * a.sin())
        })
        .collect();
    let ink = annots::add_ink(0, &stroke, [211, 58, 44], 2.0);
    let stamp = annots::add_stamp(0, 72.0, 760.0, "Approved", "2 Oct 2026", [31, 157, 85]);
    let listed = annots::annotations(0).unwrap_or_default();
    check(
        "add pen stroke and stamp",
        ink.is_ok()
            && stamp.is_ok()
            && listed.iter().map(|a| a.kind).collect::<Vec<_>>()
                == [AnnotationKind::Ink, AnnotationKind::Stamp]
            && listed[1].text == "APPROVED · 2 Oct 2026",
        format!("{ink:?} {stamp:?}; {listed:?}"),
    );
    let saved = pdit_core::save_document().unwrap_or_default();
    let has = |needle: &[u8]| saved.windows(needle.len()).any(|w| w == needle);
    let array = js_sys::Uint8Array::from(saved.as_slice());
    let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditAnnot2Pdf".into(), &array);
    pdit_core::close_document();
    let reopened = pdit_core::open_document(saved.clone())
        .ok()
        .and_then(|_| annots::annotations(0).ok())
        .map(|a| a.len());
    check(
        "saved with /AP and /InkList, reopened",
        reopened == Some(2) && has(b"/AP") && has(b"/InkList") && has(b"/Stamp"),
        format!(
            "{reopened:?}; /AP {} /InkList {}",
            has(b"/AP"),
            has(b"/InkList")
        ),
    );
    pdit_core::close_document();
    // As the app does it: a text page, an Undo snapshot first, then the stamp
    // and a pen stroke, then the overlay's listing.
    if pdit_core::open_document(RENTAL.to_vec()).is_err() {
        return check("open rental", false, String::new());
    }
    let snap = pages::snapshot().map(|s| s.len());
    log(&format!(
        "pdit self-check: annotations 2: snapshot {snap:?}"
    ));
    let stamp = annots::add_stamp(0, 100.0, 500.0, "Draft", "2 Oct 2026", [29, 111, 216]);
    let ink = annots::add_ink(0, &stroke, [31, 33, 36], 2.0);
    let listed = annots::annotations(0).map(|a| a.len());
    check(
        "app path: text page, snapshot, stamp, pen, list",
        snap.is_ok() && stamp.is_ok() && ink.is_ok() && matches!(listed, Ok(2)),
        format!("{snap:?} {stamp:?} {ink:?} {listed:?}"),
    );
    // Moving and resizing a stamp (D-081): its box and its drawing go together.
    let Ok(index) = stamp else {
        return pdit_core::close_document();
    };
    let width_pt = pdit_core::page_ops::page_sizes()
        .ok()
        .and_then(|s| s.first().map(|s| s.0))
        .unwrap_or(595.0);
    // The stamp's blue pixels inside `[l, b, r, t]` (a render at 1 px per point).
    let blue_in = |[l, b, r, t]: [f32; 4]| {
        let Ok(image) = pdit_core::render_page(0, width_pt as u32) else {
            return 0;
        };
        let (w, h, data) = (image.width() as f32, image.height() as f32, image.data());
        let mut n = 0;
        for py in (h - t).max(0.0) as u32..(h - b).min(h) as u32 {
            for px in l.max(0.0) as u32..r.min(w) as u32 {
                let i = ((py * w as u32 + px) * 4) as usize;
                if data[i + 2] > 150 && data[i] < 120 {
                    n += 1;
                }
            }
        }
        n
    };
    let found = annots::drawn_at(0, 110.0, 490.0);
    let before = found.as_ref().ok().and_then(|f| f.map(|(_, _, b)| b));
    let moved = annots::move_drawn(0, index, 120.0, -150.0);
    let (old_blue, new_blue) = match (before, &moved) {
        (Some(old), Ok(new)) => (blue_in(old), blue_in(*new)),
        _ => (0, 0),
    };
    check(
        "a stamp is found under the pointer and moves with its drawing",
        found
            .as_ref()
            .is_ok_and(|f| f.is_some_and(|(i, k, _)| i == index && k == AnnotationKind::Stamp))
            && moved.as_ref().is_ok_and(|n| {
                before.is_some_and(|o| {
                    (n[0] - o[0] - 120.0).abs() < 0.1 && (n[1] - o[1] + 150.0).abs() < 0.1
                })
            })
            && old_blue == 0
            && new_blue > 50,
        format!(
            "{found:?} → {moved:?}; blue pixels at the old place {old_blue}, at the new {new_blue}"
        ),
    );
    let resized = annots::resize_drawn(0, index, 200.0);
    let grown = resized.as_ref().map(|r| (r[2] - r[0], blue_in(*r)));
    check(
        "a stamp resizes with its drawing",
        grown
            .as_ref()
            .is_ok_and(|(w, blue)| (w - 200.0).abs() < 0.5 && *blue > new_blue),
        format!("{resized:?}; width and blue pixels {grown:?} (before {new_blue})"),
    );
    // The pen drawing (dark, round 200, 600) moves too, its strokes with it.
    let dark_in = |[l, b, r, t]: [f32; 4]| {
        let Ok(image) = pdit_core::render_page(0, width_pt as u32) else {
            return 0;
        };
        let (w, h, data) = (image.width() as f32, image.height() as f32, image.data());
        let mut n = 0;
        for py in (h - t).max(0.0) as u32..(h - b).min(h) as u32 {
            for px in l.max(0.0) as u32..r.min(w) as u32 {
                let i = ((py * w as u32 + px) * 4) as usize;
                if data[i] < 90 && data[i + 1] < 90 && data[i + 2] < 90 {
                    n += 1;
                }
            }
        }
        n
    };
    let pen = annots::drawn_at(0, 200.0, 630.0);
    let pen_moved = match &pen {
        Ok(Some((i, AnnotationKind::Ink, old))) => {
            annots::move_drawn(0, *i, -100.0, -300.0).map(|new| (dark_in(*old), dark_in(new)))
        }
        other => Err(pdit_core::Error::Pdfium(format!(
            "no pen drawing found: {other:?}"
        ))),
    };
    check(
        "a pen drawing is found and moves with its drawing",
        pen_moved
            .as_ref()
            .is_ok_and(|(old, new)| *old == 0 && *new > 50),
        format!("{pen:?}; dark pixels at the old and new place {pen_moved:?}"),
    );
    // A shape pdit draws carries its tag and is found, moved and kept; the page's other content isn't a shape.
    let drawn = pdit_core::page_ops::add_shape(
        0,
        pdit_core::ShapeKind::Rectangle,
        300.0,
        150.0,
        400.0,
        220.0,
        [211, 58, 44],
        3.0,
        None,
    );
    let shape = pdit_core::page_ops::shape_at(0, 350.0, 151.0);
    let not_shapes = [(100.0, 780.0), (60.0, 320.0)].map(|(x, y)| {
        pdit_core::page_ops::shape_at(0, x, y)
            .ok()
            .flatten()
            .is_none()
    });
    let red_in = |[l, b, r, t]: [f32; 4]| {
        let Ok(image) = pdit_core::render_page(0, width_pt as u32) else {
            return 0;
        };
        let (w, h, data) = (image.width() as f32, image.height() as f32, image.data());
        let mut n = 0;
        for py in (h - t).max(0.0) as u32..(h - b).min(h) as u32 {
            for px in l.max(0.0) as u32..r.min(w) as u32 {
                let i = ((py * w as u32 + px) * 4) as usize;
                if data[i] > 170 && data[i + 1] < 110 && data[i + 2] < 110 {
                    n += 1;
                }
            }
        }
        n
    };
    let shape_moved = match &shape {
        Ok(Some(hit)) => pdit_core::page_ops::move_image(0, hit.object_index, 0.0, -100.0)
            .map(|new| (red_in(hit.bounds), red_in(new), new)),
        other => Err(pdit_core::Error::Pdfium(format!(
            "no shape found: {other:?}"
        ))),
    };
    check(
        "a shape is found by its tag (not the page's text or a pen drawing) and moves",
        drawn.is_ok()
            && not_shapes == [true, true]
            && shape_moved
                .as_ref()
                .is_ok_and(|(old, new, _)| *old == 0 && *new > 100),
        format!(
            "{drawn:?} {shape:?} {not_shapes:?}; red pixels at the old and new place {shape_moved:?}"
        ),
    );
    let saved = pdit_core::save_document().unwrap_or_default();
    let has = |needle: &[u8]| saved.windows(needle.len()).any(|w| w == needle);
    check(
        "a moved pen drawing's strokes move too",
        has(b"/InkList") && !has(b"280 600") && has(b"180 300"),
        format!(
            "/InkList {}, old start {}, new start {}: {}",
            has(b"/InkList"),
            has(b"280 600"),
            has(b"180 300"),
            saved
                .windows(8)
                .position(|w| w == b"/InkList")
                .map(
                    |i| String::from_utf8_lossy(&saved[i..(i + 120).min(saved.len())]).into_owned()
                )
                .unwrap_or_default()
        ),
    );
    let kept = pdit_core::open_document(saved)
        .ok()
        .and_then(|_| annots::annotations(0).ok());
    let shape_kept = pdit_core::page_ops::shape_at(0, 350.0, 51.0);
    check(
        "the moved shape keeps its tag after saving",
        shape_kept.as_ref().is_ok_and(Option::is_some),
        format!("{shape_kept:?}"),
    );
    let stamp_bounds = kept.as_ref().and_then(|a| {
        a.iter()
            .find(|a| a.kind == AnnotationKind::Stamp)
            .map(|a| a.bounds)
    });
    check(
        "the moved stamp is saved where it was put",
        stamp_bounds
            .zip(resized.ok())
            .is_some_and(|(k, r)| (k[0] - r[0]).abs() < 0.5 && (k[3] - r[3]).abs() < 0.5)
            && stamp_bounds.is_some_and(|k| blue_in(k) > new_blue),
        format!("{stamp_bounds:?}"),
    );
    pdit_core::close_document();
}

/// Header & footer + watermark (D-042) on a 3-page document: the footer reads
/// "Page n of 3" per page, settings read back from pdit's marks, applying again
/// replaces (no duplicates), the marks survive saving and reopening, and Remove
/// takes them away. `window.__pditDocPdf` holds the saved result.
fn doc_content_session() {
    use pdit_core::doc_content::{self as doc, HeaderFooter, Watermark};
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: document: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(RENTAL.to_vec()).is_err() {
        return check("open", false, String::new());
    }
    let _ = pages::insert_blank_page(0);
    let _ = pages::insert_blank_page(1);
    // Page 2 is turned a quarter clockwise: its header & footer must still
    // sit at the top / bottom as the reader sees it.
    let _ = pages::rotate_page(1, true);
    let lines = |page: u16| -> Vec<String> {
        pdit_core::text_lines(page)
            .map(|l| l.into_iter().map(|l| l.text).collect())
            .unwrap_or_default()
    };
    let hf = HeaderFooter {
        header: [
            "Synthetic lease · {date}".into(),
            String::new(),
            String::new(),
        ],
        footer: [
            String::new(),
            "Page {page} of {pages}".into(),
            String::new(),
        ],
        size_pt: 9.0,
        pages: None,
    };
    let set = doc::set_header_footer(&hf, "2 Oct 2026");
    let page2 = lines(1);
    check(
        "header & footer on every page",
        set.is_ok()
            && page2.iter().any(|l| l == "Page 2 of 3")
            && page2.iter().any(|l| l == "Synthetic lease · 2 Oct 2026")
            && lines(2).iter().any(|l| l == "Page 3 of 3"),
        format!("{set:?}; page 2: {page2:?}"),
    );
    // On the turned page (595 × 842 media, shown 842 wide), the footer at the
    // shown bottom lies near the media's right edge (x ≈ 595 − 27).
    let footer_left = pdit_core::text_lines(1).ok().and_then(|l| {
        l.into_iter()
            .find(|l| l.text == "Page 2 of 3")
            .map(|l| l.bounds[0])
    });
    check(
        "footer stays at the bottom of a turned page",
        footer_left.is_some_and(|x| x > 540.0),
        format!("footer's left edge in page coordinates: {footer_left:?}"),
    );
    let read = doc::header_footer();
    check(
        "settings read back",
        matches!(&read, Ok(Some(r)) if *r == hf),
        format!("{read:?}"),
    );
    let again = doc::set_header_footer(&hf, "2 Oct 2026");
    let count = lines(1).iter().filter(|l| l.starts_with("Page ")).count();
    check(
        "applying again replaces",
        again.is_ok() && count == 1,
        format!("{again:?}; {count} footer line(s)"),
    );
    let wm = Watermark {
        text: "CONFIDENTIAL".into(),
        color: [211, 58, 44],
        opacity: 0.25,
        size_pt: 54.0,
        diagonal: true,
        pages: Some((1, 2)),
    };
    let set_wm = doc::set_watermark(&wm);
    let on = |page: u16| lines(page).iter().any(|l| l == "CONFIDENTIAL");
    check(
        "watermark on pages 1-2 only",
        set_wm.is_ok() && on(0) && on(1) && !on(2),
        format!("{set_wm:?}; {:?}", doc::watermark()),
    );
    let saved = pdit_core::save_document().unwrap_or_default();
    let array = js_sys::Uint8Array::from(saved.as_slice());
    let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditDocPdf".into(), &array);
    pdit_core::close_document();
    let reopened = pdit_core::open_document(saved).is_ok();
    let (hf2, wm2) = (doc::header_footer(), doc::watermark());
    check(
        "settings survive save + reopen",
        reopened
            && matches!(&hf2, Ok(Some(r)) if *r == hf)
            && matches!(&wm2, Ok(Some(w)) if w.text == "CONFIDENTIAL" && w.pages == Some((1, 2))),
        format!("{hf2:?} {wm2:?}"),
    );
    let removed = (doc::remove_header_footer(), doc::remove_watermark());
    let left = lines(1);
    check(
        "remove both",
        matches!(removed, (Ok(6), Ok(2)))
            && !left
                .iter()
                .any(|l| l.starts_with("Page ") || l == "CONFIDENTIAL"),
        format!("{removed:?}; page 2 now: {left:?}"),
    );
    pdit_core::close_document();
}

/// Copy and paste (D-089): a signature picture, a shape and a text box are pasted as objects pdit still recognises
/// (a picture, a tagged shape, a text box with a number of its own), on the same page, on another page and into
/// another document; the picture keeps its transparency; Undo takes a paste back; it all survives saving.
fn copy_paste_session(font: &[u8]) {
    use pdit_core::clip::{self, Copied};
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: copy paste: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    let Some(png) = crate::signature_ui::sample_png() else {
        return check("sample signature", false, String::new());
    };
    if pdit_core::open_document(pages::blank_document()).is_err() {
        return check("open", false, String::new());
    }
    let fonts = pdit_core::Fonts::noto(font);
    let setup = pages::add_image(0, png, 100.0, 700.0, 120.0)
        .and_then(|()| {
            pages::add_shape(
                0,
                pdit_core::ShapeKind::Rectangle,
                300.0,
                600.0,
                400.0,
                650.0,
                [211, 58, 44],
                2.0,
                Some([255, 225, 77]),
            )
        })
        .map_err(|e| e.to_string())
        .and_then(|()| {
            pdit_core::preview_add(0, 72.0, 400.0, "Copied box", None, &fonts)
                .map_err(|e| e.to_string())
        });
    pdit_core::keep_edit();
    let blank = pages::insert_blank_page(0);
    let picture = pages::image_at(0, 110.0, 690.0).ok().flatten();
    let images = |page: u16| {
        (0..800)
            .step_by(4)
            .filter_map(|y| {
                pages::image_at(page, 110.0, y as f32)
                    .ok()
                    .flatten()
                    .map(|h| h.object_index)
            })
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };
    let copied = picture.map(|p| clip::copy(0, Copied::Object(p.object_index)));
    pdit_core::history::new_step();
    let pasted = clip::paste(0, 0.0, -200.0);
    check(
        "a signature pastes as a second picture, moved",
        setup.is_ok()
            && blank.is_ok()
            && matches!(copied, Some(Ok(_)))
            && pasted.as_ref().is_ok_and(|b| b[3] < 520.0 && b[3] > 480.0)
            && images(0) == 2,
        format!("{setup:?} {copied:?} → {pasted:?}, {} pictures", images(0)),
    );
    let clear = pasted
        .as_ref()
        .ok()
        .and_then(|b| pages::image_at(0, b[0] + 2.0, b[3] - 2.0).ok().flatten())
        .map(|h| pdit_core::page_ops::remove_image_background(0, h.object_index));
    check(
        "the pasted signature is a picture pdit can edit",
        matches!(clear, Some(Ok(()))),
        format!("{clear:?}"),
    );
    let undone = pdit_core::history::undo().map(|_| images(0));
    check(
        "Undo takes the paste back",
        matches!(undone, Ok(1)),
        format!("{undone:?}"),
    );
    let shape = pages::shape_at(0, 300.0, 625.0).ok().flatten();
    let copied = shape.map(|s| clip::copy(0, Copied::Object(s.object_index)));
    pdit_core::history::new_step();
    let pasted = clip::paste(1, 0.0, 0.0);
    let there = pages::shape_at(1, 300.0, 625.0).ok().flatten();
    check(
        "a shape pastes onto another page and stays a shape",
        matches!(copied, Some(Ok(_))) && pasted.is_ok() && there.is_some() && clip::has_copy(),
        format!("{copied:?} → {pasted:?}, {there:?}"),
    );
    // A paste lands on top of what is there, also after saving (PDFium draws content streams in order).
    pdit_core::history::new_step();
    let over = clip::paste(1, 10.0, -10.0);
    let top = pdit_core::save_document()
        .map_err(|e| e.to_string())
        .and_then(|bytes| pdit_core::open_document(bytes).map_err(|e| e.to_string()))
        .map(|_| {
            pages::shape_at(1, 350.0, 620.0)
                .ok()
                .flatten()
                .map(|s| s.bounds[0].round())
        });
    check(
        "a paste is drawn on top, also after saving",
        over.is_ok() && matches!(top, Ok(Some(left)) if (left - 309.0).abs() <= 2.0),
        format!("{over:?}; top shape's left edge {top:?}"),
    );
    let colors = there.map(|s| pages::shape_colors(1, s.object_index));
    check(
        "the pasted shape keeps its colours",
        colors.as_ref().is_some_and(|c| {
            c.as_ref()
                .is_ok_and(|c| format!("{c:?}").contains("211") && format!("{c:?}").contains("225"))
        }),
        format!("{colors:?}"),
    );
    let number = |page: u16, x: f32, y: f32| {
        pages::text_box_at(page, x, y)
            .ok()
            .flatten()
            .map(|h| h.object_index)
    };
    let original = number(0, 80.0, 397.0);
    let copied = original.map(|n| clip::copy(0, Copied::TextBox(n as i32)));
    pdit_core::history::new_step();
    let pasted = clip::paste(0, 0.0, -100.0);
    let words = pdit_core::annotations::words(0)
        .unwrap_or_default()
        .into_iter()
        .filter(|w| w.text == "Copied")
        .count();
    let (first, second) = (number(0, 80.0, 397.0), number(0, 80.0, 297.0));
    check(
        "a text box pastes as a box of its own",
        matches!(copied, Some(Ok(_)))
            && pasted.is_ok()
            && words == 2
            && first.is_some()
            && second.is_some()
            && first != second,
        format!("{copied:?} → {pasted:?}; {words} copies; boxes {first:?} {second:?}"),
    );
    let moved = second.map(|n| pages::move_text_box(0, n, 0.0, -50.0));
    check(
        "the pasted box moves alone",
        matches!(moved, Some(Ok(_)))
            && number(0, 80.0, 397.0) == first
            && number(0, 80.0, 247.0) == second,
        format!("{moved:?}"),
    );
    let reopened = pdit_core::save_document()
        .map_err(|e| e.to_string())
        .and_then(|bytes| pdit_core::open_document(bytes).map_err(|e| e.to_string()));
    check(
        "all of it survives saving",
        reopened.is_ok()
            && images(0) == 1
            && pages::shape_at(1, 300.0, 625.0).ok().flatten().is_some()
            && number(0, 80.0, 397.0).is_some()
            && number(0, 80.0, 247.0).is_some(),
        format!("{reopened:?}"),
    );
    // The copy (the text box) goes into another document.
    let other = pdit_core::open_document(pages::blank_document());
    let pasted = clip::paste(0, 0.0, 0.0);
    check(
        "a copy pastes into another document",
        other.is_ok() && pasted.is_ok() && number(0, 80.0, 397.0) == Some(1),
        format!("{pasted:?}, box {:?}", number(0, 80.0, 397.0)),
    );
    pdit_core::close_document();
}

/// Links (D-043): address checks, written-out addresses found by PDFium, a web
/// link on chosen words, edit / refuse / delete, auto-linking, save + reopen.
/// Text added with pdit is a text box (D-081): its lines are found, moved, resized and deleted together; an edit
/// keeps it a box; a second added text is its own box; a note moves.
fn placed_text_session(font: &[u8]) {
    use pdit_core::annotations;
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: text boxes: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(pages::blank_document()).is_err() {
        return check("open", false, String::new());
    }
    let fonts = pdit_core::Fonts::noto(font);
    let added = pdit_core::preview_add(0, 72.0, 700.0, "First line\nSecond line", None, &fonts);
    pdit_core::keep_edit();
    let other = pdit_core::preview_add(0, 300.0, 400.0, "Other box", None, &fonts);
    pdit_core::keep_edit();
    let first = pages::text_box_at(0, 80.0, 697.0);
    let second = pages::text_box_at(0, 305.0, 397.0);
    let empty = pages::text_box_at(0, 500.0, 100.0);
    let number = |hit: &Result<Option<pages::ImageHit>, pdit_core::Error>| {
        hit.as_ref()
            .ok()
            .and_then(|h| h.as_ref().map(|h| h.object_index))
    };
    let tall = first
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .map(|h| h.bounds[3] - h.bounds[1]);
    check(
        "added text is a box with both its lines; another is its own box",
        added.is_ok()
            && other.is_ok()
            && number(&first) == Some(1)
            && number(&second) == Some(2)
            && matches!(empty, Ok(None))
            && tall.is_some_and(|h| h > 20.0),
        format!("{first:?} {second:?} {empty:?}"),
    );
    let word = |text: &str| {
        annotations::words(0)
            .ok()
            .and_then(|w| w.into_iter().find(|w| w.text == text))
            .map(|w| w.bounds)
    };
    let (before_first, before_second) = (word("First"), word("Second"));
    let moved = pages::move_text_box(0, 1, 100.0, -200.0);
    let shift = |a: Option<[f32; 4]>, b: Option<[f32; 4]>| {
        a.zip(b).map(|(a, b)| (b[0] - a[0], b[1] - a[1]))
    };
    let (d1, d2) = (
        shift(before_first, word("First")),
        shift(before_second, word("Second")),
    );
    let near = |d: Option<(f32, f32)>| {
        d.is_some_and(|(x, y)| (x - 100.0).abs() < 0.5 && (y + 200.0).abs() < 0.5)
    };
    check(
        "both lines move together; the other box stays",
        moved.is_ok() && near(d1) && near(d2) && word("Other").is_some_and(|o| o[0] < 310.0),
        format!("{moved:?}; moved by {d1:?} {d2:?}"),
    );
    let width = moved.as_ref().map(|b| b[2] - b[0]).unwrap_or(0.0);
    let resized = pages::resize_text_box(0, 1, width * 2.0);
    check(
        "the box resizes (its text grows)",
        resized
            .as_ref()
            .is_ok_and(|b| ((b[2] - b[0]) - width * 2.0).abs() < 1.0),
        format!("{width} → {resized:?}"),
    );
    // Editing a line keeps it in its box.
    let line = pdit_core::text_lines(0)
        .ok()
        .and_then(|l| l.into_iter().find(|l| l.text.contains("Second")));
    let edited =
        line.map(|l| pdit_core::preview_edit(0, l.object_index, "Second line, edited", &fonts));
    pdit_core::keep_edit();
    let after = word("edited").and_then(|b| {
        pages::text_box_at(0, b[0] + 1.0, (b[1] + b[3]) / 2.0)
            .ok()
            .flatten()
    });
    check(
        "an edited line stays in its box",
        after.as_ref().is_some_and(|h| h.object_index == 1),
        format!("{edited:?}; {after:?}"),
    );
    let deleted = pages::delete_text_box(0, 1);
    check(
        "deleting the box removes all its lines, not the other box",
        deleted.is_ok()
            && word("First").is_none()
            && word("edited").is_none()
            && word("Other").is_some(),
        format!("{deleted:?}"),
    );
    // A kept box with several paragraphs edits again as a whole: line breaks stay, a long line wraps in it.
    let added =
        pdit_core::preview_add_wrapped(0, 72.0, 300.0, "Head\n\nOne\nTwo", None, &fonts, 200.0);
    pdit_core::keep_edit();
    let first = added.as_ref().map(|a| a.object_index).unwrap_or(0);
    let objects = pdit_core::text_box_objects(0, first);
    let long = "Head\n\nOne grows into a much longer line that cannot fit\nTwo";
    let edited = pdit_core::preview_reflow(0, &objects, long, None, &fonts);
    pdit_core::keep_edit();
    let lines = pdit_core::text_lines(0)
        .map(|l| {
            l.into_iter()
                .filter(|l| l.bounds[3] < 320.0 && l.bounds[1] > 150.0)
                .count()
        })
        .unwrap_or(0);
    let right = word("fit").map_or(f32::MAX, |b| b[2]);
    check(
        "a kept box edits again with its line breaks; long lines wrap",
        objects.len() == 3 && edited.is_ok() && lines >= 4 && right < 72.0 + 200.0 + 1.0,
        format!("{objects:?} {edited:?}; {lines} lines; right edge {right}"),
    );
    // A box re-wraps at its own width, not at its widest line.
    let added = pdit_core::preview_add_wrapped(0, 72.0, 480.0, "Short\nBrief", None, &fonts, 400.0);
    pdit_core::keep_edit();
    let first = added.as_ref().map(|a| a.object_index).unwrap_or(0);
    let objects = pdit_core::text_box_objects(0, first);
    let wider = "Short grows longer than either line was\nBrief";
    let edited = pdit_core::preview_reflow(0, &objects, wider, None, &fonts);
    pdit_core::keep_edit();
    let after = pdit_core::text_box_objects(0, first);
    check(
        "a box re-wraps at its own width",
        objects.len() == 2 && edited.is_ok() && after.len() == 2,
        format!("{objects:?} → {after:?}: {edited:?}"),
    );
    if let Some(number) = pdit_core::text_box_for(0, Some(first)) {
        let _ = pages::delete_text_box(0, number as usize);
    }
    // Side handles: a box re-wraps narrower with its letters kept and its text read back the same; a shape
    // stretches one way only.
    let source = "Head\n\nalpha beta gamma delta epsilon zeta\nOne\nTwo";
    let _ = pdit_core::preview_add_wrapped(0, 72.0, 600.0, source, None, &fonts, 400.0);
    pdit_core::keep_edit();
    let number = pages::text_box_at(0, 80.0, 597.0)
        .ok()
        .flatten()
        .map_or(-1, |h| h.object_index as i32);
    let read = pdit_core::text_box_text(0, number).ok();
    let rewrapped = read
        .as_ref()
        .map(|t| pdit_core::rewrap_text_box(0, number, t, 90.0, &fonts));
    let read_again = pdit_core::text_box_text(0, number).ok();
    check(
        "a side handle re-wraps a box; its text reads back the same",
        read.as_deref() == Some(source)
            && rewrapped.as_ref().is_some_and(|r| {
                r.as_ref()
                    .is_ok_and(|b| b[2] - b[0] <= 91.0 && b[3] - b[1] > 60.0)
            })
            && read_again.as_deref() == Some(source),
        format!("{read:?} → {rewrapped:?} → {read_again:?}"),
    );
    let _ = pages::add_shape(
        0,
        pdit_core::ShapeKind::Rectangle,
        300.0,
        100.0,
        400.0,
        150.0,
        [0, 0, 0],
        1.0,
        None,
    );
    let shape = pages::shape_at(0, 350.0, 101.0).ok().flatten();
    let stretched = shape
        .as_ref()
        .map(|h| pages::stretch_image(0, h.object_index, h.bounds[2] - h.bounds[0], 120.0));
    check(
        "a side handle stretches a shape one way",
        shape
            .as_ref()
            .zip(stretched.as_ref())
            .is_some_and(|(h, s)| {
                s.as_ref().is_ok_and(|s| {
                    ((s[2] - s[0]) - (h.bounds[2] - h.bounds[0])).abs() < 0.5
                        && ((s[3] - s[1]) - 120.0).abs() < 0.5
                })
            }),
        format!("{shape:?} → {stretched:?}"),
    );
    // Colours: a shape's line and fill (and taking the fill away), a text box after it re-wraps, a stamp and a pen
    // drawing; a line can't be filled.
    let index = shape.as_ref().map_or(0, |h| h.object_index);
    let blue_on_yellow = pages::set_shape_colors(0, index, [0, 0, 255], Some([255, 255, 0]));
    let filled = pages::shape_colors(0, index).ok();
    let unfilled = pages::set_shape_colors(0, index, [0, 0, 255], None);
    let empty = pages::shape_colors(0, index).ok();
    check(
        "a shape's outline and fill change; the fill can be taken away",
        blue_on_yellow.is_ok()
            && unfilled.is_ok()
            && filled.is_some_and(|c| {
                c.stroke == [0, 0, 255] && c.fill == Some([255, 255, 0]) && c.can_fill
            })
            && empty.is_some_and(|c| c.stroke == [0, 0, 255] && c.fill.is_none()),
        format!("{filled:?}; {empty:?}"),
    );
    let _ = pages::add_shape(
        0,
        pdit_core::ShapeKind::Line,
        300.0,
        60.0,
        400.0,
        90.0,
        [0, 0, 0],
        1.0,
        None,
    );
    let line = pages::last_object(0).ok().flatten();
    let line_colors = line
        .as_ref()
        .and_then(|h| pages::shape_colors(0, h.object_index).ok());
    check(
        "a line has one colour, no fill",
        line_colors.is_some_and(|c| !c.can_fill),
        format!("{line_colors:?}"),
    );
    if let Some(h) = line {
        let _ = pages::delete_image(0, h.object_index);
    }
    let boxed = pages::set_text_box_color(0, number as usize, [200, 0, 0]);
    let read = pages::text_box_color(0, number as usize).ok();
    let _ = pdit_core::rewrap_text_box(0, number, source, 150.0, &fonts);
    let wrapped = pages::text_box_color(0, number as usize).ok();
    check(
        "a text box changes colour and keeps it when it re-wraps",
        boxed.is_ok() && read == Some([200, 0, 0]) && wrapped == Some([200, 0, 0]),
        format!("{boxed:?} {read:?} {wrapped:?}"),
    );
    let stamp = annotations::add_stamp(0, 72.0, 700.0, "Draft", "2026", [0, 0, 0]);
    let ink = annotations::add_ink(
        0,
        &[(72.0, 90.0), (90.0, 110.0), (120.0, 95.0)],
        [0, 0, 0],
        2.0,
    );
    let recolored: Vec<_> = [&stamp, &ink]
        .into_iter()
        .map(|i| {
            i.as_ref().ok().map(|&i| {
                let set = annotations::set_drawn_color(0, i, [0, 150, 0]).is_ok();
                (set, annotations::drawn_color(0, i).ok().flatten())
            })
        })
        .collect();
    check(
        "a stamp and a pen drawing change colour",
        recolored
            .iter()
            .all(|r| *r == Some((true, Some([0, 150, 0])))),
        format!("{recolored:?}"),
    );
    // The drawing was added last: delete it first, so the stamp's index still holds.
    for i in [ink, stamp].into_iter().flatten() {
        let _ = annotations::delete_annotation(0, i);
    }
    let _ = pages::delete_text_box(0, number as usize);
    if let Some(h) = shape {
        let _ = pages::delete_image(0, h.object_index);
    }
    // Text too long for its page continues on a new page after it.
    let long = (1..=40)
        .map(|i| format!("Line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let added = pdit_core::preview_add_wrapped(0, 72.0, 200.0, &long, None, &fonts, 300.0);
    let rest = added.as_ref().ok().and_then(|a| a.rest.clone());
    let last = rest
        .clone()
        .map(|rest| pdit_core::continue_on_new_pages(0, 72.0, rest, None, &fonts, 300.0));
    let page_two =
        |text: &str| annotations::words(1).is_ok_and(|w| w.iter().any(|w| w.text == text));
    check(
        "a long paste continues on a new page",
        rest.as_deref()
            .is_some_and(|r| r.starts_with("Line ") && r.ends_with("Line 40"))
            && matches!(last, Some(Ok(1)))
            && pages::page_sizes().is_ok_and(|s| s.len() == 2)
            && page_two("40")
            && word("1").is_some(),
        format!("{last:?}; rest {:?}", rest.map(|r| r.len())),
    );
    // A note moves (its icon keeps its size).
    let note = annotations::add_note(0, 400.0, 500.0, "Synthetic note");
    let moved_note = note
        .as_ref()
        .map(|&i| annotations::move_drawn(0, i, -50.0, 60.0));
    let listed = annotations::annotations(0)
        .ok()
        .and_then(|a| {
            a.into_iter()
                .find(|a| a.kind == annotations::AnnotationKind::Note)
        })
        .map(|a| a.bounds);
    check(
        "a note moves",
        listed.is_some_and(|b| (b[0] - 350.0).abs() < 0.5 && (b[3] - 560.0).abs() < 0.5),
        format!("{moved_note:?}; {listed:?}"),
    );
    pdit_core::close_document();
}

/// Item-only right-click menus (D-050): on a synthetic page with a text line,
/// a link, a note and a form field, each point gets its own item's menu and
/// empty space the page's.
fn menus_session(font: &[u8]) {
    use pdit_core::form_edit::{self as fe, NewField};
    use pdit_core::{annotations, links};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: menus: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(pdit_core::page_ops::blank_document()).is_err() {
        return check("open", false, String::new());
    }
    let fonts = pdit_core::Fonts::noto(font);
    let _ = pdit_core::preview_add(0, 72.0, 700.0, "Visit the page today", None, &fonts);
    pdit_core::keep_edit();
    let word = |text: &str| {
        annotations::words(0)
            .ok()
            .and_then(|w| w.into_iter().find(|w| w.text == text))
            .map(|w| w.bounds)
    };
    let (Some(visit), Some(today)) = (word("Visit"), word("today")) else {
        return check("text placed", false, String::new());
    };
    let linked = links::add_web_link(0, &[today], "example.net");
    let note = annotations::add_note(0, 400.0, 500.0, "Synthetic note");
    let field = fe::add_field(0, &NewField::Text, [72.0, 300.0, 300.0, 322.0], "name");
    let centre = |[l, b, r, t]: [f32; 4]| ((l + r) / 2.0, (b + t) / 2.0);
    let menu = |point: (f32, f32)| {
        crate::context_menu::item_sections(0, point)
            .first()
            .map(|(label, actions)| format!("{label}: {}", actions.len()))
            .unwrap_or_default()
    };
    // Page numbers… (D-070) is the desktop app's only.
    let page = if crate::ai_ui::desktop::available() {
        "Page: 7"
    } else {
        "Page: 6"
    };
    let cases = [
        // Text added with pdit is a text box (D-089: Copy, Edit text, Add link…, Delete).
        ("text box", centre(visit), "Text box: 4"),
        ("link", centre(today), "Link: 3"),
        ("note", (405.0, 495.0), "Note: 2"),
        ("form field", (150.0, 310.0), "Form field: 2"),
        ("empty space", (300.0, 150.0), page),
    ];
    for (name, point, want) in cases {
        let got = menu(point);
        check(
            name,
            got == want,
            format!("{got} (setup: {linked:?} {note:?} {field:?})"),
        );
    }
}

/// Change all across pieces (fixtures/synthetic-split-lines.pdf): phrases the
/// PDF splits into several text objects ("bor"+"row", "be"+"fore", "Visitors" +
/// " " + "sign…") are found in the joined lines and replaced, the way the AI
/// chat's `change all` and Find's Replace all do it; the other lines stay.
fn split_replace_session(font: &[u8]) {
    use pdit_core::search::{FindOptions, find, find_in, replace_in};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: split replace: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(SPLIT.to_vec()) {
        return check("open", false, error.to_string());
    }
    let fonts = pdit_core::Fonts::noto(font);
    let any = FindOptions::default();
    let per_object = find(0, "borrow", any).map(|m| m.len()).unwrap_or(99);
    let joined = |q: &str| {
        pdit_core::visual_text_lines(0)
            .map(|lines| {
                lines
                    .iter()
                    .map(|l| find_in(&l.text, q, any).len())
                    .sum::<usize>()
            })
            .unwrap_or(0)
    };
    check(
        "a word split mid-way is only found in the joined lines",
        per_object == 0 && joined("borrow") == 1 && joined("before dusk") == 1,
        format!("per object {per_object}, joined {}", joined("borrow")),
    );
    let mut result = Ok(());
    for (old, new) in [
        ("borrow", "lend"),
        ("before dusk", "after dawn"),
        ("Visitors sign", "Guests sign"),
    ] {
        let lines = pdit_core::visual_text_lines(0).unwrap_or_default();
        let Some(line) = lines
            .iter()
            .find(|l| !find_in(&l.text, old, any).is_empty())
        else {
            result = Err(format!("{old:?} not found"));
            break;
        };
        let text = replace_in(&line.text, old, new, any, None);
        if let Err(error) = pdit_core::preview_line(0, &line.object_indices, &text, &fonts) {
            result = Err(error.to_string());
            break;
        }
        pdit_core::keep_edit();
    }
    let lines: Vec<String> = pdit_core::visual_text_lines(0)
        .map(|lines| lines.into_iter().map(|l| l.text).collect())
        .unwrap_or_default();
    check(
        "three split phrases replaced, line by line",
        result.is_ok()
            && lines
                == [
                    "The garden club keeps a shared shed where members lend tools,",
                    "provided each tool is cleaned and hung on its hook after dawn.",
                    "Guests sign the book.",
                ],
        format!("{result:?} {lines:?}"),
    );
    pdit_core::close_document();
}

/// Find & replace (D-051) on a synthetic page: matches with per-word boxes,
/// whole words and case, then Replace all through the line-edit path the app
/// uses.
fn find_session(font: &[u8]) {
    use pdit_core::search::{FindOptions, find, replace_in};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: find: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(pdit_core::page_ops::blank_document()).is_err() {
        return check("open", false, String::new());
    }
    let fonts = pdit_core::Fonts::noto(font);
    for (y, text) in [
        (700.0, "Rent is 890 Euro; rental rent"),
        (680.0, "Pay the Rent early"),
    ] {
        let _ = pdit_core::preview_add(0, 72.0, y, text, None, &fonts);
        pdit_core::keep_edit();
    }
    let any = FindOptions::default();
    let whole = FindOptions {
        whole_word: true,
        ..any
    };
    let found = find(0, "rent", any).unwrap_or_default();
    let lines = pdit_core::text_lines(0).unwrap_or_default();
    let inside = found.iter().all(|m| {
        lines.iter().any(|l| {
            l.object_index == m.object_index
                && m.rect[0] >= l.bounds[0] - 2.0
                && m.rect[2] <= l.bounds[2] + 2.0
                && m.rect[2] - m.rect[0] < (l.bounds[2] - l.bounds[0]) / 2.0
        })
    });
    check(
        "4 matches over 2 lines, each boxed inside its line",
        found.len() == 4 && inside,
        format!(
            "{:?}",
            found
                .iter()
                .map(|m| (m.object_index, m.rect))
                .collect::<Vec<_>>()
        ),
    );
    let counts = (
        find(0, "rent", whole).map_or(usize::MAX, |f| f.len()),
        find(
            0,
            "Rent",
            FindOptions {
                match_case: true,
                ..whole
            },
        )
        .map_or(usize::MAX, |f| f.len()),
        find(0, "xyz", any).map_or(usize::MAX, |f| f.len()),
    );
    check(
        "whole words 3, + match case 2, none 0",
        counts == (3, 2, 0),
        format!("{counts:?}"),
    );
    // Replace all, as search_ui does: one line edit per line, highest index first.
    let mut targets: Vec<_> = found
        .iter()
        .map(|m| (m.object_index, m.line.clone()))
        .collect();
    targets.dedup();
    targets.sort_by_key(|t| std::cmp::Reverse(t.0));
    let edits: Vec<_> = targets
        .iter()
        .map(|(index, line)| {
            let new = replace_in(line, "rent", "fee", whole, None);
            let result = pdit_core::preview_edit(0, *index, &new, &fonts).map(|p| p.text);
            pdit_core::keep_edit();
            result
        })
        .collect();
    let text: Vec<String> = pdit_core::text_lines(0)
        .unwrap_or_default()
        .into_iter()
        .map(|l| l.text)
        .collect();
    check(
        "replace all (whole words): lines read back",
        text.iter().any(|t| t == "fee is 890 Euro; rental fee")
            && text.iter().any(|t| t == "Pay the fee early")
            && find(0, "rent", whole).is_ok_and(|f| f.is_empty()),
        format!("{edits:?} → {text:?}"),
    );
    // The same on a document's own lines (the synthetic rental fixture).
    if pdit_core::open_document(RENTAL.to_vec()).is_err() {
        return check("open rental", false, String::new());
    }
    let found = find(0, "Euro", any).unwrap_or_default();
    let mut targets: Vec<_> = found
        .iter()
        .map(|m| (m.object_index, m.line.clone()))
        .collect();
    targets.dedup();
    targets.sort_by_key(|t| std::cmp::Reverse(t.0));
    let edits: Vec<_> = targets
        .iter()
        .map(|(index, line)| {
            let new = replace_in(line, "Euro", "EUR", any, None);
            let result = pdit_core::preview_edit(0, *index, &new, &fonts).map(|p| p.text);
            pdit_core::keep_edit();
            result
        })
        .collect();
    let text: Vec<String> = pdit_core::text_lines(0)
        .unwrap_or_default()
        .into_iter()
        .map(|l| l.text)
        .collect();
    check(
        "replace all on the fixture's own lines",
        !found.is_empty() && find(0, "Euro", any).is_ok_and(|f| f.is_empty()),
        format!("{} found; {edits:?} → {text:?}", found.len()),
    );
}

/// Print (D-052): a page drawn for paper is 200 dpi wide, and "Leave out"
/// really leaves comments and marks out (a stamp on a blank page).
/// Clean scan (D-068) on fixtures/synthetic-scan.pdf: both pages are scans;
/// the flat scan's shadowed paper turns white, and the photographed page is cut
/// out of the dark table (its corners become paper).
/// Editing a line read from a scan (P-050): the words printed in the picture are covered in the paper's colour
/// and the new text shows. The OCR words are placed by hand on the made-up scan's title.
fn scan_edit_session(font: &[u8]) {
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: scan edit: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(SCAN.to_vec()) {
        return check("open", false, error.to_string());
    }
    let word = |text: &str, rect| pdit_core::LayerWord {
        text: text.into(),
        rect,
    };
    let layered = pdit_core::add_text_layer(
        0,
        &[
            word("Riverside", [52.8, 763.3, 144.0, 780.6]),
            word("Bicycle", [149.2, 759.0, 217.8, 780.6]),
            word("Workshop", [222.6, 759.0, 324.9, 780.6]),
        ],
        font,
    );
    // The darkest channel and the median colour in [left, bottom, right, top] (points) of page 1, drawn 1 px per
    // point (the page is A4).
    let look = |[l, b, r, t]: [f32; 4]| -> Option<(u8, [u8; 3])> {
        let image = pdit_core::render_page(0, 595).ok()?;
        let (w, data) = (image.width() as usize, image.data());
        let mut darkest = 255;
        let mut channels: [Vec<u8>; 3] = Default::default();
        for y in (842.0 - t) as usize..(842.0 - b) as usize {
            for x in l as usize..r as usize {
                let i = (y * w + x) * 4;
                for (c, values) in channels.iter_mut().enumerate() {
                    darkest = darkest.min(data[i + c]);
                    values.push(data[i + c]);
                }
            }
        }
        let median = |mut v: Vec<u8>| {
            v.sort_unstable();
            v.get(v.len() / 2).copied()
        };
        let [r, g, b] = channels;
        Some((darkest, [median(r)?, median(g)?, median(b)?]))
    };
    let workshop = [230.0, 763.0, 320.0, 778.0];
    let before = look(workshop);
    let Some(line) = pdit_core::visual_text_lines(0)
        .ok()
        .and_then(|lines| lines.into_iter().find(|l| l.text.contains("Riverside")))
    else {
        return check("the read line is there", false, format!("{layered:?}"));
    };
    let edited = pdit_core::preview_reflow(
        0,
        &line.object_indices,
        "Lakeside",
        None,
        &pdit_core::Fonts {
            look_alike: None,
            noto_sans: font,
        },
    );
    pdit_core::keep_edit();
    let after = look(workshop);
    let new_word = look([56.0, 764.0, 120.0, 779.0]);
    let paper = look([60.0, 785.0, 320.0, 792.0]);
    check(
        "the printed words are covered",
        before.is_some_and(|(d, _)| d < 100) && after.is_some_and(|(d, _)| d > 140),
        format!("darkest before {before:?}, after {after:?}; {edited:?}"),
    );
    check(
        "the cover has the paper's colour",
        matches!((after, paper), (Some((_, a)), Some((_, p))) if a.iter().zip(p).all(|(a, p)| a.abs_diff(p) <= 12)),
        format!("cover {after:?}, paper above it {paper:?}"),
    );
    check(
        "the new text shows",
        new_word.is_some_and(|(d, _)| d < 100),
        format!("{new_word:?}"),
    );
}

/// Undo / Redo (P-050 #2): every change is kept by the engine's history; a press starts a new step, changes
/// without one are a single step.
fn history_session() {
    use pdit_core::history;
    use pdit_core::page_ops;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: history: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(RENTAL.to_vec()).is_err() {
        return check("open", false, String::new());
    }
    history::clear();
    let sizes = || page_ops::page_sizes().unwrap_or_default();
    let start = sizes();
    let _ = page_ops::rotate_page(0, true);
    history::new_step();
    let _ = page_ops::insert_blank_page(0);
    let two = sizes();
    let first = history::undo().ok().flatten();
    let second = history::undo().ok().flatten();
    check(
        "two steps back",
        two.len() == 2
            && first
                .as_ref()
                .is_some_and(|s| s.len() == 1 && s[0] != start[0])
            && second.as_ref().is_some_and(|s| *s == start)
            && !history::can_undo(),
        format!("{start:?} → {two:?}; undo {first:?}, {second:?}"),
    );
    let again = history::redo().ok().flatten();
    let both = history::redo().ok().flatten();
    check(
        "two steps forward again",
        again
            .as_ref()
            .is_some_and(|s| s.len() == 1 && s[0] != start[0])
            && both.as_ref().is_some_and(|s| s.len() == 2)
            && !history::can_redo(),
        format!("redo {again:?}, {both:?}"),
    );
    // Without a press in between, quick changes are one step (a drag).
    history::new_step();
    let _ = page_ops::rotate_page(0, true);
    let _ = page_ops::rotate_page(0, true);
    let back = history::undo().ok().flatten();
    check(
        "quick changes are one step",
        back.as_ref() == both.as_ref(),
        format!("{back:?} (before them: {both:?})"),
    );
    // A new change after Undo drops the Redo steps.
    let _ = page_ops::delete_page(1);
    check(
        "a change after Undo ends Redo",
        !history::can_redo() && history::can_undo(),
        String::new(),
    );
}

fn clean_scan_session() {
    use pdit_core::scan_clean::{clean_scan, is_scan_page};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: clean scan: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(SCAN.to_vec()) {
        return check("open", false, error.to_string());
    }
    let scans = (is_scan_page(0), is_scan_page(1));
    check(
        "both pages are scans",
        matches!(scans, (Ok(true), Ok(true))),
        format!("{scans:?}"),
    );
    // The darkest of a few pixels at (x, y) fractions of the page, rendered 400 px wide.
    let darkest = |page: u16, spots: &[(f32, f32)]| {
        pdit_core::render_page(page, 400).map(|image| {
            let (w, data) = (image.width() as f32, image.data());
            let h = data.len() as f32 / 4.0 / w;
            spots
                .iter()
                .map(|&(x, y)| {
                    let i = (((y * h) as usize) * w as usize + (x * w) as usize) * 4;
                    data[i].min(data[i + 1]).min(data[i + 2])
                })
                .min()
                .unwrap_or(0)
        })
    };
    // Paper in the shadow (upper right), the lower right, and the table's corners.
    let paper = [(0.85, 0.12), (0.9, 0.9)];
    let corners = [(0.02, 0.02), (0.98, 0.02), (0.98, 0.98), (0.02, 0.98)];
    // Where the title's text starts on the flat scan (it must not move: no cut there).
    let title_x = || {
        pdit_core::render_page(0, 400).map(|image| {
            let (w, data) = (image.width() as usize, image.data());
            let row = (data.len() / 4 / w) * 8 / 100;
            (0..w).find(|&x| data[(row * w + x) * 4] < 100)
        })
    };
    let before = (darkest(0, &paper), darkest(1, &corners));
    let title_before = title_x();
    let cleaned = (clean_scan(0), clean_scan(1));
    let after = (darkest(0, &paper), darkest(1, &corners));
    let title_after = title_x();
    check(
        "a flat scan isn't cut (its text stays put)",
        matches!((&title_before, &title_after), (Ok(Some(a)), Ok(Some(b))) if a.abs_diff(*b) <= 2),
        format!("title starts at {title_before:?} → {title_after:?}"),
    );
    let ok = matches!(cleaned, (Ok(true), Ok(true)))
        && matches!(after, (Ok(a), Ok(b)) if a >= 235 && b >= 200);
    check(
        "shadowed paper white, table cut away",
        ok,
        format!("cleaned {cleaned:?}; darkest before {before:?}, after {after:?}"),
    );
    let size = pdit_core::save_document().map(|b| b.len());
    check(
        "saves",
        size.is_ok(),
        format!("{size:?} bytes (fixture {})", SCAN.len()),
    );
}

/// Crop (D-070) on the synthetic rental page: the crop box sets the shown size
/// and where the visible area starts; the content's bounds are on the page; the
/// whole page brings everything back.
fn crop_session() {
    use pdit_core::page_ops::{content_bounds, crop_page, page_boxes, page_origin, page_sizes};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: crop: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(RENTAL.to_vec()) {
        return check("open", false, error.to_string());
    }
    let whole = page_boxes(0).map(|(_, w)| w);
    let content = content_bounds(0);
    check(
        "content is on the page",
        matches!((&whole, &content), (Ok(w), Ok(Some(c))) if c[0] >= w[0] && c[2] <= w[2] && c[2] > c[0]),
        format!("whole {whole:?}, content {content:?}"),
    );
    let cropped = crop_page(0, [100.0, 400.0, 500.0, 700.0]);
    let (size, origin) = (page_sizes().map(|s| s[0]), page_origin(0));
    check(
        "a crop sets the size and the start",
        cropped.is_ok()
            && matches!(size, Ok((w, h)) if (w - 400.0).abs() < 0.5 && (h - 300.0).abs() < 0.5)
            && matches!(origin, Ok((x, y)) if (x - 100.0).abs() < 0.5 && (y - 400.0).abs() < 0.5),
        format!("{cropped:?}; size {size:?}, origin {origin:?}"),
    );
    let back = whole.as_ref().map(|w| crop_page(0, *w));
    let size = page_sizes().map(|s| s[0]);
    check(
        "the whole page comes back",
        matches!((&back, &size, &whole), (Ok(Ok(())), Ok((w, h)), Ok(b)) if (w - (b[2] - b[0])).abs() < 0.5 && (h - (b[3] - b[1])).abs() < 0.5),
        format!("{back:?}; size {size:?}"),
    );
    let saved = crop_page(0, [100.0, 400.0, 500.0, 700.0])
        .and_then(|()| pdit_core::save_document())
        .and_then(|bytes| pdit_core::open_document(bytes).map(|_| page_origin(0)));
    check(
        "the crop is saved",
        matches!(saved, Ok(Ok((x, _))) if (x - 100.0).abs() < 0.5),
        format!("{saved:?}"),
    );
}

/// Crop image (D-073): a picture red on the left, blue on the right, cropped to its right half, keeps only blue,
/// in the same spot; a turned picture lands in its frame too; a transparent one keeps its transparency.
fn image_crop_session() {
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: crop image: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    let picture = pdit_core::image::RgbImage::from_fn(200, 100, |x, _| {
        if x < 100 {
            pdit_core::image::Rgb([220, 30, 30])
        } else {
            pdit_core::image::Rgb([30, 30, 220])
        }
    });
    let mut png = std::io::Cursor::new(Vec::new());
    if pdit_core::image::DynamicImage::ImageRgb8(picture)
        .write_to(&mut png, pdit_core::image::ImageFormat::Png)
        .is_err()
        || pdit_core::open_document(pages::blank_document()).is_err()
    {
        return check("open", false, "blank + PNG".into());
    }
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.0);
    let added = pages::add_image(0, png.into_inner(), 100.0, 700.0, 200.0);
    let hit = pages::image_at(0, 150.0, 650.0);
    let index = hit
        .as_ref()
        .ok()
        .and_then(|h| h.as_ref())
        .map(|h| h.object_index);
    let cropped = index.map(|i| pages::crop_image(0, i, [200.0, 600.0, 300.0, 700.0]));
    check(
        "the kept part stays in place",
        added.is_ok() && matches!(cropped, Some(Ok(b)) if near(b, [200.0, 600.0, 300.0, 700.0])),
        format!("{added:?}; {hit:?}; {cropped:?}"),
    );
    let width_pt = pages::page_sizes()
        .ok()
        .and_then(|s| s.first().map(|s| s.0))
        .unwrap_or(612.0);
    let colour = pdit_core::render_page(0, width_pt.round() as u32).map(|img| {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let px = |x: usize, y_from_bottom: usize| {
            let i = ((h - y_from_bottom) * w + x) * 4;
            img.data()[i..i + 3].to_vec()
        };
        (px(250, 650), px(150, 650))
    });
    check(
        "only the blue half is left",
        matches!(&colour, Ok((kept, gone)) if kept[2] > 180 && kept[0] < 80 && gone.iter().all(|&c| c > 240)),
        format!("{colour:?}"),
    );
    let turned = index.and_then(|i| {
        // Turned about the page's corner: wherever it lands, the frame is its upper half.
        let [l, b, r, t] = pages::rotate_image(0, i, 90.0).ok()?;
        let frame = [l, b + (t - b) / 2.0, r, t];
        Some((frame, pages::crop_image(0, i, frame)))
    });
    check(
        "a turned picture lands in its frame",
        matches!(&turned, Some((f, Ok(b))) if near(*b, *f)),
        format!("{turned:?}"),
    );
    pdit_core::close_document();
    let Some(sig) = crate::signature_ui::sample_png() else {
        return check("transparent", false, "no PNG".into());
    };
    let kept_mask = pdit_core::open_document(pages::blank_document())
        .map_err(|e| e.to_string())
        .and_then(|_| pages::add_image(0, sig, 100.0, 700.0, 120.0).map_err(|e| e.to_string()))
        .and_then(|()| {
            let hit = pages::image_at(0, 160.0, 690.0)
                .map_err(|e| e.to_string())?
                .ok_or("no image")?;
            let [l, b, r, t] = hit.bounds;
            pages::crop_image(0, hit.object_index, [l, b, (l + r) / 2.0, t])
                .map_err(|e| e.to_string())?;
            pdit_core::save_document().map_err(|e| e.to_string())
        })
        .map(|saved| saved.windows(6).any(|w| w == b"/SMask"));
    check(
        "a transparent picture stays transparent",
        matches!(kept_mask, Ok(true)),
        format!("{kept_mask:?}"),
    );
    pdit_core::close_document();
}

/// Remove background (D-074): a made-up photo of a blue signature on squared, grey-lit paper placed on a page →
/// the page shows through where the paper and grid lines were, the stroke stays blue, the PDF saves a soft mask.
fn remove_background_session() {
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: remove background: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    // 400 × 200 px: paper (200, 198, 190), grid lines every 40 px, a blue band across the middle (the "ink").
    let photo = pdit_core::image::RgbImage::from_fn(400, 200, |x, y| {
        let ink = (95..105).contains(&y) && (40..360).contains(&x);
        if ink {
            pdit_core::image::Rgb([55, 65, 150])
        } else if x % 40 < 2 || y % 40 < 2 {
            pdit_core::image::Rgb([156, 154, 148])
        } else {
            pdit_core::image::Rgb([200, 198, 190])
        }
    });
    let mut png = std::io::Cursor::new(Vec::new());
    if pdit_core::image::DynamicImage::ImageRgb8(photo)
        .write_to(&mut png, pdit_core::image::ImageFormat::Png)
        .is_err()
        || pdit_core::open_document(pages::blank_document()).is_err()
    {
        return check("open", false, "blank + PNG".into());
    }
    // Placed 1 pt per pixel: x 100..500, y 500..700 (PDF points from the bottom).
    let png = png.into_inner();
    let done = pages::add_image(0, png, 100.0, 700.0, 400.0).and_then(|()| {
        let hit = pages::image_at(0, 300.0, 600.0)?
            .ok_or_else(|| pdit_core::Error::Pdfium("no image".into()))?;
        pages::remove_image_background(0, hit.object_index)
    });
    let width_pt = pages::page_sizes()
        .ok()
        .and_then(|s| s.first().map(|s| s.0))
        .unwrap_or(612.0);
    let colours = pdit_core::render_page(0, width_pt.round() as u32).map(|img| {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let px = |x: usize, y_from_bottom: usize| {
            let i = ((h - y_from_bottom) * w + x) * 4;
            img.data()[i..i + 3].to_vec()
        };
        // paper, a grid line (x = 100 + 80), the ink band (y = 700 - 100)
        (px(120, 520), px(181, 650), px(300, 600))
    });
    check(
        "paper and grid lines go, the ink stays",
        done.is_ok()
            && matches!(&colours, Ok((paper, grid, ink)) if paper.iter().all(|&c| c > 245)
                && grid.iter().all(|&c| c > 245) && ink[2] > ink[0] + 60),
        format!("{done:?}; paper, grid, ink: {colours:?}"),
    );
    let saved = pdit_core::save_document().unwrap_or_default();
    check(
        "saved with transparency",
        saved.windows(6).any(|w| w == b"/SMask"),
        format!("{} bytes", saved.len()),
    );
    pdit_core::close_document();
    // A bigger photo shown smaller (900 × 600 px, 245 pt wide): PDFium's processed copy comes back a pixel short
    // and pdfium-render rescales the picture to read it; the ink must still show on every later drawing.
    let big = pdit_core::image::RgbImage::from_fn(900, 600, |x, y| {
        if (290..310).contains(&y) && (90..810).contains(&x) {
            pdit_core::image::Rgb([55, 65, 150])
        } else if x % 60 < 3 || y % 60 < 3 {
            pdit_core::image::Rgb([170, 170, 165])
        } else {
            pdit_core::image::Rgb([215, 214, 207])
        }
    });
    let mut png = std::io::Cursor::new(Vec::new());
    let opened = pdit_core::image::DynamicImage::ImageRgb8(big)
        .write_to(&mut png, pdit_core::image::ImageFormat::Png)
        .is_ok()
        && pdit_core::open_document(pages::blank_document()).is_ok();
    let done = pages::add_image(0, png.into_inner(), 200.0, 700.0, 245.0).and_then(|()| {
        let hit = pages::image_at(0, 320.0, 650.0)?
            .ok_or_else(|| pdit_core::Error::Pdfium("no image".into()))?;
        pages::remove_image_background(0, hit.object_index)
    });
    let page_w = pages::page_sizes()
        .ok()
        .and_then(|s| s.first().map(|s| s.0))
        .unwrap_or(595.0);
    // The ink band: rows 290..310 of 600 at 245/900 pt a pixel → about 82 pt below the picture's top (700).
    let inks: Vec<_> = [page_w.round() as u32, 900, page_w.round() as u32]
        .into_iter()
        .filter_map(|width| {
            let img = pdit_core::render_page(0, width).ok()?;
            let (w, h, k) = (
                img.width() as usize,
                img.height() as usize,
                width as f32 / page_w,
            );
            let (x, y) = ((322.0 * k) as usize, ((700.0 - 81.7) * k) as usize);
            let i = ((h - y) * w + x) * 4;
            Some(img.data()[i..i + 3].to_vec())
        })
        .collect();
    check(
        "a bigger photo keeps its ink when drawn again",
        opened && done.is_ok() && inks.len() == 3 && inks.iter().all(|c| c[2] > c[0] + 60),
        format!("{done:?}; ink at three drawings: {inks:?}"),
    );
    pdit_core::close_document();
}

/// Split into files (D-070) on the 2-page scan fixture: each group becomes a PDF
/// with just those pages; a range that isn't there fails; the open document keeps
/// its pages.
fn split_session() {
    use pdit_core::page_ops::{extract_pages, page_sizes};
    use pdit_core::split::{Split, groups};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: split: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(SCAN.to_vec()) {
        return check("open", false, error.to_string());
    }
    let pages_in = |bytes: Vec<u8>| -> usize {
        pdit_core::open_document(bytes)
            .map(|sizes| sizes.len())
            .unwrap_or(0)
    };
    let files: Vec<Result<Vec<u8>, String>> = groups(2, &Split::EveryPage)
        .into_iter()
        .map(|(a, b)| extract_pages(a, b).map_err(|e| e.to_string()))
        .collect();
    let both = extract_pages(0, 1).map_err(|e| e.to_string());
    let bad = extract_pages(1, 2).is_err() && extract_pages(1, 0).is_err();
    let open_pages = page_sizes().map(|s| s.len());
    let counts: Vec<usize> = files.into_iter().map(|f| f.map_or(0, pages_in)).collect();
    let both_pages = both.map_or(0, pages_in);
    check(
        "every page and both pages; bad ranges refused; the open PDF unchanged",
        counts == [1, 1] && both_pages == 2 && bad && matches!(open_pages, Ok(2)),
        format!("files {counts:?}, both {both_pages}, bad refused {bad}, open {open_pages:?}"),
    );
}

/// Export as (D-071) on the synthetic rental page: PNG and JPEG pictures of the
/// right size with white paper (not transparent), and the page's text.
fn export_session() {
    use pdit_core::page_ops::{page_picture, pages_text};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: export: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(RENTAL.to_vec()) {
        return check("open", false, error.to_string());
    }
    for jpeg in [false, true] {
        let picture = page_picture(0, 96.0, jpeg)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                pdit_core::image::load_from_memory(&bytes).map_err(|e| e.to_string())
            });
        let detail = match &picture {
            Ok(img) => {
                let corner = img.to_rgba8().get_pixel(2, 2).0;
                format!("{}x{}, corner {corner:?}", img.width(), img.height())
            }
            Err(error) => error.clone(),
        };
        check(
            if jpeg {
                "JPEG at 96 dpi"
            } else {
                "PNG at 96 dpi"
            },
            picture.is_ok_and(|img| {
                let corner = img.to_rgba8().get_pixel(2, 2).0;
                img.width().abs_diff(793) <= 1 && corner[3] == 255 && corner[0] > 245
            }),
            detail,
        );
    }
    let text = pages_text(0, 0);
    check(
        "the page's text",
        text.as_ref().is_ok_and(|t| t.contains("Synthetic")),
        format!("{:?}", text.map(|t| t.chars().take(60).collect::<String>())),
    );
}

fn print_session() {
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: print: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(pdit_core::page_ops::blank_document()).is_err() {
        return check("open", false, String::new());
    }
    let stamp =
        pdit_core::annotations::add_stamp(0, 100.0, 500.0, "Draft", "6 Oct 2026", [29, 111, 216]);
    let ink = |comments: bool| {
        pdit_core::render_page_for_print(0, 1653, comments).map(|image| {
            let data = image.data();
            let dark = data
                .chunks(4)
                .filter(|px| px[0] < 200 || px[1] < 200 || px[2] < 200)
                .count();
            (image.width(), image.height(), dark)
        })
    };
    let (with, without) = (ink(true), ink(false));
    let ok = matches!((&with, &without), (Ok((1653, h, a)), Ok((_, _, 0))) if *h > 2300 && *a > 0);
    check(
        "200 dpi, comments printed or left out",
        ok,
        format!("{stamp:?}; with {with:?}, without {without:?}"),
    );
}

/// Find fields (D-053): leafmind's finder, run on the synthetic form's page,
/// finds boxes where the form's 4 fields are, with names from their labels.
async fn fields_session() {
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: find fields: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    // Progress lines: on a slow or stuck machine the log shows which step it reached.
    let loading = js_sys::Date::now();
    log("pdit self-check: find fields: loading the models…");
    let Some(finder) = crate::find_fields_ui::finder().await else {
        return check("load the models", false, String::new());
    };
    log(&format!(
        "pdit self-check: find fields: models loaded in {:.0} ms; looking at the page…",
        js_sys::Date::now() - loading
    ));
    if pdit_core::open_document(FORM.to_vec()).is_err() {
        return check("open", false, String::new());
    }
    let started = js_sys::Date::now();
    let found = pdit_core::fields::find_fields(&finder, 0);
    let ms = js_sys::Date::now() - started;
    let existing = pdit_core::form_fields(0).unwrap_or_default();
    let found = found.unwrap_or_default();
    // Each real field has a suggestion over most of it.
    let hit = existing
        .iter()
        .filter(|e| {
            found.iter().any(|f| {
                let w = e.rect.2.min(f.rect[2]) - e.rect.0.max(f.rect[0]);
                let h = e.rect.3.min(f.rect[3]) - e.rect.1.max(f.rect[1]);
                w > 0.0 && h > 0.0 && w * h > 0.5 * (e.rect.2 - e.rect.0) * (e.rect.3 - e.rect.1)
            })
        })
        .count();
    check(
        "suggestions over the form's own fields",
        !existing.is_empty() && hit >= existing.len() - 1,
        format!(
            "{hit} of {} in {ms:.0} ms; {:?}",
            existing.len(),
            found
                .iter()
                .map(|f| (f.kind, f.name.as_str(), f.filled))
                .collect::<Vec<_>>()
        ),
    );
}

/// The AI analysis (D-055): a text page is "text"; the same page turned into a
/// picture is a "scan"; in the desktop app OCR reads it, the invisible text
/// layer goes on, and Find finds a word where it really is on the page.
async fn scan_session() {
    use pdit_core::analysis::{PageKind, page_kind};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: scans: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(RENTAL.to_vec()).is_err() {
        return check("open", false, String::new());
    }
    let before = page_kind(0);
    let original = pdit_core::annotations::words(0)
        .unwrap_or_default()
        .into_iter()
        .find(|w| w.text == "deposit");
    let made = pdit_core::page_ops::rasterize_page(0, 1240);
    let after = page_kind(0);
    check(
        "text page, then the same page as a picture is a scan",
        matches!(before, Ok(PageKind::Text)) && matches!(after, Ok(PageKind::Scan)),
        format!("{before:?} → {made:?} {after:?}"),
    );
    if !crate::ai_ui::desktop::available() {
        return log("pdit self-check: scans: OCR skipped (not the desktop app)");
    }
    if !ocr_available().await {
        return log("pdit self-check: scans: OCR skipped (OCR is macOS-only for now)");
    }
    let language = crate::ai_ui::desktop::language(0).await;
    let words = crate::ai_ui::desktop::read(0, language.unwrap_or("eng")).await;
    let font = crate::fetch_bytes(&crate::FALLBACK_FONT.to_string())
        .await
        .unwrap_or_default();
    let layered = words
        .as_ref()
        .map(|(w, _)| pdit_core::add_text_layer(0, w, &font));
    let hit = pdit_core::search::find(0, "deposit", pdit_core::search::FindOptions::default())
        .unwrap_or_default()
        .into_iter()
        .next();
    let near = match (&original, &hit) {
        (Some(o), Some(h)) => {
            (o.bounds[0] - h.rect[0]).abs() < 6.0 && (o.bounds[1] - h.rect[1]).abs() < 6.0
        }
        _ => false,
    };
    check(
        "OCR → text layer → Find finds \"deposit\" where it is",
        near && page_kind(0).is_ok_and(|k| k == PageKind::Text),
        format!(
            "language {language:?}; {} words; layer {layered:?}; original {:?}, found {:?}",
            words.as_ref().map_or(0, |(w, _)| w.len()),
            original.map(|o| o.bounds),
            hit.map(|h| h.rect)
        ),
    );
}

/// Ask a question (D-056), desktop app only: the models' download finishes
/// (files already there are kept), the synthetic rental PDF is read, and
/// questions get the document's own sentence, or none.
/// About (desktop app): the version comes from the app, a check reaches
/// GitHub's latest.json, and only pdit's own pages can be opened.
async fn about_session() {
    use crate::ai_ui::desktop;
    use js_sys::{Object, Reflect};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: about: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if !desktop::available() {
        return log("pdit self-check: about: skipped (not the desktop app)");
    }
    let version = desktop::invoke("app_version", &Object::new()).await;
    check(
        "the app's version",
        matches!(&version, Ok(v) if v.as_string().is_some_and(|v| !v.is_empty())),
        format!("{version:?}"),
    );
    let found = desktop::invoke("update_check", &Object::new()).await;
    check(
        "a check answers (newer version or none)",
        found.is_ok(),
        format!("{:?}", found.map(|f| js_sys::JSON::stringify(&f).ok())),
    );
    let args = Object::new();
    let _ = Reflect::set(&args, &"page".into(), &"https://example.com".into());
    let refused = desktop::invoke("open_project_page", &args).await;
    check(
        "any other address is refused",
        refused.is_err(),
        format!("{refused:?}"),
    );
}

/// MuPDF paragraph edits (D-065), desktop only: the wrapped fixture's first paragraph goes through the desktop
/// app's `edit_paragraph` the way an inline edit does, comes back re-wrapped and reads back in PDFium; a point
/// whose paragraph isn't the app's is declined.
/// Compress PDF (D-069, desktop): the real `compress_pdf` command at each level
/// on the synthetic scan and form: the copy opens with the same pages, the form
/// keeps its fields, and no copy is bigger than its input.
async fn compress_session() {
    use crate::ai_ui::desktop;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: compress: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if !desktop::available() {
        return log("pdit self-check: compress: skipped (not the desktop app)");
    }
    for (file, input) in [("scan", SCAN), ("form", FORM)] {
        let _ = pdit_core::open_document(input.to_vec());
        let (pages, fields) = (
            pdit_core::page_ops::page_sizes()
                .map(|s| s.len())
                .unwrap_or(0),
            pdit_core::form_fields(0).map(|f| f.len()).unwrap_or(0),
        );
        let mut sizes = Vec::new();
        let mut ok = pages > 0;
        for level in 0..3 {
            let t = js_sys::Date::now();
            match desktop::invoke_raw("compress_pdf", input, &[("x-level", level.to_string())])
                .await
            {
                Ok(value) => {
                    let out = js_sys::Uint8Array::new(&value).to_vec();
                    let reopened = pdit_core::open_document(out.clone()).is_ok();
                    let same_pages = pdit_core::page_ops::page_sizes()
                        .map(|s| s.len())
                        .unwrap_or(0)
                        == pages;
                    let same_fields =
                        pdit_core::form_fields(0).map(|f| f.len()).unwrap_or(0) == fields;
                    ok &= reopened && same_pages && same_fields && out.len() <= input.len() + 64;
                    sizes.push(format!(
                        "{} B in {:.0} ms",
                        out.len(),
                        js_sys::Date::now() - t
                    ));
                }
                Err(error) => {
                    ok = false;
                    sizes.push(format!("{error:?}"));
                }
            }
        }
        check(
            &format!("{file}: three levels, same pages and fields, never bigger"),
            ok,
            format!(
                "{} B, {pages} pages, {fields} fields → {}",
                input.len(),
                sizes.join(" | ")
            ),
        );
    }
}

/// Redaction (D-086, desktop): the real `redact_pdf` command on the redaction fixture. PDFium opens the copy with the
/// same pages, the marked words are gone from its text, the others stay, the marked form fields are gone.
async fn redact_session() {
    use crate::ai_ui::desktop;
    if !desktop::available() {
        return log("pdit self-check: redact: skipped (not the desktop app)");
    }
    const REDACT: &[u8] = include_bytes!("../../../fixtures/synthetic-redact.pdf");
    const PERSIAN: &[u8] = include_bytes!("../../../fixtures/synthetic-persian.pdf");
    // Mid-line word, kerned text, invisible text, a form field, a field in a group (y from the page's top).
    let areas =
        "0 116.5 78 236 95;0 70 118 300 136;0 70 140 300 156;0 330 142 560 172;0 330 182 560 212";
    let headers = [
        ("x-areas", areas.to_string()),
        ("x-hidden", "1".to_string()),
    ];
    let (ok, detail) = match desktop::invoke_raw("redact_pdf", REDACT, &headers).await {
        Ok(value) => {
            let out = js_sys::Uint8Array::new(&value).to_vec();
            let opened = pdit_core::open_document(out.clone()).is_ok();
            let pages = pdit_core::page_ops::page_sizes()
                .map(|s| s.len())
                .unwrap_or(0);
            let text: String = pdit_core::text_lines(0)
                .map(|lines| lines.into_iter().map(|l| l.text + "\n").collect())
                .unwrap_or_default();
            let fields = pdit_core::form_fields(0).map(|f| f.len()).unwrap_or(99);
            let gone = !["MIDLINE", "KERNED", "INVISIBLE"]
                .iter()
                .any(|w| text.contains(w));
            let kept = ["KEEP-LINE-ONE", "keep-after", "SECRET-COVERED"]
                .iter()
                .all(|w| text.contains(w));
            pdit_core::close_document();
            (
                opened && pages == 3 && gone && kept && fields == 0,
                format!(
                    "{} B, {pages} pages, {fields} fields, words gone {gone}, others kept {kept}",
                    out.len()
                ),
            )
        }
        Err(error) => (false, format!("{error:?}")),
    };
    log(&format!(
        "pdit self-check {}: redact: real removal, copy opens in PDFium: {detail}",
        if ok { "PASS" } else { "FAIL" }
    ));
    // Persian written by MuPDF reads as the letters typed (P-046), in PDFium too.
    let _ = pdit_core::open_document(PERSIAN.to_vec());
    let words: Vec<String> = pdit_core::annotations::words(0)
        .unwrap_or_default()
        .into_iter()
        .map(|w| w.text)
        .collect();
    pdit_core::close_document();
    let wanted = ["ساختگی", "اطلاعات", "شخصی", "آزمایشی", "هیچ"];
    let shaped = words
        .iter()
        .any(|w| w.chars().any(|c| matches!(c as u32, 0xFB50..=0xFEFC)));
    log(&format!(
        "pdit self-check {}: Persian reads as typed: {} words, shaped forms {shaped}: {words:?}",
        if wanted.iter().all(|w| words.iter().any(|r| r == w)) && !shaped {
            "PASS"
        } else {
            "FAIL"
        },
        words.len()
    ));
    // Text marks as the page makes them: a rotated page, and words in single-spaced lines. Exactly those words go.
    for (name, input, page, count) in [
        ("rotated page", REDACT, 2u16, 1usize),
        ("words between lines", WRAPPED, 0, 12),
        ("Persian words", PERSIAN, 0, 2),
    ] {
        let _ = pdit_core::open_document(input.to_vec());
        let words = || -> Vec<String> {
            pdit_core::annotations::words(page)
                .unwrap_or_default()
                .into_iter()
                .map(|w| w.text)
                .collect()
        };
        let before = words();
        // The rotated page's marked word, or a run from the middle of the paragraph.
        let first = before
            .iter()
            .position(|w| w == "SECRET-ROTATED")
            .unwrap_or(before.len() / 3);
        let last = first + count - 1;
        let headers = [
            (
                "x-areas",
                crate::redact_ui::text_mark_areas(page, first, last),
            ),
            ("x-hidden", "0".to_string()),
        ];
        let mut want = before.clone();
        want.drain(first..=last);
        let (ok, detail) = match desktop::invoke_raw("redact_pdf", input, &headers).await {
            Ok(value) => {
                let _ = pdit_core::open_document(js_sys::Uint8Array::new(&value).to_vec());
                let after = words();
                let detail = format!(
                    "{} words → {}, wanted {}",
                    before.len(),
                    after.len(),
                    want.len()
                );
                (after == want, detail)
            }
            Err(error) => (false, format!("{error:?}")),
        };
        pdit_core::close_document();
        log(&format!(
            "pdit self-check {}: redact: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ));
    }
}

/// Page numbers (D-070, desktop): the real `set_page_labels` command on the 2-page
/// scan; PDFium reads the labels back, and they read back as the same ranges.
async fn labels_session() {
    use pdit_core::labels::{Range, Style, ranges_from_labels};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: page numbers: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if !crate::ai_ui::desktop::available() {
        return log("pdit self-check: page numbers: skipped (not the desktop app)");
    }
    let ranges = vec![
        Range {
            first: 0,
            style: Style::RomanLower,
            prefix: String::new(),
            start: 1,
        },
        Range {
            first: 1,
            style: Style::Decimal,
            prefix: "P-".into(),
            start: 7,
        },
    ];
    let headers = [(
        "x-labels",
        String::from(js_sys::encode_uri_component(&crate::labels_ui::spec(
            &ranges,
        ))),
    )];
    let read = match crate::ai_ui::desktop::invoke_raw("set_page_labels", SCAN, &headers).await {
        Ok(value) => {
            let bytes = js_sys::Uint8Array::new(&value).to_vec();
            pdit_core::open_document(bytes)
                .map_err(|e| e.to_string())
                .and_then(|_| pdit_core::page_ops::page_labels().map_err(|e| e.to_string()))
        }
        Err(error) => Err(format!("{error:?}")),
    };
    let ok = matches!(&read, Ok(l) if l == &[Some("i".to_owned()), Some("P-7".to_owned())])
        && read.as_ref().is_ok_and(|l| ranges_from_labels(l) == ranges);
    check(
        "written by MuPDF, read by PDFium as i, P-7",
        ok,
        format!("{read:?}"),
    );
}

/// Export as Word / OpenDocument (D-071, desktop): the real `to_office` command
/// on the wrapped text and the 2-page scan gives zip packages of each kind.
async fn office_session() {
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: office: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if !crate::ai_ui::desktop::available() {
        return log("pdit self-check: office: skipped (not the desktop app)");
    }
    for (file, input, last, format) in [("wrapped", WRAPPED, 0, "docx"), ("scan", SCAN, 1, "odt")] {
        let headers = [
            ("x-first", "0".to_owned()),
            ("x-last", last.to_string()),
            ("x-format", format.to_owned()),
        ];
        let t = js_sys::Date::now();
        let out = crate::ai_ui::desktop::invoke_raw("to_office", input, &headers)
            .await
            .map(|v| js_sys::Uint8Array::new(&v).to_vec());
        let ms = js_sys::Date::now() - t;
        check(
            &format!("{file} → .{format}"),
            matches!(&out, Ok(b) if b.starts_with(b"PK") && b.len() > 1000),
            format!("{:?} in {ms:.0} ms", out.as_ref().map(Vec::len)),
        );
    }
}

async fn mupdf_session() {
    use crate::ai_ui::desktop;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: mupdf: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if !desktop::available() {
        return log("pdit self-check: mupdf: skipped (not the desktop app)");
    }
    let encode = |s: &str| String::from(js_sys::encode_uri_component(s));
    let old = "This wrapped clause continues across multiple lines purely to exercise the reflow editor, so \
               selecting any single line should capture the whole block down to this closing period.";
    let new = old.replace("reflow editor", "reflow text editor");
    let call = |expected: String| {
        let headers = [
            ("x-page", "0".to_owned()),
            ("x-x", "80".to_owned()),
            ("x-y", "100".to_owned()),
            ("x-expected", encode(&expected)),
            ("x-text", encode(&new)),
        ];
        async move { desktop::invoke_raw("edit_paragraph", WRAPPED, &headers).await }
    };
    let t = js_sys::Date::now();
    match call(old.to_owned()).await {
        Ok(value) => {
            let bytes = js_sys::Uint8Array::new(&value).to_vec();
            let ms = js_sys::Date::now() - t;
            let reopened = pdit_core::open_document(bytes.clone()).is_ok();
            let text: String = pdit_core::text_lines(0)
                .map(|lines| {
                    lines
                        .iter()
                        .map(|l| l.text.clone())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
            check(
                "edit comes back and reads in PDFium",
                reopened
                    && joined.contains("reflow text editor")
                    && joined.contains("A separate short note"),
                format!("{} bytes in {ms:.0} ms; reads {joined:?}", bytes.len()),
            );
            pdit_core::close_document();
        }
        Err(e) => check(
            "edit comes back and reads in PDFium",
            false,
            format!("{e:?}"),
        ),
    }
    let declined = call("A separate short note stands alone.".to_owned()).await;
    check(
        "a different paragraph is declined",
        declined
            .as_ref()
            .err()
            .and_then(|e| e.as_string())
            .is_some_and(|e| e.contains("different paragraph")),
        format!("{declined:?}"),
    );
    // A Persian text box (P-050 #16): MuPDF lays it out; the PDF comes back with the letters on the page.
    let headers = [
        ("x-page", "0".to_owned()),
        ("x-x", "72".to_owned()),
        ("x-top", "500".to_owned()),
        ("x-width", "200".to_owned()),
        ("x-size", "12".to_owned()),
        ("x-color", "0,0,0".to_owned()),
        ("x-text", encode("روزانه و ۴ساعته نزولی است.")),
    ];
    let added = desktop::invoke_raw("add_text", WRAPPED, &headers).await;
    let letters = added.as_ref().ok().map(|value| {
        let bytes = js_sys::Uint8Array::new(value).to_vec();
        let opened = pdit_core::open_document(bytes).is_ok();
        let text: String = pdit_core::text_lines(0)
            .map(|lines| {
                lines
                    .iter()
                    .map(|l| l.text.clone())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        pdit_core::close_document();
        (
            opened,
            text.chars()
                .filter(|c| matches!(*c as u32, 0x0600..=0x06FF | 0xFB50..=0xFEFF))
                .count(),
        )
    });
    check(
        "a Persian text box is added",
        matches!(letters, Some((true, n)) if n >= 15),
        format!(
            "{:?}; opened and Persian letters: {letters:?}",
            added.as_ref().err()
        ),
    );
}

/// A text box edited by the desktop app's MuPDF (D-081): the new text is still the same box, the other box too.
async fn mupdf_text_box_session(font: &[u8]) {
    use crate::ai_ui::desktop;
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: mupdf text box: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if !desktop::available() {
        return log("pdit self-check: mupdf text box: skipped (not the desktop app)");
    }
    if pdit_core::open_document(pages::blank_document()).is_err() {
        return check("open", false, String::new());
    }
    let fonts = pdit_core::Fonts::noto(font);
    let _ = pdit_core::preview_add(0, 72.0, 700.0, "Box text to change", None, &fonts);
    pdit_core::keep_edit();
    let _ = pdit_core::preview_add(0, 300.0, 400.0, "Other box", None, &fonts);
    pdit_core::keep_edit();
    let height = pages::page_sizes()
        .ok()
        .and_then(|s| s.first().map(|s| s.1))
        .unwrap_or(842.0);
    // The numbers the app sends MuPDF (editing.rs): the edited line's box, a new box's number.
    let numbers = (
        pdit_core::text_box_for(0, Some(0)),
        pdit_core::text_box_for(0, None),
    );
    check(
        "the app reads the edited line's box and a new box's number",
        numbers == (Some(1), Some(3)),
        format!("{numbers:?}"),
    );
    let (box_, bytes) = (
        pages::text_box_at(0, 80.0, 697.0),
        pdit_core::save_document(),
    );
    pdit_core::close_document();
    let (Ok(Some(hit)), Ok(bytes)) = (box_, bytes) else {
        return check("setup", false, String::new());
    };
    let [left, _, _, top] = hit.bounds;
    let encode = |s: &str| String::from(js_sys::encode_uri_component(s));
    let headers = [
        ("x-page", "0".to_owned()),
        ("x-x", (left + 2.0).to_string()),
        ("x-y", (height - top + 2.0).to_string()),
        ("x-expected", encode("Box text to change")),
        ("x-text", encode("Box text changed by MuPDF")),
        ("x-box", hit.object_index.to_string()),
    ];
    let edited = desktop::invoke_raw("edit_paragraph", &bytes, &headers).await;
    let Ok(value) = edited else {
        return check("edit", false, format!("{edited:?}"));
    };
    if pdit_core::open_document(js_sys::Uint8Array::new(&value).to_vec()).is_err() {
        return check("reopen", false, String::new());
    }
    let word = |text: &str| {
        pdit_core::annotations::words(0)
            .ok()
            .and_then(|w| w.into_iter().find(|w| w.text == text))
            .map(|w| w.bounds)
    };
    let number = |b: Option<[f32; 4]>| {
        b.and_then(|b| {
            pages::text_box_at(0, b[0] + 1.0, (b[1] + b[3]) / 2.0)
                .ok()
                .flatten()
        })
        .map(|h| h.object_index)
    };
    let (changed, other) = (number(word("MuPDF")), number(word("Other")));
    check(
        "the edited text is still box 1, the other still box 2",
        changed == Some(1) && other == Some(2),
        format!("{changed:?} {other:?}"),
    );
    pdit_core::close_document();
}

async fn ask_session() {
    use crate::ai_ui::desktop;
    use js_sys::{Object, Reflect};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: ask: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if !desktop::available() {
        return log("pdit self-check: ask: skipped (not the desktop app)");
    }
    let get = |v: &wasm_bindgen::JsValue, k: &str| Reflect::get(v, &k.into()).unwrap_or_default();
    let _ = desktop::invoke("qa_download", &Object::new()).await;
    let mut status = wasm_bindgen::JsValue::NULL;
    for _ in 0..1200 {
        status = desktop::invoke("qa_status", &Object::new())
            .await
            .unwrap_or_default();
        if get(&status, "downloading").as_bool() != Some(true) {
            break;
        }
        crate::print_ui::pause(500).await;
    }
    check(
        "models ready",
        get(&status, "ready").as_bool() == Some(true),
        format!("{:?}", js_sys::JSON::stringify(&status).ok()),
    );
    let started = js_sys::Date::now();
    let indexed = desktop::invoke_raw("qa_index", RENTAL, &[]).await;
    check(
        "the document is read",
        indexed.is_ok(),
        format!("{indexed:?} in {:.0} ms", js_sys::Date::now() - started),
    );
    for (question, want) in [
        ("When does the lease begin?", Some("1 March 2027")),
        ("How much is the monthly rent?", Some("890")),
        ("Is there a swimming pool?", None),
    ] {
        let args = Object::new();
        let _ = Reflect::set(&args, &"question".into(), &question.into());
        let started = js_sys::Date::now();
        let reply = desktop::invoke("qa_ask", &args).await.unwrap_or_default();
        let text = js_sys::JSON::stringify(&reply)
            .ok()
            .and_then(|s| s.as_string())
            .unwrap_or_default();
        let ok = match want {
            Some(w) => text.contains("\"found\"") && text.contains(w),
            None => text.contains("not_found"),
        };
        check(
            question,
            ok,
            format!("{text} in {:.0} ms", js_sys::Date::now() - started),
        );
    }
    // A form of "LABEL: value" rows in capitals (leafmind 0.8.1): each answer is its own row — read from the PDF's
    // text (R-007) and as a scan's OCR text gives it (one row per line, R-005). With a page of prose after it the
    // rows aren't answered yet (R-006); add ("scan + prose page", [rows, prose]) when leafmind does.
    let rows = "GARDEN CLUB REGISTRATION\nMEMBER NAME: Robin Example\nCLUB NAME: Mossbury Allotment Society\n\
        CLUB ADDRESS: 3 Orchard Road, Mossbury\nPLOT SIZE: Half plot\nSTART OF SEASON: 1 March 2027\n\
        YEARLY FEE: 45 Euro\nWATER ACCESS: Shared tap";
    for (how, ocr) in [
        ("text PDF", Vec::new()),
        ("scan", vec![(1u32, rows.to_owned())]),
    ] {
        let mut body = match ocr.is_empty() {
            true => Vec::new(),
            false => serde_json::to_vec(&ocr).unwrap_or_default(),
        };
        let ocr_len = body.len();
        body.extend(ROWS);
        let indexed =
            desktop::invoke_raw("qa_index", &body, &[("x-ocr", ocr_len.to_string())]).await;
        for (question, want) in [
            ("Club address?", "3 Orchard Road"),
            ("What is the club address?", "3 Orchard Road"),
            ("Club name?", "Mossbury Allotment Society"),
            ("Yearly fee?", "45 Euro"),
        ] {
            let args = Object::new();
            let _ = Reflect::set(&args, &"question".into(), &question.into());
            let reply = desktop::invoke("qa_ask", &args).await.unwrap_or_default();
            let text = js_sys::JSON::stringify(&reply)
                .ok()
                .and_then(|s| s.as_string())
                .unwrap_or_default();
            // The row alone: no other row's label in the answer.
            let others = ["MEMBER", "PLOT", "SEASON", "WATER"]
                .iter()
                .any(|label| text.contains(label));
            check(
                &format!("form row ({how}): {question}"),
                text.contains("\"found\"") && text.contains(want) && !others,
                format!("{indexed:?}; {text}"),
            );
        }
    }
    // A scan: the rental page as a picture, read by OCR (its text layer is invisible, which leafmind's PDF reader
    // skips), so its OCR text goes along (x-ocr).
    if !ocr_available().await {
        log("pdit self-check: ask: a question on a scan skipped (OCR is macOS-only for now)");
    } else if pdit_core::open_document(RENTAL.to_vec()).is_ok()
        && pdit_core::page_ops::rasterize_page(0, 1240).is_ok()
        && let Ok((words, text)) = desktop::read(0, "eng").await
    {
        let font = crate::fetch_bytes(&crate::FALLBACK_FONT.to_string())
            .await
            .unwrap_or_default();
        let _ = pdit_core::add_text_layer(0, &words, &font);
        let mut body = serde_json::to_vec(&[(1u32, &text)]).unwrap_or_default();
        let ocr_len = body.len();
        body.extend(pdit_core::save_document().unwrap_or_default());
        let indexed =
            desktop::invoke_raw("qa_index", &body, &[("x-ocr", ocr_len.to_string())]).await;
        let args = Object::new();
        let _ = Reflect::set(
            &args,
            &"question".into(),
            &"When does the lease begin?".into(),
        );
        let reply = desktop::invoke("qa_ask", &args).await.unwrap_or_default();
        let reply = js_sys::JSON::stringify(&reply)
            .ok()
            .and_then(|s| s.as_string())
            .unwrap_or_default();
        check(
            "a question on a scan (OCR text)",
            reply.contains("\"found\"") && reply.contains("March 2027"),
            format!("{indexed:?}; {reply}"),
        );
    } else {
        check(
            "a question on a scan (OCR text)",
            false,
            "OCR failed".into(),
        );
    }
}

/// Filling a form from a sentence (D-079, leafmind-fill), desktop only: the synthetic membership form (Full name,
/// Email, "I agree to the terms", Country). Each sentence's proposal and time is logged for leafmind (R-008).
async fn fill_session() {
    use crate::fill_cmd::{self, Change, Proposal};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: fill: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if !crate::ai_ui::desktop::available() {
        return log("pdit self-check: fill: skipped (not the desktop app)");
    }
    if pdit_core::open_document(FORM.to_vec()).is_err() {
        return check("open", false, String::new());
    }
    pdit_core::history::clear();
    let Some((fields, json)) = fill_cmd::read_form() else {
        return check("fields read", false, String::new());
    };
    let labels: Vec<String> = fields.0.iter().map(|f| f.label.clone()).collect();
    let started = js_sys::Date::now();
    let prepared = fill_cmd::prepare(&json).await;
    check(
        "fields and their labels read",
        prepared.is_ok()
            && labels.iter().any(|l| l == "Full name")
            && labels.iter().any(|l| l == "Email"),
        format!(
            "{labels:?} in {:.0} ms; {prepared:?}",
            js_sys::Date::now() - started
        ),
    );
    let id = |label: &str| labels.iter().position(|l| l == label);
    let mut proposals = Vec::new();
    for sentence in [
        "my full name is Robin Example",
        "email: r.example@example.org",
        "tick I agree to the terms",
        "country: France",
        "fill in my email",
        "sign the form",
        "my passport number is X1234567",
        "clear the email",
    ] {
        let started = js_sys::Date::now();
        let proposal = fill_cmd::propose(sentence).await;
        log(&format!(
            "pdit self-check: fill: {sentence:?} → {proposal:?} ({:.0} ms)",
            js_sys::Date::now() - started
        ));
        proposals.push(proposal.unwrap_or(Proposal::NoSuchField));
    }
    let one = |p: &Proposal, field: Option<usize>, change: &Change| matches!(p, Proposal::Actions(a) if a.len() == 1 && Some(a[0].field) == field && a[0].change == *change);
    let agree = labels.iter().position(|l| l.contains("agree"));
    check(
        "fill, tick and choose proposals",
        one(
            &proposals[0],
            id("Full name"),
            &Change::Fill("Robin Example".into()),
        ) && one(
            &proposals[1],
            id("Email"),
            &Change::Fill("r.example@example.org".into()),
        ) && one(&proposals[2], agree, &Change::Check(true)),
        format!("{:?}", &proposals[..4]),
    );
    check(
        "no value asks; a signature isn't done here",
        matches!(proposals[4], Proposal::NoValue(_))
            && matches!(proposals[5], Proposal::NotSupported(_)),
        format!("{:?}", &proposals[4..6]),
    );
    // Written only now (the Fill button): the first three, as one Undo step.
    let actions: Vec<_> = proposals[..3]
        .iter()
        .flat_map(|p| match p {
            Proposal::Actions(a) => a.clone(),
            _ => Vec::new(),
        })
        .collect();
    pdit_core::history::new_step();
    let applied = fields.apply(&actions);
    let value = |label: &str| {
        pdit_core::form_fields(0)
            .unwrap_or_default()
            .into_iter()
            .find(|f| {
                f.name
                    .as_deref()
                    .is_some_and(|n| n.to_lowercase().contains(label))
            })
            .map(|f| (f.value, f.checked))
    };
    check(
        "Fill writes the confirmed changes",
        applied.is_ok()
            && value("name") == Some((Some("Robin Example".into()), false))
            && value("email").and_then(|v| v.0).as_deref() == Some("r.example@example.org")
            && value("agree").is_some_and(|v| v.1),
        format!("{applied:?}; {:?}", pdit_core::form_fields(0).ok()),
    );
    let undone = pdit_core::history::undo();
    check(
        "one Undo takes them all back",
        undone.is_ok()
            && value("name").is_some_and(|v| v.0.is_none())
            && value("agree").is_some_and(|v| !v.1),
        format!("{undone:?}; {:?}", pdit_core::form_fields(0).ok()),
    );
}

fn links_session(font: &[u8]) {
    use pdit_core::annotations;
    use pdit_core::links::{self, LinkTarget, normalize_url};
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: links: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    let cases = [
        ("example.org", Some("https://example.org")),
        ("HTTP://Example.org/a?b", Some("HTTP://Example.org/a?b")),
        ("help@example.com", Some("mailto:help@example.com")),
        ("javascript:alert(1)", None),
        ("file:///etc/passwd", None),
        ("localhost:3000", None),
        ("hello", None),
        ("https://exa mple.org", None),
        ("https://", None),
    ];
    let wrong: Vec<_> = cases
        .iter()
        .filter(|(i, want)| normalize_url(i).as_deref() != *want)
        .collect();
    check(
        "addresses accepted / refused",
        wrong.is_empty(),
        format!("wrong: {wrong:?}"),
    );
    if pdit_core::open_document(RENTAL.to_vec()).is_err() {
        return check("open", false, String::new());
    }
    let _ = pages::insert_blank_page(0); // after page 1
    let fonts = pdit_core::Fonts::noto(font);
    let _ = pdit_core::preview_add(
        1,
        72.0,
        700.0,
        "Visit www.example.org or help@example.com today",
        None,
        &fonts,
    );
    pdit_core::keep_edit();
    let found = links::web_addresses(1);
    let urls: Vec<String> = found
        .as_ref()
        .map(|f| f.iter().map(|a| a.url.clone()).collect())
        .unwrap_or_default();
    check(
        "written-out addresses found",
        urls.len() == 2
            && urls.iter().any(|u| u.contains("www.example.org"))
            && urls.iter().any(|u| u == "mailto:help@example.com"),
        format!(
            "{urls:?}; words: {:?}",
            annotations::words(1).map(|w| w.into_iter().map(|w| w.text).collect::<Vec<_>>())
        ),
    );
    let word = annotations::words(1)
        .ok()
        .and_then(|w| w.into_iter().find(|w| w.text == "today"));
    let added = word
        .as_ref()
        .map(|w| links::add_web_link(1, &[w.bounds], "example.net"));
    let target_of = |i: usize| {
        links::links(1)
            .ok()
            .and_then(|l| l.into_iter().find(|l| l.index == i))
            .map(|l| l.target)
    };
    let index = match &added {
        Some(Ok(i)) => *i,
        _ => usize::MAX,
    };
    check(
        "web link on a chosen word",
        target_of(index) == Some(LinkTarget::Web("https://example.net".into())),
        format!("{added:?} → {:?}", target_of(index)),
    );
    let changed = links::set_web_link(1, index, "https://example.com/x");
    let refused = links::set_web_link(1, index, "javascript:alert(1)");
    check(
        "edit, and a script address refused",
        changed.is_ok()
            && refused.is_err()
            && target_of(index) == Some(LinkTarget::Web("https://example.com/x".into())),
        format!("{changed:?} {refused:?} → {:?}", target_of(index)),
    );
    let made = links::link_web_addresses();
    let left = links::web_addresses(1).map(|f| f.len());
    let count = links::links(1).map(|l| l.len());
    check(
        "link web addresses (skips linked text)",
        matches!(made, Ok(2)) && matches!(left, Ok(0)) && matches!(count, Ok(3)),
        format!("made {made:?}, still unlinked {left:?}, links {count:?}"),
    );
    let in_comments = annotations::annotations(1).map(|a| a.len());
    check(
        "links stay out of the comment list",
        matches!(in_comments, Ok(0)),
        format!("{in_comments:?}"),
    );
    // Page links (D-045): written with lopdf, the document reopened.
    let before: Vec<LinkTarget> = links::links(1)
        .map(|l| l.into_iter().map(|l| l.target).collect())
        .unwrap_or_default();
    let or_word = annotations::words(1)
        .ok()
        .and_then(|w| w.into_iter().find(|w| w.text == "or"));
    let page_link = or_word
        .as_ref()
        .map(|w| links::add_page_link(1, &[w.bounds], 0));
    let after: Vec<LinkTarget> = links::links(1)
        .map(|l| l.into_iter().map(|l| l.target).collect())
        .unwrap_or_default();
    check(
        "page link (lopdf) goes to page 1, other links kept",
        matches!(page_link, Some(Ok(i)) if after.get(i) == Some(&LinkTarget::Page(0)))
            && after.len() == before.len() + 1
            && after[..before.len()] == before[..],
        format!("{page_link:?}; {after:?}"),
    );
    let bad = links::add_page_link(1, &[[72.0, 690.0, 90.0, 705.0]], 9);
    let web_after = or_word
        .as_ref()
        .map(|w| links::add_web_link(1, &[w.bounds], "example.com/after"));
    let web_ok = matches!(&web_after, Some(Ok(i)) if links::links(1).ok().and_then(|l| l.into_iter().find(|l| l.index == *i)).map(|l| l.target) == Some(LinkTarget::Web("https://example.com/after".into())));
    if let Some(Ok(i)) = web_after {
        let _ = links::delete_link(1, i);
    }
    check(
        "page 10 of 2 refused; PDFium still edits after the reload",
        bad.is_err() && web_ok,
        format!("{bad:?}; web link after reload ok: {web_ok}"),
    );
    let saved = pdit_core::save_document().unwrap_or_default();
    let array = js_sys::Uint8Array::from(saved.as_slice());
    let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditLinksPdf".into(), &array);
    pdit_core::close_document();
    let reopened = pdit_core::open_document(saved).is_ok();
    let after: Vec<LinkTarget> = links::links(1)
        .map(|l| l.into_iter().map(|l| l.target).collect())
        .unwrap_or_default();
    check(
        "links survive save + reopen",
        reopened && after.len() == 4 && after.contains(&LinkTarget::Page(0)),
        format!("{after:?}"),
    );
    let deleted = links::delete_link(1, index);
    let not_link = links::delete_link(0, 0);
    check(
        "delete (and refuse a non-link)",
        deleted.is_ok() && not_link.is_err() && links::links(1).map(|l| l.len()).ok() == Some(3),
        format!("{deleted:?} {not_link:?}"),
    );
    pdit_core::close_document();
}

/// Bookmarks (D-043, D-045): find headings, write a list (with a non-Latin
/// title and a too-deep level), read it back through PDFium, rename, survive
/// save + reopen, remove all.
fn bookmarks_session(font: &[u8]) {
    use pdit_core::bookmarks::{self, Bookmark};
    use pdit_core::page_ops as pages;
    use pdit_core::{FontChoice, TextStyle};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: bookmarks: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(RENTAL.to_vec()).is_err() {
        return check("open", false, String::new());
    }
    let _ = pages::insert_blank_page(0);
    let _ = pages::insert_blank_page(1);
    let fonts = pdit_core::Fonts::noto(font);
    let style = |size: f32| TextStyle {
        font: FontChoice::NotoSans,
        size,
        color: [0, 0, 0],
        bold: false,
        italic: false,
        underline: false,
    };
    for (page, y, text, size) in [
        (1, 760.0, "Chapter One", 22.0),
        (1, 720.0, "Section 1.1", 16.0),
        (
            1,
            690.0,
            "Body text on the second page, long enough to count as the body size.",
            11.0,
        ),
        (
            1,
            670.0,
            "More body text so the body size clearly wins over the headings here.",
            11.0,
        ),
        (2, 760.0, "Chapter Two", 22.0),
        (
            2,
            720.0,
            "Closing body text on the third page of this synthetic file.",
            11.0,
        ),
    ] {
        let _ = pdit_core::preview_add(page, 72.0, y, text, Some(&style(size)), &fonts);
        pdit_core::keep_edit();
    }
    let none = bookmarks::bookmarks();
    check(
        "none at first",
        matches!(&none, Ok(l) if l.is_empty()),
        format!("{none:?}"),
    );
    let found = bookmarks::heading_bookmarks().unwrap_or_default();
    let short: Vec<(String, Option<u16>, u8)> = found
        .iter()
        .map(|b| (b.title.clone(), b.page, b.level))
        .collect();
    let want = [
        ("Chapter One", 1, 0),
        ("Section 1.1", 1, 1),
        ("Chapter Two", 2, 0),
    ];
    let ours: Vec<_> = short
        .iter()
        .filter(|(t, _, _)| want.iter().any(|(w, _, _)| w == t))
        .cloned()
        .collect();
    check(
        "from headings: chapters level 1, section under it",
        ours == want
            .iter()
            .map(|(t, p, l)| (t.to_string(), Some(*p), *l))
            .collect::<Vec<_>>(),
        format!("{short:?}"),
    );
    let list = vec![
        Bookmark {
            title: "Chapter One".into(),
            page: Some(1),
            top: Some(780.0),
            level: 0,
        },
        Bookmark {
            title: "Résumé ★ فارسی".into(),
            page: Some(1),
            top: None,
            level: 1,
        },
        Bookmark {
            title: "Too deep".into(),
            page: Some(1),
            top: None,
            level: 4,
        },
        Bookmark {
            title: "Chapter Two".into(),
            page: Some(2),
            top: None,
            level: 0,
        },
    ];
    let set = bookmarks::set_bookmarks(&list);
    let read: Vec<(String, Option<u16>, u8)> = bookmarks::bookmarks()
        .map(|l| l.into_iter().map(|b| (b.title, b.page, b.level)).collect())
        .unwrap_or_default();
    let expected: Vec<(String, Option<u16>, u8)> = vec![
        ("Chapter One".into(), Some(1), 0),
        ("Résumé ★ فارسی".into(), Some(1), 1),
        ("Too deep".into(), Some(1), 2),
        ("Chapter Two".into(), Some(2), 0),
    ];
    check(
        "write + read back (non-Latin title; level 4 → 2)",
        set.is_ok() && read == expected,
        format!("{set:?}; {read:?}"),
    );
    let top = bookmarks::bookmarks()
        .ok()
        .and_then(|l| l.first().and_then(|b| b.top));
    check(
        "a bookmark keeps its place on the page",
        top.is_some_and(|t| (t - 780.0).abs() < 0.5),
        format!("{top:?}"),
    );
    let mut renamed = list.clone();
    renamed[3].title = "Chapter 2".into();
    renamed.remove(2);
    let set2 = bookmarks::set_bookmarks(&renamed);
    let titles: Vec<String> = bookmarks::bookmarks()
        .map(|l| l.into_iter().map(|b| b.title).collect())
        .unwrap_or_default();
    check(
        "rename + delete one (whole list written again)",
        set2.is_ok() && titles == ["Chapter One", "Résumé ★ فارسی", "Chapter 2"],
        format!("{set2:?}; {titles:?}"),
    );
    let saved = pdit_core::save_document().unwrap_or_default();
    let array = js_sys::Uint8Array::from(saved.as_slice());
    let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditBookmarksPdf".into(), &array);
    pdit_core::close_document();
    let reopened = pdit_core::open_document(saved).is_ok();
    let again = bookmarks::bookmarks().map(|l| l.len());
    let lines = pdit_core::text_lines(1).map(|l| l.len());
    check(
        "survive save + reopen; text still readable",
        reopened && matches!(again, Ok(3)) && matches!(lines, Ok(n) if n >= 4),
        format!("{again:?} bookmarks, page 2 lines {lines:?}"),
    );
    let cleared = bookmarks::set_bookmarks(&[]);
    let left = bookmarks::bookmarks().map(|l| l.len());
    check(
        "remove all",
        cleared.is_ok() && matches!(left, Ok(0)),
        format!("{cleared:?} → {left:?}"),
    );
    pdit_core::close_document();
}

/// Creating and editing form fields (D-047): add all four kinds (two radios
/// in one group), refuse a taken name, fill them as today, move keeping the
/// value, change settings, refuse a stale selection, delete, save + reopen;
/// and add to a document that already has a form.
fn form_edit_session() {
    use pdit_core::FieldKind;
    use pdit_core::form_edit::{self as fe, FieldSettings, NewField};
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: form edit: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if pdit_core::open_document(RENTAL.to_vec()).is_err() {
        return check("open", false, String::new());
    }
    let rect = |f: &pdit_core::FormField| [f.rect.0, f.rect.1, f.rect.2, f.rect.3];
    let fields = || pdit_core::form_fields(0).unwrap_or_default();
    let find = |name: &str| {
        fields()
            .into_iter()
            .find(|f| f.name.as_deref() == Some(name))
    };
    let by_choice = |c: &str| {
        fields()
            .into_iter()
            .find(|f| f.choice.as_deref() == Some(c))
    };
    let missing = |what: &str| check(&format!("{what} found"), false, format!("{:?}", fields()));
    let added = [
        fe::add_field(0, &NewField::Text, [72.0, 560.0, 300.0, 582.0], "full_name"),
        fe::add_field(0, &NewField::Checkbox, [72.0, 530.0, 86.0, 544.0], "agree"),
        fe::add_field(
            0,
            &NewField::Radio {
                choice: "Small".into(),
            },
            [72.0, 500.0, 86.0, 514.0],
            "size",
        ),
        fe::add_field(
            0,
            &NewField::Radio {
                choice: "Large".into(),
            },
            [152.0, 500.0, 166.0, 514.0],
            "size",
        ),
        fe::add_field(
            0,
            &NewField::Dropdown {
                options: vec!["Germany".into(), "France".into(), "Italy".into()],
            },
            [72.0, 460.0, 220.0, 482.0],
            "country",
        ),
    ];
    let listed: Vec<(FieldKind, Option<String>, Option<String>)> = fields()
        .into_iter()
        .map(|f| (f.kind, f.name, f.choice))
        .collect();
    check(
        "add text, checkbox, 2 radios in one group, dropdown",
        added.iter().all(Result::is_ok)
            && listed
                == vec![
                    (FieldKind::Text, Some("full_name".into()), None),
                    (
                        FieldKind::Checkbox,
                        Some("agree".into()),
                        Some("Yes".into()),
                    ),
                    (FieldKind::Radio, Some("size".into()), Some("Small".into())),
                    (FieldKind::Radio, Some("size".into()), Some("Large".into())),
                    (FieldKind::ComboBox, Some("country".into()), None),
                ],
        format!("{added:?}; {listed:?}"),
    );
    let dup = fe::add_field(0, &NewField::Text, [72.0, 400.0, 200.0, 420.0], "agree");
    check("a taken name is refused", dup.is_err(), format!("{dup:?}"));
    let (Some(text), Some(agree), Some(large), Some(combo)) = (
        find("full_name"),
        find("agree"),
        by_choice("Large"),
        find("country"),
    ) else {
        return missing("the new fields");
    };
    let filled = [
        pdit_core::fill_text(0, text.annotation, "Jordan Rivera"),
        pdit_core::toggle_choice(0, agree.annotation),
        pdit_core::toggle_choice(0, large.annotation),
        pdit_core::select_option(0, combo.annotation, 1),
    ];
    let state = |name: &str| find(name).map(|f| (f.value, f.checked));
    check(
        "fill them as today",
        filled.iter().all(Result::is_ok)
            && state("full_name") == Some((Some("Jordan Rivera".into()), false))
            && state("agree").is_some_and(|s| s.1)
            && by_choice("Large").is_some_and(|f| f.checked)
            && find("country").and_then(|f| f.value).as_deref() == Some("France"),
        format!("{filled:?}"),
    );
    let Some(text) = find("full_name") else {
        return missing("full_name");
    };
    let moved = fe::set_field_rect(0, text.annotation, rect(&text), [72.0, 600.0, 340.0, 630.0]);
    let after = find("full_name");
    check(
        "move + resize keeps the value",
        moved.is_ok()
            && after.as_ref().is_some_and(|f| {
                f.value.as_deref() == Some("Jordan Rivera") && (f.rect.2 - 340.0).abs() < 1.0
            }),
        format!("{moved:?}; {after:?}"),
    );
    let (Some(text), Some(large), Some(combo)) =
        (find("full_name"), by_choice("Large"), find("country"))
    else {
        return missing("fields for settings");
    };
    let renamed = fe::set_field_settings(
        0,
        text.annotation,
        rect(&text),
        &FieldSettings {
            name: "name".into(),
            required: true,
            options: None,
            choice: None,
        },
    );
    let rechoiced = fe::set_field_settings(
        0,
        large.annotation,
        rect(&large),
        &FieldSettings {
            name: "size".into(),
            required: false,
            options: None,
            choice: Some("Big".into()),
        },
    );
    let reoptioned = fe::set_field_settings(
        0,
        combo.annotation,
        rect(&combo),
        &FieldSettings {
            name: "country".into(),
            required: false,
            options: Some(vec!["Germany".into(), "Spain".into()]),
            choice: None,
        },
    );
    check(
        "settings: rename + required, radio choice, dropdown options",
        renamed.is_ok()
            && rechoiced.is_ok()
            && reoptioned.is_ok()
            && find("name")
                .is_some_and(|f| f.required && f.value.as_deref() == Some("Jordan Rivera"))
            && by_choice("Big").is_some_and(|f| f.checked)
            && find("country")
                .is_some_and(|f| f.options == ["Germany", "Spain"] && f.value.is_none()),
        format!("{renamed:?} {rechoiced:?} {reoptioned:?}; {:?}", fields()),
    );
    let Some(agree) = find("agree") else {
        return missing("agree");
    };
    let stale = fe::delete_field(0, agree.annotation, [1.0, 1.0, 2.0, 2.0]);
    check(
        "a stale selection is refused",
        stale.is_err(),
        format!("{stale:?}"),
    );
    let Some(small) = by_choice("Small") else {
        return missing("Small");
    };
    let d1 = fe::delete_field(0, small.annotation, rect(&small));
    let left_in_group = fields()
        .iter()
        .filter(|f| f.name.as_deref() == Some("size"))
        .count();
    let Some(big) = by_choice("Big") else {
        return missing("Big");
    };
    let d2 = fe::delete_field(0, big.annotation, rect(&big));
    let names = fe::field_names().unwrap_or_default();
    check(
        "delete: radio leaves its group; the group goes with its last button",
        d1.is_ok() && d2.is_ok() && left_in_group == 1 && !names.contains(&"size".to_string()),
        format!("{d1:?} {d2:?}; {left_in_group} left; names {names:?}"),
    );
    let saved = pdit_core::save_document().unwrap_or_default();
    let array = js_sys::Uint8Array::from(saved.as_slice());
    let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditFormEditPdf".into(), &array);
    pdit_core::close_document();
    let reopened = pdit_core::open_document(saved).is_ok();
    let mut names: Vec<_> = fields().into_iter().filter_map(|f| f.name).collect();
    names.sort();
    check(
        "survive save + reopen",
        reopened && names == ["agree", "country", "name"],
        format!("{names:?}"),
    );
    pdit_core::close_document();
    // A document that already has a form keeps its fields.
    if pdit_core::open_document(FORM.to_vec()).is_ok() {
        let before = fields().len();
        let add = fe::add_field(0, &NewField::Text, [72.0, 100.0, 250.0, 120.0], "notes");
        let names: Vec<_> = fields().into_iter().filter_map(|f| f.name).collect();
        check(
            "add to an existing form",
            add.is_ok() && names.len() == before + 1 && names.contains(&"full_name".to_string()),
            format!("{add:?}; {names:?}"),
        );
        pdit_core::close_document();
    }
}

/// Real form fields (D-036) on the synthetic AcroForm fixture: list them, fill a
/// text field, toggle a checkbox, choose a combo option, and read the values back.
fn form_session() {
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: form: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(FORM.to_vec()) {
        return check("open", false, error.to_string());
    }
    let value_of = |field: &str| {
        pdit_core::form_fields(0).ok().and_then(|fs| {
            fs.into_iter()
                .find(|f| f.name.as_deref() == Some(field))
                .and_then(|f| f.value)
        })
    };
    let annot_of = |field: &str| {
        pdit_core::form_fields(0).ok().and_then(|fs| {
            fs.into_iter()
                .find(|f| f.name.as_deref() == Some(field))
                .map(|f| f.annotation)
        })
    };
    let fields = pdit_core::form_fields(0);
    check(
        "lists the 4 fields",
        matches!(&fields, Ok(f) if f.len() == 4),
        format!(
            "{:?}",
            fields.as_ref().map(|f| f
                .iter()
                .map(|x| (x.kind, x.name.clone()))
                .collect::<Vec<_>>())
        ),
    );
    if let Some(annot) = annot_of("full_name") {
        let r = pdit_core::fill_text(0, annot, "Jordan Rivera");
        check(
            "fill a text field",
            r.is_ok() && value_of("full_name").as_deref() == Some("Jordan Rivera"),
            format!("{r:?} -> {:?}", value_of("full_name")),
        );
    }
    if let Some(annot) = annot_of("agree") {
        let before = pdit_core::form_fields(0).ok().and_then(|f| {
            f.into_iter()
                .find(|x| x.name.as_deref() == Some("agree"))
                .map(|x| x.checked)
        });
        let r = pdit_core::toggle_choice(0, annot);
        let after = pdit_core::form_fields(0).ok().and_then(|f| {
            f.into_iter()
                .find(|x| x.name.as_deref() == Some("agree"))
                .map(|x| x.checked)
        });
        check(
            "toggle a checkbox",
            r.is_ok() && before == Some(false) && after == Some(true),
            format!("{r:?}: {before:?} -> {after:?}"),
        );
    }
    if let Some(annot) = annot_of("country") {
        let r = pdit_core::select_option(0, annot, 1); // France
        check(
            "choose a combo option",
            r.is_ok(),
            format!("{r:?} -> {:?}", value_of("country")),
        );
    }
    pdit_core::close_document();
}

/// Text styles (D-027) on the rental fixture (standard Helvetica): read, restyle,
/// keep, read back, un-italic, plain edit keeps bold, Noto Sans choice.
fn style_session(font: &[u8]) {
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: style session: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    if let Err(error) = pdit_core::open_document(RENTAL.to_vec()) {
        return check("open", false, error.to_string());
    }
    let lines = pdit_core::text_lines(0).unwrap_or_default();
    let Some(line) = lines.iter().find(|l| l.text.contains("890")) else {
        return check("find line", false, format!("{} lines", lines.len()));
    };
    let (index, text) = (line.object_index, line.text.clone());
    let text_of = |index: usize| {
        pdit_core::text_lines(0)
            .ok()
            .and_then(|lines| lines.into_iter().find(|l| l.object_index == index))
            .map(|l| l.text)
            .unwrap_or_default()
    };
    let before = pdit_core::text_style(0, index);
    check(
        "read style",
        matches!(&before, Ok(s) if !s.bold && !s.italic && s.size > 4.0),
        format!("{before:?}"),
    );
    let Ok(before) = before else { return };
    let styled = TextStyle {
        size: before.size + 6.0,
        color: [211, 58, 44],
        bold: true,
        italic: true,
        ..before
    };
    let preview =
        pdit_core::preview_styled(0, index, &text, &styled, &pdit_core::Fonts::noto(font));
    check(
        "preview styled (own font)",
        matches!(&preview, Ok(p) if p.method == EditMethod::Native),
        format!("{preview:?}"),
    );
    pdit_core::keep_edit();
    let after = pdit_core::text_style(0, index);
    let close = |a: f32, b: f32| (a - b).abs() < 0.05;
    check(
        "keep and read back",
        matches!(&after, Ok(s) if s.bold && s.italic && close(s.size, styled.size) && s.color == styled.color),
        format!("{after:?}"),
    );
    let upright = TextStyle {
        italic: false,
        ..styled
    };
    let _ = pdit_core::preview_styled(0, index, &text, &upright, &pdit_core::Fonts::noto(font));
    pdit_core::keep_edit();
    let after = pdit_core::text_style(0, index);
    check(
        "italic off (no double slant)",
        matches!(&after, Ok(s) if !s.italic && s.bold),
        format!("{after:?}"),
    );
    let _ = pdit_core::preview_edit(
        0,
        index,
        "Monthly rent is 950 Euro cold.",
        &pdit_core::Fonts::noto(font),
    );
    pdit_core::keep_edit();
    let after = pdit_core::text_style(0, index);
    check(
        "plain edit keeps bold and size",
        matches!(&after, Ok(s) if s.bold && close(s.size, styled.size)),
        format!("{after:?}"),
    );
    // Underline: a pdit bar tied to its line (found again by shape).
    let underlined = TextStyle {
        underline: true,
        ..upright
    };
    let _ = pdit_core::preview_styled(
        0,
        index,
        "Monthly rent is 950 Euro cold.",
        &underlined,
        &pdit_core::Fonts::noto(font),
    );
    pdit_core::keep_edit();
    let after = pdit_core::text_style(0, index);
    check(
        "underline on",
        matches!(&after, Ok(s) if s.underline),
        format!("{after:?}"),
    );
    let _ = pdit_core::preview_edit(
        0,
        index,
        "Monthly rent is 1,050 Euro, cold.",
        &pdit_core::Fonts::noto(font),
    );
    pdit_core::keep_edit();
    let after = pdit_core::text_style(0, index);
    check(
        "underline follows a text edit (resized)",
        matches!(&after, Ok(s) if s.underline)
            && text_of(index) == "Monthly rent is 1,050 Euro, cold.",
        format!("{after:?}"),
    );
    let plain = TextStyle {
        underline: false,
        ..underlined
    };
    let _ = pdit_core::preview_styled(
        0,
        index,
        "Monthly rent is 1,050 Euro, cold.",
        &plain,
        &pdit_core::Fonts::noto(font),
    );
    let _ = pdit_core::discard_edit();
    let after = pdit_core::text_style(0, index);
    check(
        "discard keeps the underline",
        matches!(&after, Ok(s) if s.underline),
        format!("{after:?}"),
    );
    let _ = pdit_core::preview_styled(
        0,
        index,
        "Monthly rent is 1,050 Euro, cold.",
        &plain,
        &pdit_core::Fonts::noto(font),
    );
    pdit_core::keep_edit();
    let after = pdit_core::text_style(0, index);
    check(
        "underline off",
        matches!(&after, Ok(s) if !s.underline),
        format!("{after:?}"),
    );
    let _ = pdit_core::preview_styled(
        0,
        index,
        "Monthly rent is 950 Euro cold.",
        &underlined,
        &pdit_core::Fonts::noto(font),
    );
    pdit_core::keep_edit();
    let noto = TextStyle {
        font: FontChoice::NotoSans,
        ..upright
    };
    let preview = pdit_core::preview_styled(
        0,
        index,
        "Monthly rent is 950 Euro cold.",
        &noto,
        &pdit_core::Fonts::noto(font),
    );
    check(
        "Noto Sans choice",
        matches!(&preview, Ok(p) if p.method == EditMethod::FallbackFont),
        format!("{preview:?}"),
    );
    pdit_core::keep_edit();
    match pdit_core::save_document() {
        Ok(bytes) => {
            check("save", true, format!("{} bytes", bytes.len()));
            let array = js_sys::Uint8Array::from(bytes.as_slice());
            let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditStylePdf".into(), &array);
        }
        Err(error) => check("save", false, error.to_string()),
    }
    pdit_core::close_document();
}

/// The bundled look-alike fonts (D-028): each of the 20 files is served,
/// parses, and subsets to a small font for a sample text.
async fn bundled_fonts() {
    use crate::font_catalog::{Family, load};
    let mut failures = Vec::new();
    let mut sizes = Vec::new();
    for family in Family::ALL {
        for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
            let name = format!("{family:?} bold={bold} italic={italic}");
            match load(family, bold, italic).await {
                Ok(bytes) => match pdit_core::subset::subset_for_text(&bytes, "Rent 890 €") {
                    Ok(subset) if subset.len() < bytes.len() / 4 => {
                        sizes.push(format!(
                            "{family:?}{}{}: {}→{}",
                            if bold { "B" } else { "" },
                            if italic { "I" } else { "" },
                            bytes.len(),
                            subset.len()
                        ));
                    }
                    Ok(subset) => {
                        failures.push(format!("{name}: subset not smaller ({})", subset.len()))
                    }
                    Err(error) => failures.push(format!("{name}: {error}")),
                },
                Err(error) => failures.push(format!("{name}: {error}")),
            }
        }
    }
    log(&format!(
        "pdit self-check {}: bundled fonts: {} ok; {}; failures: {failures:?}",
        if failures.is_empty() { "PASS" } else { "FAIL" },
        sizes.len(),
        sizes.join(", ")
    ));
}

/// Font matching (D-028): names map to the right family, and text a subset
/// font can't show goes to the real look-alike face, not simulated styles.
async fn look_alike_session(noto: &[u8]) {
    use crate::font_catalog::{Family, family_for, load};
    let traits = |name: &str, serif: bool, fixed_pitch: bool| pdit_core::FontTraits {
        name: name.to_owned(),
        bold: false,
        italic: false,
        serif,
        fixed_pitch,
        symbolic: false,
    };
    let cases = [
        (traits("Arial-BoldMT", false, false), Some(Family::Sans)),
        (traits("Helvetica", false, false), Some(Family::Sans)),
        (
            traits("TimesNewRomanPSMT", true, false),
            Some(Family::Serif),
        ),
        (traits("CourierNewPSMT", false, true), Some(Family::Mono)),
        (traits("Calibri-Light", false, false), Some(Family::Carlito)),
        (traits("Cambria", true, false), Some(Family::Caladea)),
        (traits("Roboto-Bold", false, false), Some(Family::Roboto)),
        (
            traits("OpenSansRoman-Bold", false, false),
            Some(Family::OpenSans),
        ),
        (
            traits("Montserrat-Regular", false, false),
            Some(Family::Montserrat),
        ),
        (traits("Lato-Italic", false, false), Some(Family::Lato)),
        (traits("Plato", true, false), Some(Family::Serif)),
        (traits("Garamond", true, false), Some(Family::Serif)),
        (traits("Consolas", false, true), Some(Family::Mono)),
        (traits("NotoSans-Regular", false, false), None),
    ];
    let wrong: Vec<_> = cases
        .iter()
        .filter(|(t, want)| family_for(t) != *want)
        .map(|(t, _)| t.name.clone())
        .collect();
    log(&format!(
        "pdit self-check {}: look-alike names: wrong {wrong:?}",
        if wrong.is_empty() { "PASS" } else { "FAIL" }
    ));

    let Ok(serif_bold) = load(Family::Serif, true, false).await else {
        return log("pdit self-check FAIL: look-alike: could not load Liberation Serif Bold");
    };
    if let Err(error) = pdit_core::open_document(SUBSET.to_vec()) {
        return log(&format!("pdit self-check FAIL: look-alike: open: {error}"));
    }
    let fonts = pdit_core::Fonts {
        look_alike: Some(pdit_core::LookAlike {
            bytes: &serif_bold,
            bold: true,
            italic: false,
        }),
        noto_sans: noto,
    };
    let added = pdit_core::style_near(0, 300.0, 744.0).and_then(|near| {
        let style = pdit_core::TextStyle { bold: true, ..near };
        pdit_core::preview_add(0, 300.0, 744.0, "Paid in full", Some(&style), &fonts)
    });
    let ok = matches!(&added, Ok(a) if a.preview.method == pdit_core::EditMethod::LookAlike);
    pdit_core::keep_edit();
    let index = added.as_ref().map(|a| a.object_index).unwrap_or(usize::MAX);
    let read = pdit_core::text_style(0, index);
    let traits = pdit_core::font_traits(0, index);
    log(&format!(
        "pdit self-check {}: look-alike: new text in Liberation Serif Bold, reads bold from the face: {added:?} / {read:?} / {traits:?}",
        if ok && matches!(&read, Ok(s) if s.bold) {
            "PASS"
        } else {
            "FAIL"
        }
    ));
    // The menu's fonts: a pick goes in as that font, in place of the PDF's own, in its real bold face.
    use pdit_core::FontChoice as F;
    for (font, name) in [
        (F::LiberationSans, "LiberationSans"),
        (F::LiberationSerif, "LiberationSerif"),
        (F::LiberationMono, "LiberationMono"),
        (F::Carlito, "Carlito"),
        (F::Caladea, "Caladea"),
        (F::Roboto, "Roboto"),
        (F::OpenSans, "OpenSans"),
        (F::Montserrat, "Montserrat"),
        (F::Lato, "Lato"),
    ] {
        let Some(family) = crate::font_catalog::family_of(font) else {
            log(&format!(
                "pdit self-check FAIL: font menu: {name} has no family"
            ));
            continue;
        };
        let Ok(bytes) = load(family, true, false).await else {
            log(&format!(
                "pdit self-check FAIL: font menu: could not load {name}"
            ));
            continue;
        };
        let fonts = pdit_core::Fonts {
            look_alike: Some(pdit_core::LookAlike {
                bytes: &bytes,
                bold: true,
                italic: false,
            }),
            noto_sans: noto,
        };
        let added = pdit_core::style_near(0, 300.0, 600.0).and_then(|near| {
            let style = pdit_core::TextStyle {
                font,
                bold: true,
                ..near
            };
            pdit_core::preview_add(0, 300.0, 600.0, "Rent", Some(&style), &fonts)
        });
        pdit_core::keep_edit();
        let index = added.as_ref().map(|a| a.object_index).unwrap_or(usize::MAX);
        let traits = pdit_core::font_traits(0, index);
        let named = matches!(&traits, Ok(Some(t)) if t.name.contains(name) && t.bold);
        log(&format!(
            "pdit self-check {}: font menu: {name}: {traits:?}",
            if named { "PASS" } else { "FAIL" }
        ));
        let _ = pdit_core::page_ops::delete_image(0, index);
    }
    pdit_core::close_document();
}

/// Page tools (D-029) on the rental fixture: insert blank, duplicate, rotate,
/// extract, insert another PDF, delete with undo, and the last page kept.
fn page_session() {
    use pdit_core::page_ops as pages;
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: pages: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    let first_line = |page: u16| {
        pdit_core::text_lines(page)
            .ok()
            .and_then(|lines| lines.into_iter().next())
            .map(|l| l.text)
            .unwrap_or_default()
    };
    if let Err(error) = pdit_core::open_document(RENTAL.to_vec()) {
        return check("open", false, error.to_string());
    }
    let title = first_line(0);

    let blank = pages::insert_blank_page(0).and_then(|()| pages::page_sizes());
    check(
        "insert blank",
        matches!(&blank, Ok(s) if s.len() == 2 && s[1] == s[0])
            && pdit_core::text_lines(1)
                .map(|l| l.is_empty())
                .unwrap_or(false),
        format!("{blank:?}"),
    );
    let duplicated = pages::duplicate_page(0).and_then(|()| pages::page_sizes());
    check(
        "duplicate",
        matches!(&duplicated, Ok(s) if s.len() == 3) && first_line(1) == title,
        format!("{duplicated:?}, page 2 starts {:?}", first_line(1)),
    );
    let rotated = pages::rotate_page(0, true).and_then(|()| pages::page_sizes());
    check(
        "rotate clockwise",
        matches!(&rotated, Ok(s) if s[0].0 > s[0].1),
        format!("{rotated:?}"),
    );
    let _ = pages::rotate_page(0, false);
    let extracted = pages::extract_page(0);
    check(
        "extract",
        matches!(&extracted, Ok(b) if b.starts_with(b"%PDF") && b.len() > 500),
        format!("{:?} bytes", extracted.as_ref().map(|b| b.len())),
    );
    let inserted = pages::insert_pdf(SUBSET.to_vec(), 2);
    check(
        "insert another PDF",
        matches!(inserted, Ok(1))
            && pages::page_sizes().map(|s| s.len()).ok() == Some(4)
            && first_line(3).contains("Synthetic lease"),
        format!("{inserted:?}, page 4 starts {:?}", first_line(3)),
    );
    let undo = pages::snapshot();
    let deleted = pages::delete_page(1).and_then(|()| pages::page_sizes());
    let restored = undo.and_then(pages::restore);
    check(
        "delete, then undo",
        matches!(&deleted, Ok(s) if s.len() == 3) && matches!(&restored, Ok(s) if s.len() == 4),
        format!(
            "{:?} → {:?}",
            deleted.map(|s| s.len()),
            restored.map(|s| s.len())
        ),
    );
    for _ in 0..3 {
        let _ = pages::delete_page(0);
    }
    let last = pages::delete_page(0);
    check(
        "the last page stays",
        last.is_err() && pages::page_sizes().map(|s| s.len()).ok() == Some(1),
        format!("{last:?}"),
    );
    // move: a page keeps its content at its new index, both directions (P-031).
    if pdit_core::open_document(RENTAL.to_vec())
        .and_then(|_| pages::insert_pdf(SUBSET.to_vec(), 0))
        .is_ok()
    {
        let (a, b) = (first_line(0), first_line(1)); // subset, then rental
        let before = pdit_core::save_document().map(|b| b.len()).unwrap_or(0);
        let fwd = pages::move_page(0, 1);
        let after_fwd = (first_line(0), first_line(1));
        let after_move = pdit_core::save_document().map(|b| b.len()).unwrap_or(0);
        let back = pages::move_page(1, 0);
        let after_back = (first_line(0), first_line(1));
        check(
            "move a page and back",
            fwd.is_ok()
                && back.is_ok()
                && after_fwd == (b.clone(), a.clone())
                && after_back == (a.clone(), b.clone())
                && pages::page_sizes().map(|s| s.len()).ok() == Some(2),
            format!(
                "{after_fwd:?} then {after_back:?}; saved {before} → {after_move} bytes after one move"
            ),
        );
    }
    // add image: an image object embeds and the saved file grows (D-023).
    if pdit_core::open_document(RENTAL.to_vec()).is_ok() {
        let before = pdit_core::save_document().map(|b| b.len()).unwrap_or(0);
        let added = pages::add_image(0, IMAGE.to_vec(), 72.0, 720.0, 120.0);
        let after = pdit_core::save_document().map(|b| b.len()).unwrap_or(0);
        check(
            "add image",
            added.is_ok() && after > before,
            format!("saved {before} -> {after} bytes; {added:?}"),
        );
        // image select/edit (D-023a): find the image, rotate it (stays put via
        // re-centre), then delete it.
        let hit = pages::image_at(0, 132.0, 710.0).ok().flatten();
        check(
            "image_at finds the added image",
            matches!(&hit, Some(h) if h.bounds[0] < 132.0 && h.bounds[2] > 132.0),
            format!("{hit:?}"),
        );
        if let Some(h) = hit {
            let [l, b, r, t] = h.bounds;
            let (cx, cy) = ((l + r) / 2.0, (b + t) / 2.0);
            let rotated = pages::rotate_image(0, h.object_index, 90.0).and_then(|rb| {
                let (ncx, ncy) = ((rb[0] + rb[2]) / 2.0, (rb[1] + rb[3]) / 2.0);
                pages::move_image(0, h.object_index, cx - ncx, cy - ncy)
            });
            let centred = |bb: &[f32; 4]| {
                ((bb[0] + bb[2]) / 2.0 - cx).abs() < 1.0 && ((bb[1] + bb[3]) / 2.0 - cy).abs() < 1.0
            };
            check(
                "rotate image stays centred",
                matches!(&rotated, Ok(bb) if centred(bb)),
                format!("{rotated:?} vs centre ({cx:.0},{cy:.0})"),
            );
            // Fit to page: the (rotated) picture covers the whole page.
            let (w, h_pt) = pages::page_sizes()
                .ok()
                .and_then(|s| s.first().copied())
                .unwrap_or_default();
            let fitted = pages::fit_image_to_page(0, h.object_index);
            check(
                "fit image to page covers the page",
                matches!(&fitted, Ok([l, b, r, t]) if l.abs() < 0.5 && b.abs() < 0.5
                    && (r - w).abs() < 0.5 && (t - h_pt).abs() < 0.5),
                format!("{fitted:?} vs page {w}×{h_pt}"),
            );
            let before = pages::page_sizes().ok();
            let deleted = pages::delete_image(0, h.object_index);
            check(
                "delete image, then no image there",
                deleted.is_ok()
                    && pages::image_at(0, 132.0, 710.0)
                        .map(|h| h.is_none())
                        .unwrap_or(false)
                    && pages::page_sizes().ok() == before,
                format!("{deleted:?}"),
            );
        }
    }
    if let Ok(bytes) = pdit_core::open_document(RENTAL.to_vec())
        .and_then(|_| pages::insert_pdf(SUBSET.to_vec(), 0))
        .and_then(|_| pages::rotate_page(1, true))
        .and_then(|()| pdit_core::save_document())
    {
        let array = js_sys::Uint8Array::from(bytes.as_slice());
        let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditPagesPdf".into(), &array);
    }
    pdit_core::close_document();
}

/// Debug builds only: `window.__pditPages(op, a)` runs a page operation on
/// the open document, for reproducing page-tool problems from the console.
/// ops: open-rental, open-subset, count, snapshot, restore, rotate, blank,
/// dup, delete, extract, insert-rental, insert-subset.
fn expose_page_ops() {
    use pdit_core::page_ops as pages;
    use std::cell::RefCell;
    thread_local! {
        static SNAPSHOT: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
    }
    let f = wasm_bindgen::closure::Closure::<dyn Fn(String, f64) -> String>::new(
        |op: String, a: f64| {
            let i = a as u16;
            let result: Result<String, pdit_core::Error> = match op.as_str() {
                "open-rental" => {
                    pdit_core::open_document(RENTAL.to_vec()).map(|s| s.len().to_string())
                }
                "open-subset" => {
                    pdit_core::open_document(SUBSET.to_vec()).map(|s| s.len().to_string())
                }
                "count" => pages::page_sizes().map(|s| s.len().to_string()),
                "snapshot" => pages::snapshot().map(|b| {
                    let n = b.len();
                    SNAPSHOT.with_borrow_mut(|s| *s = Some(b));
                    n.to_string()
                }),
                "restore" => match SNAPSHOT.with_borrow(|s| s.clone()) {
                    Some(b) => pages::restore(b).map(|s| s.len().to_string()),
                    None => Ok("no snapshot".into()),
                },
                "rotate" => pages::rotate_page(i, true).map(|()| "ok".into()),
                "blank" => pages::insert_blank_page(i).map(|()| "ok".into()),
                "dup" => pages::duplicate_page(i).map(|()| "ok".into()),
                "delete" => pages::delete_page(i).map(|()| "ok".into()),
                "extract" => pages::extract_page(i).map(|b| b.len().to_string()),
                "insert-rental" => pages::insert_pdf(RENTAL.to_vec(), i).map(|n| n.to_string()),
                "insert-subset" => pages::insert_pdf(SUBSET.to_vec(), i).map(|n| n.to_string()),
                // Positions only (never the text), so a user's own PDF can be
                // debugged without reading it.
                "line-bounds" => pdit_core::text_lines(i).map(|lines| {
                    let bounds: Vec<String> = lines
                        .iter()
                        .map(|l| {
                            let [a, b, c, d] = l.bounds;
                            format!("[{a:.1},{b:.1},{c:.1},{d:.1}]")
                        })
                        .collect();
                    format!("[{}]", bounds.join(","))
                }),
                other => Ok(format!("unknown op {other}")),
            };
            match result {
                Ok(v) => v,
                Err(e) => format!("error: {e}"),
            }
        },
    );
    let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditPages".into(), f.as_ref());
    f.forget();
}

/// The saved file's name (D-020).
fn save_names() {
    let cases = [
        ("lease.pdf", "lease-edited.pdf"),
        ("Lease.PDF", "Lease-edited.pdf"),
        ("notes", "notes-edited.pdf"),
        (".pdf", "document-edited.pdf"),
        ("مستند.pdf", "مستند-edited.pdf"),
    ];
    let wrong: Vec<_> = cases
        .iter()
        .map(|(from, to)| (crate::save::edited_name(from), *to))
        .filter(|(got, want)| got != want)
        .collect();
    log(&format!(
        "pdit self-check {}: save names: {wrong:?}",
        if wrong.is_empty() { "PASS" } else { "FAIL" }
    ));
}

/// Preview → discard → preview → keep → unsupported, then add text, on the
/// subset-font fixture.
fn edit_session(font: &[u8]) {
    let check = |name: &str, ok: bool, detail: String| {
        log(&format!(
            "pdit self-check {}: edit session: {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ))
    };
    let text_of = |index: usize| {
        pdit_core::text_lines(0)
            .ok()
            .and_then(|lines| lines.into_iter().find(|l| l.object_index == index))
            .map(|l| l.text)
            .unwrap_or_default()
    };
    if let Err(error) = pdit_core::open_document(SUBSET.to_vec()) {
        return check("open", false, error.to_string());
    }
    let lines = pdit_core::text_lines(0).unwrap_or_default();
    let Some(rent) = lines.iter().find(|l| l.text.contains("890")) else {
        return check(
            "find line",
            false,
            format!("{} lines, none with 890", lines.len()),
        );
    };
    let index = rent.object_index;
    let original = rent.text.clone();
    check(
        "find line",
        true,
        format!("{} lines, object {index}", lines.len()),
    );

    let preview = pdit_core::preview_edit(
        0,
        index,
        "Monthly rent: 750 Euro",
        &pdit_core::Fonts::noto(font),
    );
    check(
        "preview with fallback",
        matches!(&preview, Ok(p) if p.method == EditMethod::FallbackFont && p.text == "Monthly rent: 750 Euro"),
        format!("{preview:?}"),
    );
    let discarded = pdit_core::discard_edit();
    let after = text_of(index);
    check(
        "discard restores",
        discarded.is_ok()
            && after == original
            && pdit_core::text_lines(0).map(|l| l.len()).ok() == Some(lines.len()),
        format!("{after:?}"),
    );

    let preview = pdit_core::preview_edit(
        0,
        index,
        "Monthly rent: 980 Euro",
        &pdit_core::Fonts::noto(font),
    );
    check(
        "preview native",
        matches!(&preview, Ok(p) if p.method == EditMethod::Native),
        format!("{preview:?}"),
    );
    pdit_core::keep_edit();
    check(
        "keep",
        text_of(index) == "Monthly rent: 980 Euro",
        text_of(index),
    );

    let bad = pdit_core::preview_edit(
        0,
        index,
        "Monthly rent: ۷۵۰ Euro",
        &pdit_core::Fonts::noto(font),
    );
    check(
        "unsupported characters leave the page unchanged",
        matches!(bad, Err(Error::UnsupportedCharacters { .. }))
            && text_of(index) == "Monthly rent: 980 Euro",
        text_of(index),
    );

    // Add text (D-026): next to the rent line, in its style when possible.
    let count = pdit_core::text_lines(0).map(|l| l.len()).unwrap_or(0);
    let (x, y) = (300.0, 744.0);
    let added =
        pdit_core::preview_add(0, x, y, "Paid in full", None, &pdit_core::Fonts::noto(font));
    check(
        "add text preview",
        matches!(&added, Ok(a) if a.preview.text == "Paid in full" && a.preview.bounds[0] >= x - 0.5),
        format!("{added:?}"),
    );
    let discarded = pdit_core::discard_edit();
    check(
        "add text discard removes it",
        discarded.is_ok() && pdit_core::text_lines(0).map(|l| l.len()).ok() == Some(count),
        format!(
            "{} lines",
            pdit_core::text_lines(0).map(|l| l.len()).unwrap_or(0)
        ),
    );
    let added =
        pdit_core::preview_add(0, x, y, "Paid in full", None, &pdit_core::Fonts::noto(font));
    pdit_core::keep_edit();
    let index = added.as_ref().map(|a| a.object_index).unwrap_or(usize::MAX);
    check(
        "add text keep",
        text_of(index) == "Paid in full",
        text_of(index),
    );
    let bad = pdit_core::preview_add(0, x, 700.0, "۷۵۰", None, &pdit_core::Fonts::noto(font));
    check(
        "add text unsupported adds nothing",
        matches!(bad, Err(Error::UnsupportedCharacters { .. }))
            && pdit_core::text_lines(0).map(|l| l.len()).ok() == Some(count + 1),
        format!("{bad:?}"),
    );

    match pdit_core::save_document() {
        Ok(bytes) => {
            check("save", true, format!("{} bytes", bytes.len()));
            // Exposed for external verification of the saved file (debug builds only).
            let array = js_sys::Uint8Array::from(bytes.as_slice());
            let _ = js_sys::Reflect::set(&js_sys::global(), &"__pditSelfCheckPdf".into(), &array);
        }
        Err(error) => check("save", false, error.to_string()),
    }
    pdit_core::close_document();
}

/// The desktop app can read scans (Tesseract is bundled on macOS only).
async fn ocr_available() -> bool {
    crate::ai_ui::desktop::invoke("ocr_available", &js_sys::Object::new())
        .await
        .ok()
        .and_then(|v| v.as_bool())
        == Some(true)
}

async fn fetch_bytes(url: &str) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let response: web_sys::Response = JsFuture::from(window.fetch_with_str(url))
        .await?
        .dyn_into()?;
    let buffer = JsFuture::from(response.array_buffer()?).await?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}
