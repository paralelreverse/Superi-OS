//! android.graphics.pdf: documents that apps write (PdfDocument). Every page is one picture, three points of it for a point of the paper: it looks and prints
//! like what the app has drawn, but nobody can mark or search the text in it. Files of others cannot be shown: there is no reader (PdfRenderer).
use super::graphics::cv;
use crate::gfx::canvas::*;
use crate::gfx::geom::{IRect, Matrix, Rect};
use crate::gfx::paint::Fmt;
use crate::vm::*;
use std::fmt::Write;

const FINE: i32 = 3;
/// Rows that are painted at once
const BAND: i32 = 128;
struct Page { w: i32, h: i32, at: (i32, i32), /* how large the part is that is drawn on */ size: (i32, i32), ops: Vec<Op> }
#[derive(Default)]
struct Doc { done: Vec<Page>, /* the canvas that belongs to Java, and what page it is */ now: Option<(i64, Page)> }
fn doc(h: i64) -> &'static mut Doc { unsafe { &mut *(h as usize as *mut Doc) } }

/// The page as a compressed picture of 8 bits for each of three colours
fn picture(p: &Page) -> (i32, i32, Vec<u8>) {
    use miniz_oxide::deflate::{core::{create_comp_flags_from_zip_params, CompressorOxide}, stream::deflate};
    use miniz_oxide::{MZFlush, MZStatus};
    let (w, h) = (p.w * FINE, p.h * FINE);
    let (mut z, mut out, mut buf) = (CompressorOxide::new(create_comp_flags_from_zip_params(6, 15, 0)), vec![], vec![0u8; 64 << 10]);
    let mut px = vec![0u8; (w * BAND * 4) as usize];
    let mut rows = Vec::with_capacity((w * BAND * 3) as usize);
    let mut top = 0;
    while top < h {
        let n = BAND.min(h - top);
        px.fill(255);
        let mut r = Ren::new(Target { p: px.as_mut_ptr(), w, h: n, stride: w as usize * 4, fmt: Fmt::Rgba }, IRect::new(0, 0, w, n));
        r.op(&Op::Concat(Box::new(Matrix::translate(0., -top as f32).mul(&Matrix::scale(FINE as f32, FINE as f32)).mul(&Matrix::translate(p.at.0 as f32, p.at.1 as f32)))));
        r.op(&Op::ClipRect(Rect::new(0., 0., p.size.0 as f32, p.size.1 as f32), 1));
        r.play(&p.ops);
        drop(r);
        rows.clear();
        for q in px[..(w * n * 4) as usize].chunks_exact(4) { rows.extend_from_slice(&q[..3]); }
        top += n;
        let (mut i, end) = (&rows[..], top >= h);
        loop {
            let s = deflate(&mut z, i, &mut buf, if end { MZFlush::Finish } else { MZFlush::None });
            out.extend_from_slice(&buf[..s.bytes_written]);
            i = &i[s.bytes_consumed..];
            if if end { s.status != Ok(MZStatus::Ok) } else { i.is_empty() && s.bytes_written < buf.len() } { break; }
        }
    }
    (w, h, out)
}
fn write(pages: &[Page]) -> Vec<u8> {
    let mut o = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut at = vec![];
    let mut obj = |o: &mut Vec<u8>, head: String, data: Option<&[u8]>| {
        at.push(o.len());
        let n = at.len();
        match data { None => o.extend(format!("{n} 0 obj\n{head}\nendobj\n").bytes()), Some(d) => { o.extend(format!("{n} 0 obj\n<<{head}/Length {}>>\nstream\n", d.len()).bytes()); o.extend_from_slice(d); o.extend_from_slice(b"\nendstream\nendobj\n"); } }
    };
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + i * 3)).collect();
    obj(&mut o, "<</Type/Catalog/Pages 2 0 R>>".into(), None);
    obj(&mut o, format!("<</Type/Pages/Kids[{}]/Count {}>>", kids.trim_end(), pages.len()), None);
    for (i, p) in pages.iter().enumerate() {
        let n = 3 + i * 3;
        obj(&mut o, format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {} {}]/Contents {} 0 R/Resources<</XObject<</I {} 0 R>>>>>>", p.w, p.h, n + 1, n + 2), None);
        obj(&mut o, String::new(), Some(format!("q {} 0 0 {} 0 0 cm /I Do Q", p.w, p.h).as_bytes()));
        let (w, h, d) = picture(p);
        obj(&mut o, format!("/Type/XObject/Subtype/Image/Width {w}/Height {h}/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/FlateDecode"), Some(&d));
    }
    let x = o.len();
    let mut s = format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1);
    for a in &at { let _ = write!(s, "{a:010} 00000 n \n"); }
    let _ = write!(s, "trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{x}\n%%EOF\n", at.len() + 1);
    o.extend(s.bytes());
    o
}

pub fn register(n: &mut Nats) {
    n.class("Landroid/graphics/pdf/PdfDocument;");
    n.n("nativeCreateDocument", |_, _| Ok(crate::handle(Doc::default())));
    n.n("nativeClose", |_, a| { unsafe { drop(Box::from_raw(a.j(1) as usize as *mut Doc)); } Ok(0) });
    n.n("nativeStartPage", |_, a| {
        // document, width, height, then the part of the page that is drawn on
        let (l, t, r, b) = (a.i(4), a.i(5), a.i(6), a.i(7));
        let c = crate::handle(super::graphics::Cv::recorder((r - l).max(0), (b - t).max(0)));
        doc(a.j(0)).now = Some((c as i64, Page { w: a.i(2).max(1), h: a.i(3).max(1), at: (l, t), size: (r - l, b - t), ops: vec![] }));
        Ok(c)
    });
    n.n("nativeFinishPage", |_, a| {
        let d = doc(a.j(1));
        if let Some((c, mut p)) = d.now.take() { p.ops = cv(c).rec.replace(vec![]).unwrap_or_default(); d.done.push(p); }
        Ok(0)
    });
    n.n("nativeWriteTo", |vm, a| { let d = write(&doc(a.j(1)).done); super::pict::pour(vm, a.r(3), d)?; Ok(0) });
    n.class("Landroid/graphics/pdf/PdfRenderer;");
    n.n("nativeCreate", |_, _| Err(Trap::New("Ljava/io/IOException;", "file not in PDF format or corrupted: there is nobody here who can read it".into())));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::paint::Paint;
    use std::rc::Rc;
    /// TINYDROID_PDF=<file>: leaves it there, for a reader that is not ours
    #[test]
    fn two_pages() {
        let red = Rc::new(Paint { color: 0xffff_0000, ..Default::default() });
        let page = |w, h| Page { w, h, at: (10, 10), size: (w - 20, h - 20), ops: vec![Op::Rect(Rect::new(0., 0., 50., 5000.), red.clone())] };
        let d = write(&[page(200, 300), page(595, 842)]);
        assert!(d.starts_with(b"%PDF-1.4") && d.ends_with(b"%%EOF\n"));
        if let Ok(f) = std::env::var("TINYDROID_PDF") { std::fs::write(f, &d).unwrap(); }
    }
}
