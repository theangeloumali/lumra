//! Drawing: Direct2D in software mode onto a 32-bit bitmap, shown with a layered window.
//! No Direct3D device is created, which keeps the memory of this process small.
use std::{
    arch::x86_64::*,
    cell::RefCell,
    marker::PhantomData,
    path::PathBuf,
    sync::atomic::{AtomicI32, Ordering},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::*,
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

pub struct Gfx {
    pub d2d: ID2D1Factory,
    pub dw: IDWriteFactory,
    face: RefCell<Face>,
}

/// The font of all text. `own` is set for the one that comes with the program, which Windows does not know.
struct Face {
    name: HSTRING,
    own: Option<(IDWriteFactory6, IDWriteFontCollection2)>,
}

const PLAIN: &str = "Segoe UI Variable Text"; // part of Windows 11

/// Where Inter is, for a program that has it somewhere else.
pub static ORIGIN: [AtomicI32; 2] = [const { AtomicI32::new(0) }; 2];
pub static FONT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Inter next to the program, or in the source folder for test builds.
fn font_file() -> Option<PathBuf> {
    if let Some(p) = FONT.get() {
        return Some(p.clone());
    }
    if cfg!(test) {
        return Some(std::path::Path::new(file!()).with_file_name("../assets/Inter.ttf")); // also when lumra-signin tests this file
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [dir.join("Inter.ttf"), dir.join("../../assets/Inter.ttf")].into_iter().find(|p| p.is_file())
}

impl Gfx {
    pub fn new() -> Result<Self> {
        unsafe {
            Ok(Self {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                dw: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                face: RefCell::new(Face { name: PLAIN.into(), own: None }),
            })
        }
    }

    /// Chooses the font for everything drawn from now on: Inter, or any installed font. One that is not there gives Windows' own.
    pub fn use_font(&self, name: &str) {
        let name = name.trim();
        let own = if name.eq_ignore_ascii_case("Inter") { self.inter().ok() } else { None };
        let known = own.is_some() || self.installed(name).unwrap_or(false);
        let name = if own.is_some() { "Inter" } else if known { name } else { PLAIN };
        *self.face.borrow_mut() = Face { name: name.into(), own };
    }

    fn installed(&self, name: &str) -> Result<bool> {
        unsafe {
            let (mut all, mut at, mut found) = (None, 0, BOOL(0));
            self.dw.GetSystemFontCollection(&mut all, false)?;
            all.ok_or(E_FAIL)?.FindFamilyName(&HSTRING::from(name), &mut at, &mut found)?;
            Ok(found.as_bool())
        }
    }

    /// Inter is one file with all weights. It is only opened, not installed.
    fn inter(&self) -> Result<(IDWriteFactory6, IDWriteFontCollection2)> {
        let path = HSTRING::from(font_file().ok_or(E_FAIL)?.as_os_str());
        unsafe {
            let dw: IDWriteFactory6 = self.dw.cast()?;
            let set = dw.CreateFontSetBuilder()?;
            set.AddFontFile(&path)?;
            let all = dw.CreateFontCollectionFromFontSet(&set.CreateFontSet()?, DWRITE_FONT_FAMILY_MODEL_TYPOGRAPHIC)?;
            Ok((dw, all))
        }
    }

    pub fn font(&self, size: f32, weight: i32) -> Result<IDWriteTextFormat> {
        let face = self.face.borrow();
        if let Some((dw, all)) = &face.own {
            let axis = |tag, value| DWRITE_FONT_AXIS_VALUE { axisTag: tag, value };
            // Large text gets the tighter shapes made for it.
            let axes = [axis(DWRITE_FONT_AXIS_TAG_WEIGHT, weight as f32), axis(DWRITE_FONT_AXIS_TAG_OPTICAL_SIZE, size.clamp(14.0, 32.0))];
            return unsafe { dw.CreateTextFormat(&face.name, all, &axes, size, w!("en-us"))?.cast() };
        }
        unsafe {
            self.dw.CreateTextFormat(
                &face.name,
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )
        }
    }

    /// The same, but text that does not fit ends in dots.
    pub fn font_cut(&self, size: f32, weight: i32) -> Result<IDWriteTextFormat> {
        let f = self.font(size, weight)?;
        unsafe {
            let dots = self.dw.CreateEllipsisTrimmingSign(&f)?;
            f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &dots)?;
        }
        Ok(f)
    }
}

pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

pub fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: l, top: t, right: r, bottom: b }
}

/// A pixel buffer tied to one layered window.
pub struct Surface {
    pub hwnd: HWND,
    pub w: i32,
    pub h: i32,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    rt: ID2D1DCRenderTarget,
}

impl Surface {
    pub fn new(gfx: &Gfx, hwnd: HWND, w: i32, h: i32) -> Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(dc, bmp.into());
            let rt = gfx.d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            })?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Ok(Self { hwnd, w, h, dc, bmp, old, bits: bits as *mut u32, rt })
        }
    }

    pub fn draw(&self, f: impl FnOnce(&ID2D1RenderTarget) -> Result<()>) -> Result<()> {
        unsafe {
            self.rt.BindDC(self.dc, &RECT { left: 0, top: 0, right: self.w, bottom: self.h })?;
            let rt: ID2D1RenderTarget = self.rt.cast()?;
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
            let r = f(&rt);
            rt.EndDraw(None, None)?;
            r
        }
    }

    /// Shows only this part anew, at the place where the window already is, after the canvas was used to change it.
    pub fn patch(&self, part: RECT) -> Result<()> {
        unsafe {
            UpdateLayeredWindowIndirect(
                self.hwnd,
                &UPDATELAYEREDWINDOWINFO {
                    cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                    psize: &SIZE { cx: self.w, cy: self.h },
                    hdcSrc: self.dc,
                    pptSrc: &POINT::default(),
                    pblend: &BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() },
                    dwFlags: ULW_ALPHA,
                    prcDirty: &part,
                    ..Default::default()
                },
            )
            .ok()
        }
    }

    #[cfg(test)]
    #[allow(dead_code)] // the sign-in page, which shares this file, looks at them
    pub fn pixels(&self) -> &[u32] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, (self.w * self.h) as usize)
        }
    }

    /// The same pixels for copying finished pictures, which is much faster than drawing shapes.
    pub fn canvas(&self) -> Canvas<'_> {
        unsafe {
            let _ = GdiFlush();
        }
        Canvas { bits: self.bits, w: self.w, h: self.h, clip: RECT { left: 0, top: 0, right: self.w, bottom: self.h }, _of: PhantomData }
    }

    pub fn present(&self, x: i32, y: i32, alpha: u8) -> Result<()> {
        let (x, y) = (x + ORIGIN[0].load(Ordering::Relaxed), y + ORIGIN[1].load(Ordering::Relaxed));
        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: self.w, cy: self.h }),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    SourceConstantAlpha: alpha,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                    ..Default::default()
                }),
                ULW_ALPHA,
            )
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// A finished picture with one clear pixel around it, so its edges stay soft at any size and position.
pub struct Sprite {
    w: usize,
    h: usize,
    px: Vec<u32>,
}

impl Sprite {
    pub fn width(&self) -> f32 {
        (self.w - 2) as f32
    }
    pub fn height(&self) -> f32 {
        (self.h - 2) as f32
    }
    /// All pixels, with the clear ones around the picture.
    pub fn pixels(&self) -> &[u32] {
        &self.px
    }
    /// How much each pixel is covered, with the clear border.
    pub fn cover(&self) -> (i32, i32, Vec<u8>) {
        (self.w as i32, self.h as i32, self.px.iter().map(|p| (p >> 24) as u8).collect())
    }
}

impl Gfx {
    /// Draws a picture once. After that it only has to be copied.
    pub fn sprite(&self, w: i32, h: i32, f: impl FnOnce(&ID2D1RenderTarget) -> Result<()>) -> Result<Sprite> {
        let s = Surface::new(self, HWND::default(), w + 2, h + 2)?;
        s.draw(|rt| unsafe {
            rt.SetTransform(&windows_numerics::Matrix3x2::translation(1.0, 1.0));
            rt.PushAxisAlignedClip(&rect(0.0, 0.0, w as f32, h as f32), D2D1_ANTIALIAS_MODE_ALIASED);
            let r = f(rt);
            rt.PopAxisAlignedClip();
            r
        })?;
        let c = s.canvas();
        let px = unsafe { std::slice::from_raw_parts(c.bits, (s.w * s.h) as usize) }.to_vec();
        Ok(Sprite { w: s.w as usize, h: s.h as usize, px })
    }
}

/// A colour as one pixel, multiplied by its opacity as Windows expects.
pub fn pixel(c: D2D1_COLOR_F) -> u32 {
    let v = |x: f32| (x * c.a * 255.0).round() as u32;
    ((c.a * 255.0).round() as u32) << 24 | v(c.r) << 16 | v(c.g) << 8 | v(c.b)
}

pub struct Canvas<'a> {
    bits: *mut u32,
    w: i32,
    h: i32,
    clip: RECT,
    _of: PhantomData<&'a Surface>,
}

/// Puts `src` (one pixel in the low half, 16 bits per colour) over `*out`.
#[inline(always)]
unsafe fn over(out: *mut u32, src: __m128i) {
    unsafe {
        let zero = _mm_setzero_si128();
        let a = _mm_extract_epi16::<3>(src);
        let keep = _mm_set1_epi16((256 - (a + (a >> 7))) as i16);
        let old = _mm_unpacklo_epi8(_mm_cvtsi32_si128(*out as i32), zero);
        let sum = _mm_add_epi16(src, _mm_srli_epi16::<8>(_mm_add_epi16(_mm_mullo_epi16(old, keep), _mm_set1_epi16(128))));
        *out = _mm_cvtsi128_si32(_mm_packus_epi16(sum, zero)) as u32;
    }
}

impl Canvas<'_> {
    pub fn all(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }

    pub fn only(mut self, r: RECT) -> Self {
        self.clip = RECT { left: r.left.clamp(0, self.w), top: r.top.clamp(0, self.h), right: r.right.clamp(0, self.w), bottom: r.bottom.clamp(0, self.h) };
        self
    }

    pub fn clear(&self) {
        self.set(0, 0, self.w, self.h, 0);
    }

    /// Copies rows of `w` finished pixels to a place that lies inside.
    pub fn paste(&self, px: &[u32], w: i32, x: i32, y: i32) {
        for (row, line) in px.chunks_exact(w as usize).enumerate() {
            let y = y + row as i32;
            if x >= 0 && x + w <= self.w && y >= 0 && y < self.h {
                unsafe { std::ptr::copy_nonoverlapping(line.as_ptr(), self.bits.add((y * self.w + x) as usize), w as usize) }
            }
        }
    }

    /// Replaces a rectangle of whole pixels.
    pub fn set(&self, l: i32, t: i32, r: i32, b: i32, c: u32) {
        let (l, r) = (l.clamp(self.clip.left, self.clip.right), r.clamp(self.clip.left, self.clip.right));
        for y in t.max(self.clip.top)..b.min(self.clip.bottom) {
            unsafe { std::slice::from_raw_parts_mut(self.bits.add((y * self.w + l) as usize), (r - l).max(0) as usize) }.fill(c);
        }
    }

    /// An upright bar with round ends in one colour, on black. For the few pixels of a small one this takes far less time
    /// than to start Direct2D.
    pub fn bar(&self, l: f32, t: f32, r: f32, b: f32, c: [f32; 3]) {
        let (n, x) = ((r - l) / 2.0, (l + r) / 2.0);
        for py in (t.floor() as i32).max(0)..(b.ceil() as i32).min(self.h) {
            for px in (l.floor() as i32).max(0)..(r.ceil() as i32).min(self.w) {
                let (dx, y) = (px as f32 + 0.5 - x, py as f32 + 0.5);
                let a = (n + 0.5 - dx.hypot(y - y.clamp(t + n, (b - n).max(t + n)))).clamp(0.0, 1.0);
                self.set(px, py, px + 1, py + 1, pixel(rgba(c[0] * a, c[1] * a, c[2] * a, 1.0)));
            }
        }
    }

    /// Puts a see-through colour over a rectangle of whole pixels.
    pub fn fill(&self, l: i32, t: i32, r: i32, b: i32, c: u32) {
        for y in t.max(self.clip.top)..b.min(self.clip.bottom) {
            for x in l.max(self.clip.left)..r.min(self.clip.right) {
                unsafe { over(self.bits.add((y * self.w + x) as usize), _mm_unpacklo_epi8(_mm_cvtsi32_si128(c as i32), _mm_setzero_si128())) };
            }
        }
    }

    /// Copies a picture, scaled to this size. Positions may lie between pixels, so slow movement stays smooth.
    pub fn put(&self, s: &Sprite, x: f32, y: f32, w: f32, h: f32) {
        let (k, q) = (s.width() / w, s.height() / h);
        self.stretch(s, x, y, w, h, |d| d * k, |d| d * q);
    }

    /// Like `put`, but `column` decides which column of the picture is shown at each distance from the left edge, and `line`
    /// which line at each distance from the top.
    pub fn stretch(&self, s: &Sprite, x: f32, y: f32, w: f32, h: f32, column: impl Fn(f32) -> f32, line: impl Fn(f32) -> f32) {
        let c = self.clip;
        let span = |from: f32, len: f32, min: i32, max: i32| ((from - 1.0).floor() as i32).clamp(min, max)..((from + len + 1.0).ceil() as i32).clamp(min, max);
        // The spot in the picture, counted with its clear border, as a whole pixel and a rest of up to 128.
        let spot = |v: f32, n: usize| {
            let v = (v + 0.5).clamp(0.0, (n - 1) as f32);
            let i = (v as usize).min(n - 2);
            (i, ((v - i as f32) * 128.0) as i16)
        };
        let cols: Vec<(usize, i16)> = span(x, w, c.left, c.right).map(|c| spot(column(c as f32 + 0.5 - x), s.w)).collect();
        if cols.is_empty() {
            return;
        }
        let left = span(x, w, c.left, c.right).start;
        for row in span(y, h, c.top, c.bottom) {
            let (j, fy) = spot(line(row as f32 + 0.5 - y), s.h);
            unsafe {
                let zero = _mm_setzero_si128();
                let (up, down) = (s.px.as_ptr().add(j * s.w), s.px.as_ptr().add((j + 1) * s.w));
                let mut out = self.bits.add((row * self.w + left) as usize);
                let fy = _mm_set1_epi16(fy);
                let mix = |a: __m128i, b: __m128i, f: __m128i| _mm_add_epi16(a, _mm_srai_epi16::<7>(_mm_mullo_epi16(_mm_sub_epi16(b, a), f)));
                for &(i, fx) in &cols {
                    let (a, b) = (_mm_loadl_epi64(up.add(i) as *const _), _mm_loadl_epi64(down.add(i) as *const _));
                    if _mm_cvtsi128_si64(_mm_or_si128(a, b)) != 0 {
                        let v = mix(_mm_unpacklo_epi8(a, zero), _mm_unpacklo_epi8(b, zero), fy);
                        over(out, mix(v, _mm_unpackhi_epi64(v, v), _mm_set1_epi16(fx)));
                    }
                    out = out.add(1);
                }
            }
        }
    }
}

pub fn brush(rt: &ID2D1RenderTarget, c: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&c, None) }
}

pub fn register(class: PCWSTR, proc: WNDPROC) -> Result<HINSTANCE> {
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: proc,
            hInstance: hi,
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            style: CS_DBLCLKS,
            ..Default::default()
        });
        Ok(hi)
    }
}

impl Gfx {
    /// Windows' own symbol font (battery, network, search and so on).
    pub fn icon_font(&self, size: f32) -> Result<IDWriteTextFormat> {
        unsafe {
            self.dw.CreateTextFormat(
                w!("Segoe Fluent Icons"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// One line of text, centred vertically in `r`.
pub fn text(rt: &ID2D1RenderTarget, f: &IDWriteTextFormat, s: &str, r: D2D_RECT_F, b: &ID2D1SolidColorBrush, a: Align) {
    if s.is_empty() {
        return;
    }
    let t: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = f.SetTextAlignment(match a {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        });
        rt.DrawText(&t, f, &r, b, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
    }
}

/// Several lines of text from the top of `r`, `line` apart. What does not fit ends in dots.
pub fn paragraph(rt: &ID2D1RenderTarget, f: &IDWriteTextFormat, s: &str, r: D2D_RECT_F, line: f32, b: &ID2D1SolidColorBrush) {
    let t: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, line * 0.8);
        rt.DrawText(&t, f, &r, b, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
    }
}

pub fn line_count(g: &Gfx, f: &IDWriteTextFormat, s: &str, width: f32) -> u32 {
    let t: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = g.dw.CreateTextLayout(&t, f, width, 1000.0).and_then(|l| l.GetMetrics(&mut m));
        m.lineCount
    }
}

pub fn text_width(g: &Gfx, f: &IDWriteTextFormat, s: &str) -> Result<f32> {
    let t: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        let l = g.dw.CreateTextLayout(&t, f, 4000.0, 200.0)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        l.GetMetrics(&mut m)?;
        Ok(m.widthIncludingTrailingWhitespace)
    }
}

/// The edge that makes a panel read as a piece of glass, as macOS 27 draws it: a bright line where light falls on the
/// top and leaves at the bottom, a dark line at the sides, and a faint darkening just inside.
pub fn panel_edge(rt: &ID2D1RenderTarget, w: f32, h: f32, r: f32, light: bool) -> Result<()> {
    let (side, inside, shine) = if light { (0.26, 0.030, 1.0) } else { (0.60, 0.09, 0.72) };
    // The light bends around the corners, so the change happens within the corner and not over the whole height.
    let bend = (r / h).clamp(0.05, 0.5);
    let down = |v: [f32; 3]| [(0.0, v[0]), (bend, v[1]), (1.0 - bend, v[1]), (1.0, v[2])];
    unsafe {
        for (i, a) in [(2.5, 1.0), (3.5, 0.6), (4.5, 0.3)] {
            rt.DrawRoundedRectangle(&inset(w, h, r, i), &brush(rt, rgba(0.0, 0.0, 0.0, inside * a))?, 1.0, None);
        }
        let dark: Vec<_> = down([side * 0.45, side, side * 0.60]).iter().map(|s| D2D1_GRADIENT_STOP { position: s.0, color: rgba(0.0, 0.0, 0.0, s.1) }).collect();
        rt.DrawRoundedRectangle(&inset(w, h, r, 0.5), &gradient(rt, &dark, (0.0, 0.0), (0.0, h))?, 1.0, None);
        rt.DrawRoundedRectangle(&inset(w, h, r, 1.5), &whites(rt, &down([0.88 * shine, 0.20 * shine, 0.74 * shine]), (0.0, 0.0), (0.0, h))?, 1.0, None);
    }
    Ok(())
}

/// The search window of macOS 27: black at the top, clear glass at the bottom, with a line of light along the lower edge.
/// `end` is how dark the bottom still is.
pub fn night_glass(rt: &ID2D1RenderTarget, w: f32, h: f32, r: f32, end: f32) -> Result<()> {
    let black = |p: f32, a: f32| D2D1_GRADIENT_STOP { position: p, color: rgba(0.0, 0.0, 0.0, a) };
    let mid = 0.96 - (0.96 - end) * 0.35;
    unsafe {
        let b = gradient(rt, &[black(0.0, 1.0), black(0.18, 0.96), black(0.55, mid), black(1.0, end)], (0.0, 0.0), (0.0, h))?;
        rt.FillRoundedRectangle(&inset(w, h, r, 0.0), &b);
        rt.DrawRoundedRectangle(&inset(w, h, r, 0.5), &whites(rt, &[(0.0, 0.10), (0.5, 0.20), (1.0, 0.62)], (0.0, 0.0), (0.0, h))?, 1.0, None);
    }
    Ok(())
}

fn inset(w: f32, h: f32, r: f32, i: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: rect(i, i, w - i, h - i), radiusX: (r - i).max(0.0), radiusY: (r - i).max(0.0) }
}

/// White that changes its strength along a line. The stops are (position, strength).
pub fn whites(rt: &ID2D1RenderTarget, s: &[(f32, f32)], from: (f32, f32), to: (f32, f32)) -> Result<ID2D1LinearGradientBrush> {
    let s: Vec<_> = s.iter().map(|s| D2D1_GRADIENT_STOP { position: s.0, color: rgba(1.0, 1.0, 1.0, s.1) }).collect();
    gradient(rt, &s, from, to)
}

pub fn gradient(rt: &ID2D1RenderTarget, s: &[D2D1_GRADIENT_STOP], from: (f32, f32), to: (f32, f32)) -> Result<ID2D1LinearGradientBrush> {
    let at = |p: (f32, f32)| windows_numerics::Vector2 { X: p.0, Y: p.1 };
    unsafe {
        let stops = rt.CreateGradientStopCollection(s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: at(from), endPoint: at(to) }, None, &stops)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(n: i32, c: D2D1_COLOR_F) -> (Gfx, Sprite) {
        let g = Gfx::new().unwrap();
        let s = g.sprite(n, n, |rt| unsafe { Ok(rt.FillRectangle(&rect(0.0, 0.0, n as f32, n as f32), &brush(rt, c)?)) }).unwrap();
        (g, s)
    }

    #[test]
    fn inter_comes_with_the_program() {
        let g = Gfx::new().unwrap();
        let width = |size, weight| text_width(&g, &g.font(size, weight).unwrap(), "Notification Center 0123").unwrap();
        let windows = width(16.0, 400);
        g.use_font("inter");
        assert!(g.face.borrow().own.is_some());
        let (thin, half, bold) = (width(16.0, 400), width(16.0, 550), width(16.0, 700));
        assert!(thin != windows && thin < half && half < bold, "{windows} {thin} {half} {bold}"); // every weight, not only the named ones
        assert!(width(32.0, 400) < thin * 2.0 * 0.99, "{} {thin}", width(32.0, 400)); // large text is set tighter
        for (name, want) in [("Consolas", "Consolas"), ("No Such Font", PLAIN), ("", PLAIN)] {
            g.use_font(name);
            assert_eq!(g.face.borrow().name.to_string(), want);
            width(16.0, 400);
        }
    }

    #[test]
    fn copies_scales_and_blends() {
        let (g, red) = solid(8, rgba(1.0, 0.0, 0.0, 1.0));
        let to = Surface::new(&g, HWND::default(), 40, 40).unwrap();
        let c = to.canvas();
        c.clear();
        let at = |x: usize, y: usize| unsafe { *c.bits.add(y * 40 + x) };
        c.put(&red, 10.0, 10.0, 16.0, 16.0);
        assert_eq!((at(18, 18), at(11, 18), at(24, 18)), (0xffff0000, 0xffff0000, 0xffff0000)); // twice the size, with a soft edge
        assert_eq!((at(8, 18), at(27, 18), at(18, 8)), (0, 0, 0)); // nothing outside
        c.clear();
        c.put(&red, 10.5, 10.0, 8.0, 8.0);
        assert!((120..=135).contains(&(at(10, 14) >> 24)), "half a pixel is half covered, got {:x}", at(10, 14));
        c.fill(0, 0, 40, 40, pixel(rgba(0.0, 0.0, 1.0, 0.5)));
        assert_eq!(at(14, 14) >> 24, 0xff); // still solid
        assert!((at(14, 14) & 0xff).abs_diff(128) <= 1 && (at(14, 14) >> 16 & 0xff).abs_diff(127) <= 1);
        c.put(&red, -20.0, 35.0, 30.0, 30.0); // partly outside must not crash
    }
}
