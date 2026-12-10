//! Copy and paste of what pdit added (D-089): a picture or signature, a shape, a text box.
//!
//! Copy keeps a one-page PDF holding only the copied objects (made from a reloaded copy of the open document, like
//! [`crate::page_ops::extract_page`]). Paste adds that page at the end, moves its objects onto the target page — the
//! objects themselves, so pdit's tags stay and they can be picked, moved and recoloured like the original — and
//! deletes the extra page. It works the same into another document opened after the copy.
//!
//! PDFium's own copy (`copy_to_page`) wraps objects in a form XObject, which pdit would no longer recognise; moving
//! objects between pages of one document is supported (pdfium-render's `move_to_page` does the same calls).

use crate::page_ops::{insert_pdf, page_sizes, snapshot};
use crate::render::with_open;
use crate::{Error, pdfium, reserve_for_pdfium_copy};
use pdfium_render::prelude::*;
use std::cell::RefCell;

/// What to copy from a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Copied {
    /// One page object (a picture or a shape) by its index.
    Object(usize),
    /// Every line of text box `number`.
    TextBox(i32),
}

thread_local! {
    /// The copied objects as a one-page PDF.
    static CLIP: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// Whether something has been copied.
pub fn has_copy() -> bool {
    CLIP.with_borrow(Option::is_some)
}

/// Copies `what` from `page`; returns its bounds [left, bottom, right, top]. The open document is not changed.
pub fn copy(page: u16, what: Copied) -> Result<[f32; 4], Error> {
    let copy = snapshot()?;
    reserve_for_pdfium_copy(copy.len());
    let document = pdfium().load_pdf_from_byte_vec(copy, None)?;
    let count = document.pages().len();
    if i32::from(page) >= count {
        return Err(Error::Pdfium("no such page".into()));
    }
    for other in (0..count).rev() {
        if other != i32::from(page) {
            document.pages().get(other)?.delete()?;
        }
    }
    let pdf_page = document.pages().get(0)?;
    let bindings = pdfium().bindings();
    let handle = pdf_page.page_handle();
    let mut bounds: Option<[f32; 4]> = None;
    // SAFETY: the handles come from this loaded page; removed objects are destroyed, kept ones only read.
    unsafe {
        for i in (0..bindings.FPDFPage_CountObjects(handle)).rev() {
            let object = bindings.FPDFPage_GetObject(handle, i);
            let keep = match what {
                Copied::Object(index) => i as usize == index,
                Copied::TextBox(number) => crate::marks::text_box(bindings, object) == Some(number),
            };
            if keep {
                let (mut l, mut b, mut r, mut t) = (0.0, 0.0, 0.0, 0.0);
                bindings.FPDFPageObj_GetBounds(object, &mut l, &mut b, &mut r, &mut t);
                bounds = Some(bounds.map_or([l, b, r, t], |u| union(u, [l, b, r, t])));
            } else if bindings.is_true(bindings.FPDFPage_RemoveObject(handle, object)) {
                bindings.FPDFPageObj_Destroy(object);
            }
        }
        // Links, comments and form fields stay with their own page.
        for i in (0..bindings.FPDFPage_GetAnnotCount(handle)).rev() {
            bindings.FPDFPage_RemoveAnnot(handle, i);
        }
        if !bindings.is_true(bindings.FPDFPage_GenerateContent(handle)) {
            return Err(Error::Pdfium("could not write the copy".into()));
        }
    }
    let bounds = bounds.ok_or_else(|| Error::Pdfium("nothing to copy there".into()))?;
    drop(pdf_page);
    let bytes = document.save_to_bytes()?;
    drop(document);
    CLIP.with_borrow_mut(|clip| *clip = Some(bytes));
    Ok(bounds)
}

/// Pastes the copy onto `page`, moved by (`dx`, `dy`) points from where it was copied; returns its bounds there.
/// A pasted text box gets the page's next box number, so it stays a box of its own. One Undo step.
// ponytail: the copy keeps its PDF coordinates, so on a page with another origin or rotation it lands where those
// coordinates are; the caller's move covers the usual case (same-sized, unrotated pages).
pub fn paste(page: u16, dx: f32, dy: f32) -> Result<[f32; 4], Error> {
    let pdf = CLIP
        .with_borrow(Clone::clone)
        .ok_or_else(|| Error::Pdfium("nothing copied".into()))?;
    let last = u16::try_from(page_sizes()?.len().saturating_sub(1)).unwrap_or(u16::MAX);
    let pdf = on_top(pdf, content_streams(page)?)?;
    // Starts the Undo step (crate::history) and adds the copy's page at the end.
    insert_pdf(pdf, last)?;
    with_open(|document| {
        let pages = document.pages();
        let extra = pages.len() - 1;
        let source = pages.get(extra)?;
        let target = pages.get(page.into())?;
        let bindings = pdfium().bindings();
        let (from, to) = (source.page_handle(), target.page_handle());
        let mut bounds: Option<[f32; 4]> = None;
        // SAFETY: both pages are loaded pages of this document; each object is taken off one and put on the other.
        unsafe {
            let number = crate::edit_open::next_text_box(bindings, to);
            while bindings.FPDFPage_CountObjects(from) > 0 {
                let object = bindings.FPDFPage_GetObject(from, 0);
                if !bindings.is_true(bindings.FPDFPage_RemoveObject(from, object)) {
                    return Err(Error::Pdfium("could not take the copy off its page".into()));
                }
                bindings.FPDFPage_InsertObject(to, object);
                bindings.FPDFPageObj_Transform(object, 1.0, 0.0, 0.0, 1.0, dx.into(), dy.into());
                if crate::marks::text_box(bindings, object).is_some() {
                    crate::marks::set_box_number(bindings, document.handle(), object, number);
                }
                let (mut l, mut b, mut r, mut t) = (0.0, 0.0, 0.0, 0.0);
                bindings.FPDFPageObj_GetBounds(object, &mut l, &mut b, &mut r, &mut t);
                bounds = Some(bounds.map_or([l, b, r, t], |u| union(u, [l, b, r, t])));
            }
            if !bindings.is_true(bindings.FPDFPage_GenerateContent(to)) {
                return Err(Error::Pdfium("could not write the page".into()));
            }
        }
        drop((source, target));
        document.pages().get(extra)?.delete()?;
        bounds.ok_or_else(|| Error::Pdfium("the copy was empty".into()))
    })
}

/// How many content streams page `page` of the open document has.
fn content_streams(page: u16) -> Result<usize, Error> {
    let document = lopdf::Document::load_mem(&snapshot()?).map_err(lopdf_error)?;
    let id = *document
        .get_pages()
        .get(&(u32::from(page) + 1))
        .ok_or_else(|| Error::Pdfium("no such page".into()))?;
    Ok(document.get_page_contents(id).len())
}

/// The copy's page with its objects in content stream `index`, after that many empty ones. A moved page object keeps
/// the stream number it was read from, and PDFium writes it into the target page's stream of that number (behind
/// what later streams draw) or, when the page has no such stream, into a new one at the end: on top, where a paste
/// belongs. With `index` = the target page's stream count it is the next new stream, so the number stays right.
fn on_top(pdf: Vec<u8>, index: usize) -> Result<Vec<u8>, Error> {
    use lopdf::{Dictionary, Object, Stream};
    if index == 0 {
        return Ok(pdf);
    }
    let mut document = lopdf::Document::load_mem(&pdf).map_err(lopdf_error)?;
    let id = *document
        .get_pages()
        .values()
        .next()
        .ok_or_else(|| Error::Pdfium("the copy has no page".into()))?;
    let content = document.get_page_content(id);
    let mut list: Vec<Object> = (0..index)
        .map(|_| Object::Reference(document.add_object(Stream::new(Dictionary::new(), Vec::new()))))
        .collect();
    list.push(Object::Reference(
        document.add_object(Stream::new(Dictionary::new(), content)),
    ));
    document
        .get_dictionary_mut(id)
        .map_err(lopdf_error)?
        .set("Contents", Object::Array(list));
    let mut out = Vec::new();
    document
        .save_to(&mut out)
        .map_err(|e| Error::Pdfium(format!("could not prepare the copy: {e}")))?;
    Ok(out)
}

fn lopdf_error(error: lopdf::Error) -> Error {
    Error::Pdfium(format!("could not prepare the copy: {error}"))
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}
