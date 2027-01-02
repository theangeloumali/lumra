use crate::{
    app::app,
    apps,
    cfg::{self, Cfg},
    center::ease,
    dates, deeds, explorer,
    files::known,
    genie,
    gfx::*,
    glass::Compose,
    menu::{At, Item, Menu},
    own, pics::Pic,
    reader,
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
    thread::JoinHandle,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Dwm::{DWMWA_CLOAKED, DwmFlush, DwmGetWindowAttribute},
            Gdi::*,
            Imaging::*,
        },
        Media::Audio::*,
        Storage::Xps::*,
        System::{Com::STREAM_SEEK_SET, DataExchange::*, Ole::*, SystemInformation::GetLocalTime},
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, SHCreateMemStream},
            WindowsAndMessaging::*,
        },
    },
    core::*,
};

pub const WORD: &str = "shot";
pub const SHORTCUTS: [(i32, &str, &str, &str); 3] =
    [(5, "shots.screen_hotkey", "alt+shift+3", "screen"), (6, "shots.area_hotkey", "alt+shift+4", "area"), (7, "shots.window_hotkey", "alt+shift+5", "window")];

const PICKER: PCWSTR = w!("lumra shot");
const SMALL: PCWSTR = w!("lumra shot picture");
const SAVED: u32 = WM_APP + 31;
const MOVE: usize = 1;
const LEAVE: usize = 2;
const SLIDES: f32 = 0.32;
const LARGEST: (f32, f32) = (220.0, 150.0);
const SHADOW: f32 = 16.0;
const MARGIN: f32 = 18.0;
const LEAST: i32 = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Screen,
    Area,
    Window,
}

impl Kind {
    fn of(word: &str) -> Option<Self> {
        Some(match word {
            "screen" => Kind::Screen,
            "area" => Kind::Area,
            "window" => Kind::Window,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Chosen {
    Place(RECT),
    Window(HWND),
}

fn wide_of(r: &RECT) -> i32 {
    r.right - r.left
}
fn high_of(r: &RECT) -> i32 {
    r.bottom - r.top
}
fn both(a: &RECT, b: &RECT) -> Option<RECT> {
    let r = RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) };
    (wide_of(&r) > 0 && high_of(&r) > 0).then_some(r)
}
fn around(a: &RECT, b: &RECT) -> RECT {
    RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}
fn between(a: POINT, b: POINT) -> RECT {
    RECT { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x) + 1, bottom: a.y.max(b.y) + 1 }
}
fn holds(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

#[derive(Clone)]
struct Shot {
    at: RECT,
    px: Vec<u32>,
}

fn copied(at: RECT, draw: impl FnOnce(HDC) -> bool) -> Result<Shot> {
    let (w, h) = (wide_of(&at), high_of(&at));
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let made = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let Ok(bmp) = made else {
            let _ = DeleteDC(dc);
            return Err(E_OUTOFMEMORY.into());
        };
        let old = SelectObject(dc, bmp.into());
        let ok = draw(dc);
        let _ = GdiFlush();
        let px = std::slice::from_raw_parts(bits as *const u32, w as usize * h as usize).iter().map(|p| p | 0xff00_0000).collect();
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        if ok { Ok(Shot { at, px }) } else { Err(E_FAIL.into()) }
    }
}

fn covered(h: HWND, r: &RECT) -> bool {
    crate::lens::above(h, r).into_iter().map(|o| HWND(o as *mut _)).any(|o| unsafe {
        let mut hidden = 0u32;
        let _ = DwmGetWindowAttribute(o, DWMWA_CLOAKED, &mut hidden as *mut _ as *mut _, 4);
        o != h && hidden == 0 && GetWindowLongW(o, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 == 0
    })
}

impl Shot {
    fn of_everything() -> Result<Self> {
        let n = |i| unsafe { GetSystemMetrics(i) };
        let (x, y) = (n(SM_XVIRTUALSCREEN), n(SM_YVIRTUALSCREEN));
        let at = RECT { left: x, top: y, right: x + n(SM_CXVIRTUALSCREEN), bottom: y + n(SM_CYVIRTUALSCREEN) };
        copied(at, |dc| unsafe {
            let screen = GetDC(None);
            let ok = BitBlt(dc, 0, 0, wide_of(&at), high_of(&at), Some(screen), x, y, SRCCOPY).is_ok();
            ReleaseDC(None, screen);
            ok
        })
    }

    fn part(&self, r: &RECT) -> Option<Self> {
        let at = both(&self.at, r)?;
        let wide = wide_of(&self.at) as usize;
        let (x, y) = ((at.left - self.at.left) as usize, (at.top - self.at.top) as usize);
        let px = (y..y + high_of(&at) as usize).flat_map(|l| &self.px[l * wide + x..][..wide_of(&at) as usize]).copied().collect();
        Some(Self { at, px })
    }

    fn of_window(h: HWND, all: &Self) -> Option<Self> {
        let seen = genie::frame(h)?;
        let scale = unsafe { GetDpiForWindow(h) } as f32 / 96.0;
        let mut whole = RECT::default();
        unsafe { GetWindowRect(h, &mut whole) }.ok()?;
        let mine = own::of(h).is_some();
        let real = unsafe { GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(h)) } == DPI_AWARENESS_PER_MONITOR_AWARE || scale == app().scale;
        let drawn = (real && (!mine || covered(h, &seen))).then(|| copied(whole, |dc| unsafe { PrintWindow(h, dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)) }.as_bool()).ok()?.part(&seen)).flatten();
        let drawn = drawn.filter(|s| s.px.iter().any(|p| p & 0xff_ffff != 0));
        let wide = wide_of(&seen) as usize;
        let alone = drawn.is_some();
        let mut s = drawn.or_else(|| all.part(&seen))?;
        if mine && s.at == seen {
            let n = s.px.len();
            [0, wide - 1, n - wide, n - 1].into_iter().for_each(|i| s.px[i] = 0);
            genie::round(&mut s.px, wide, own::CORNER * scale);
        } else if alone {
            genie::round(&mut s.px, wide, 8.0 * scale);
        }
        Some(s)
    }

    fn size(&self) -> (u32, u32) {
        (wide_of(&self.at) as u32, high_of(&self.at) as u32)
    }

    fn clear(&self) -> bool {
        self.px.iter().any(|p| p >> 24 < 255)
    }

    fn smaller(&self, most: (i32, i32)) -> Pic {
        let (w, h) = (wide_of(&self.at) as usize, high_of(&self.at) as usize);
        let k = (most.0 as f32 / w as f32).min(most.1 as f32 / h as f32).min(1.0);
        let (nw, nh) = (((w as f32 * k) as usize).max(1), ((h as f32 * k) as usize).max(1));
        let mut px = Vec::with_capacity(nw * nh);
        for y in 0..nh {
            let lines = y * h / nh..((y + 1) * h / nh).max(y * h / nh + 1);
            for x in 0..nw {
                let columns = x * w / nw..((x + 1) * w / nw).max(x * w / nw + 1);
                let mut sum = [0u32; 4];
                for l in lines.clone() {
                    for p in &self.px[l * w + columns.start..l * w + columns.end] {
                        p.to_le_bytes().iter().zip(&mut sum).for_each(|(v, s)| *s += *v as u32);
                    }
                }
                let n = (lines.len() * columns.len()) as u32;
                px.push(u32::from_le_bytes(sum.map(|s| (s / n) as u8)));
            }
        }
        Pic::new(nw as u32, nh as u32, px)
    }

    fn encoded(&self, jpeg: bool) -> Result<Vec<u8>> {
        let (w, h) = self.size();
        let alpha = self.clear() && !jpeg;
        let bytes: Vec<u8> = if alpha { self.px.iter().flat_map(|p| p.to_le_bytes()).collect() } else { self.px.iter().flat_map(|p| on_white(*p)).collect() };
        let (from, step) = if alpha { (GUID_WICPixelFormat32bppPBGRA, 4) } else { (GUID_WICPixelFormat24bppBGR, 3) };
        unsafe {
            let f = reader::wic()?;
            let to = SHCreateMemStream(None).ok_or(E_OUTOFMEMORY)?;
            let e = f.CreateEncoder(if jpeg { &GUID_ContainerFormatJpeg } else { &GUID_ContainerFormatPng }, std::ptr::null())?;
            e.Initialize(&to, WICBitmapEncoderNoCache)?;
            let mut one = None;
            e.CreateNewFrame(&mut one, std::ptr::null_mut())?;
            let one = one.ok_or(E_FAIL)?;
            one.Initialize(None)?;
            one.SetSize(w, h)?;
            let mut format = if alpha { GUID_WICPixelFormat32bppBGRA } else { from };
            one.SetPixelFormat(&mut format)?;
            let b = f.CreateBitmapFromMemory(w, h, &from, w * step, &bytes)?;
            one.WriteSource(&WICConvertBitmapSource(&format, &b)?, std::ptr::null())?;
            one.Commit()?;
            e.Commit()?;
            let mut end = 0;
            to.Seek(0, windows::Win32::System::Com::STREAM_SEEK_END, Some(&mut end))?;
            to.Seek(0, STREAM_SEEK_SET, None)?;
            let mut out = vec![0u8; end as usize];
            to.Read(out.as_mut_ptr().cast(), out.len() as u32, None).ok()?;
            Ok(out)
        }
    }

    fn dib(&self) -> Vec<u8> {
        let (w, h) = self.size();
        let line = (w as usize * 3).next_multiple_of(4);
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: h as i32, biPlanes: 1, biBitCount: 24, biSizeImage: (line * h as usize) as u32, ..Default::default() };
        let mut out = unsafe { std::slice::from_raw_parts((&raw const head).cast::<u8>(), size_of::<BITMAPINFOHEADER>()) }.to_vec();
        out.reserve(line * h as usize);
        for l in self.px.chunks_exact(w as usize).rev() {
            out.extend(l.iter().flat_map(|p| on_white(*p)));
            out.resize(out.len() + line - w as usize * 3, 0);
        }
        out
    }
}

fn on_white(p: u32) -> [u8; 3] {
    let [b, g, r, a] = p.to_le_bytes();
    [b, g, r].map(|c| c.saturating_add(255 - a))
}

#[derive(Clone, PartialEq, Debug)]
struct Wish {
    dir: PathBuf,
    jpeg: bool,
    copy: bool,
    sound: bool,
    stays: f32,
}

impl Wish {
    fn of(c: &Cfg) -> Self {
        let place = c.s("shots.folder", "pictures");
        let dir = match place.as_str() {
            "desktop" => known(&FOLDERID_Desktop),
            "documents" => known(&FOLDERID_Documents),
            "downloads" => known(&FOLDERID_Downloads),
            p if Path::new(p).is_absolute() => Some(p.into()),
            _ => known(&FOLDERID_Pictures).map(|p| p.join("Screenshots")),
        };
        Self {
            dir: dir.unwrap_or_default(),
            jpeg: c.s("shots.format", "png") == "jpg",
            copy: c.b("shots.clipboard", true),
            sound: c.b("shots.sound", true),
            stays: c.n("shots.stays", 5.0, 0.0, 60.0),
        }
    }
}

fn file_name(t: &SYSTEMTIME) -> String {
    format!("Screenshot {} at {:02}.{:02}.{:02}", dates::name(t, "yyyy-MM-dd"), t.wHour, t.wMinute, t.wSecond)
}

fn keep(dir: &Path, name: &str, end: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    for n in 1.. {
        let p = dir.join(if n == 1 { format!("{name}.{end}") } else { format!("{name} ({n}).{end}") });
        match fs::File::create_new(&p) {
            Ok(mut f) => return f.write_all(bytes).map(|()| p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

fn copy(owner: HWND, png: &[u8], dib: &[u8]) {
    if deeds::only_told("Copy the screenshot") {
        return;
    }
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        for (format, bytes) in [(RegisterClipboardFormatW(w!("PNG")), png), (CF_DIB.0 as u32, dib)] {
            if let Ok(h) = deeds::global(bytes) {
                if SetClipboardData(format, Some(HANDLE(h.0))).is_err() {
                    let _ = GlobalFree(Some(h));
                }
            }
        }
        let _ = CloseClipboard();
    }
}

fn shutter() -> Vec<u8> {
    const RATE: u32 = 22_050;
    let mut seed = 0x2545_f491u32;
    let samples: Vec<i16> = (0..RATE / 7)
        .map(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let t = i as f32 / RATE as f32;
            let hit = |at: f32, fades: f32| if t < at { 0.0 } else { (-(t - at) * fades).exp() };
            let loud = 0.22 * hit(0.0, 160.0) + 0.16 * hit(0.065, 110.0);
            (loud * (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * i16::MAX as f32) as i16
        })
        .collect();
    let long = samples.len() as u32 * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + long).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1u16, 1].into_iter().flat_map(u16::to_le_bytes));
    out.extend([RATE, RATE * 2].into_iter().flat_map(u32::to_le_bytes));
    out.extend([2u16, 16].into_iter().flat_map(u16::to_le_bytes));
    out.extend(b"data");
    out.extend(long.to_le_bytes());
    out.extend(samples.into_iter().flat_map(i16::to_le_bytes));
    out
}

fn save(shot: &Shot, wish: &Wish, owner: HWND) -> std::result::Result<PathBuf, String> {
    let bytes = shot.encoded(wish.jpeg).map_err(|e| e.message())?;
    let file = keep(&wish.dir, &file_name(&unsafe { GetLocalTime() }), if wish.jpeg { "jpg" } else { "png" }, &bytes).map_err(|e| e.to_string());
    if wish.copy {
        let png = if wish.jpeg { shot.encoded(false).map_err(|e| e.message())? } else { bytes };
        copy(owner, &png, &shot.dib());
    }
    if wish.sound && !deeds::only_told("Play the sound") {
        let sound = shutter();
        let _ = unsafe { PlaySoundW(PCWSTR(sound.as_ptr().cast()), None, SND_MEMORY | SND_NODEFAULT | SND_SYNC) };
    }
    file
}

struct Aim {
    kind: Kind,
    from: Option<POINT>,
    now: POINT,
    lit: Option<RECT>,
    over: Option<HWND>,
}

impl Aim {
    fn wanted(&self, windows: &[(HWND, RECT)], screen: &RECT) -> (Option<RECT>, Option<HWND>) {
        match (self.kind, self.from) {
            (Kind::Window, _) => match windows.iter().find(|w| holds(&w.1, self.now)) {
                Some((h, r)) => (both(r, screen), Some(*h)),
                None => (Some(*screen), None),
            },
            (_, Some(a)) => (Some(between(a, self.now)), None),
            _ => (None, None),
        }
    }

    fn chosen(&self) -> Option<Chosen> {
        match (self.kind, self.over, self.lit) {
            (Kind::Window, Some(h), _) => Some(Chosen::Window(h)),
            (Kind::Window, None, Some(r)) => Some(Chosen::Place(r)),
            (_, _, Some(r)) if wide_of(&r) >= LEAST && high_of(&r) >= LEAST => Some(Chosen::Place(r)),
            _ => None,
        }
    }
}

struct Picker {
    surf: Surface,
    note: Surface,
    whole: Shot,
    dim: Vec<u32>,
    windows: Vec<(HWND, RECT)>,
    aim: RefCell<Aim>,
    done: Cell<Option<Chosen>>,
}

fn screen_at(p: POINT) -> MONITORINFO {
    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut m) };
    m
}

fn mouse() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

fn paint_lit(px: &mut [u32], whole: &Shot, dim: &[u32], part: &RECT, lit: Option<&RECT>) {
    let wide = wide_of(&whole.at) as usize;
    let x = |v: i32| (v - whole.at.left) as usize;
    for y in part.top..part.bottom {
        let at = (y - whole.at.top) as usize * wide;
        px[at + x(part.left)..at + x(part.right)].copy_from_slice(&dim[at + x(part.left)..at + x(part.right)]);
        let Some(r) = lit.and_then(|r| both(r, part)).filter(|r| y >= r.top && y < r.bottom) else { continue };
        px[at + x(r.left)..at + x(r.right)].copy_from_slice(&whole.px[at + x(r.left)..at + x(r.right)]);
    }
}

impl Picker {
    fn new(kind: Kind, whole: Shot) -> Result<Rc<Self>> {
        let a = app();
        let hwnd = create(PICKER, true)?;
        let note = create_on(w!("lumra shot size"), false, Some(hwnd))?;
        let (w, h) = (wide_of(&whole.at), high_of(&whole.at));
        let surf = Surface::new(&a.gfx, hwnd, w, h)?;
        let note = Surface::new(&a.gfx, note, (110.0 * a.scale) as i32, (26.0 * a.scale) as i32)?;
        let dim = whole.px.iter().map(|p| 0xff00_0000 | (p >> 1 & 0x7f_7f7f) + (p >> 3 & 0x1f_1f1f)).collect();
        let windows = apps::windows().into_iter().filter_map(|h| Some((h, genie::frame(h)?))).collect();
        let aim = Aim { kind, from: None, now: mouse(), lit: None, over: None };
        let me = Rc::new(Self { surf, note, whole, dim, windows, aim: aim.into(), done: Default::default() });
        attach(hwnd, me.clone());
        Ok(me)
    }

    fn light(&self, all: bool) {
        let (old, new, kind) = {
            let mut a = self.aim.borrow_mut();
            let (lit, over) = a.wanted(&self.windows, &screen_at(a.now).rcMonitor);
            a.over = over;
            (std::mem::replace(&mut a.lit, lit), lit, a.kind)
        };
        let part = match (old, new) {
            _ if all => Some(self.whole.at),
            (a, b) if a == b => None,
            (Some(a), Some(b)) => Some(around(&a, &b)),
            (a, b) => a.or(b),
        };
        let Some(part) = part.and_then(|p| both(&p, &self.whole.at)) else { return };
        {
            let mut c = self.surf.canvas();
            paint_lit(c.all(), &self.whole, &self.dim, &part, new.as_ref());
        }
        let (x, y) = (self.whole.at.left, self.whole.at.top);
        let _ = if all { self.surf.present(x, y, 255) } else { self.surf.patch(RECT { left: part.left - x, top: part.top - y, right: part.right - x, bottom: part.bottom - y }) };
        self.say(new.filter(|_| kind == Kind::Area));
    }

    fn say(&self, lit: Option<RECT>) {
        let (a, h) = (app(), self.note.hwnd);
        let Some(r) = lit else {
            let _ = unsafe { ShowWindow(h, SW_HIDE) };
            return;
        };
        let s = a.scale;
        let drawn = self.note.draw(|rt| unsafe {
            let all = rect(0.0, 0.0, self.note.w as f32, self.note.h as f32);
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: all, radiusX: 7.0 * s, radiusY: 7.0 * s }, &brush(rt, rgba(0.0, 0.0, 0.0, 0.72))?);
            text(rt, &a.gfx.font_cut(12.0 * s, 500)?, &format!("{} × {}", wide_of(&r), high_of(&r)), all, &brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?, Align::Center);
            Ok(())
        });
        let (now, m, gap) = (self.aim.borrow().now, screen_at(self.aim.borrow().now).rcMonitor, (14.0 * s) as i32);
        let x = if now.x + gap + self.note.w > m.right { now.x - gap - self.note.w } else { now.x + gap };
        let y = if now.y + gap + self.note.h > m.bottom { now.y - gap - self.note.h } else { now.y + gap };
        let _ = drawn.and_then(|()| self.note.present(x, y, 255));
        let _ = unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
    }

    fn end(&self, c: Option<Chosen>) {
        self.done.set(c);
        unsafe {
            let _ = ReleaseCapture();
            PostQuitMessage(0);
        }
    }

    fn describe(&self) -> String {
        let a = self.aim.borrow();
        format!("picker kind={:?} lit={:?} window={:?} windows={}\n", a.kind, a.lit.map(|r| (r.left, r.top, r.right, r.bottom)), a.over.map(|h| h.0 as isize), self.windows.len())
    }

    fn ask(self: &Rc<Self>) -> Option<Chosen> {
        self.light(true);
        unsafe {
            let h = self.surf.hwnd;
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);
        }
        turn();
        destroy(self.note.hwnd);
        destroy(self.surf.hwnd);
        self.done.get()
    }
}

fn turn() {
    let mut m = MSG::default();
    unsafe {
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

fn tell(text: String) {
    let _ = fs::write(cfg::dir().join("shot.txt"), text);
}

impl Win for Picker {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let at = |l: LPARAM| POINT { x: lo(l) + self.whole.at.left, y: hi(l) + self.whole.at.top };
        match m {
            WM_SETCURSOR => unsafe {
                let cross = self.aim.borrow().kind == Kind::Area;
                SetCursor(LoadCursorW(None, if cross { IDC_CROSS } else { IDC_HAND }).ok());
            },
            WM_MOUSEMOVE => {
                self.aim.borrow_mut().now = at(l);
                self.light(false);
            }
            WM_LBUTTONDOWN => {
                {
                    let mut a = self.aim.borrow_mut();
                    (a.now, a.from) = (at(l), (a.kind == Kind::Area).then(|| at(l)));
                }
                unsafe { SetCapture(h) };
                self.light(false);
            }
            WM_LBUTTONUP => {
                self.aim.borrow_mut().now = at(l);
                self.light(false);
                let chosen = self.aim.borrow().chosen();
                if chosen.is_some() {
                    self.end(chosen);
                } else {
                    self.aim.borrow_mut().from = None;
                    self.light(false);
                    let _ = unsafe { ReleaseCapture() };
                }
            }
            WM_KEYDOWN if w.0 == VK_SPACE.0 as usize => {
                {
                    let mut a = self.aim.borrow_mut();
                    a.kind = if a.kind == Kind::Area { Kind::Window } else { Kind::Area };
                    a.from = None;
                }
                self.light(false);
            }
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => self.end(None),
            WM_RBUTTONUP | WM_CLOSE | WM_DISPLAYCHANGE => self.end(None),
            crate::COMMAND => tell(self.describe()),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

struct Small {
    surf: Surface,
    picture: Pic,
    rest: (i32, i32),
    file: RefCell<Option<PathBuf>>,
    stays: f32,
    since: Cell<Instant>,
    leaving: Cell<bool>,
    inside: Cell<bool>,
    press: Cell<Option<(i32, i32)>>,
}

fn slid(t: f32, leaving: bool) -> f32 {
    let t = (t / SLIDES).clamp(0.0, 1.0);
    if leaving { ease(t) } else { 1.0 - ease(t) }
}

fn draw_small(rt: &ID2D1RenderTarget, p: &Pic, s: f32, (w, h): (f32, f32)) -> Result<()> {
    let at = rect(SHADOW * s, SHADOW * s, w - SHADOW * s, h - SHADOW * s);
    let corner = 9.0 * s;
    let grown = |r: &D2D_RECT_F, n: f32| D2D1_ROUNDED_RECT { rect: rect(r.left - n, r.top - n, r.right + n, r.bottom + n), radiusX: corner + n, radiusY: corner + n };
    unsafe {
        let shade = brush(rt, rgba(0.0, 0.0, 0.0, 0.022))?;
        for n in 1..=12 {
            rt.FillRoundedRectangle(&grown(&at, n as f32 * s), &shade);
        }
        rt.FillRoundedRectangle(&grown(&at, 0.0), &brush(rt, rgba(0.94, 0.94, 0.95, 1.0))?);
        let edge = 3.0 * s;
        p.draw(rt, rect(at.left + edge, at.top + edge, at.right - edge, at.bottom - edge), corner - edge, 1.0)?;
    }
    Ok(())
}

impl Small {
    fn show(shot: &Shot, stays: f32) -> Result<Rc<Self>> {
        let a = app();
        let s = a.scale;
        let picture = shot.smaller(((LARGEST.0 * s) as i32, (LARGEST.1 * s) as i32));
        let more = (2.0 * (SHADOW + 3.0) * s) as i32;
        let (w, h) = (picture.w as i32 + more, picture.h as i32 + more);
        let room = screen_at(POINT { x: (shot.at.left + shot.at.right) / 2, y: (shot.at.top + shot.at.bottom) / 2 }).rcWork;
        let edge = ((MARGIN - SHADOW) * s) as i32;
        let surf = Surface::new(&a.gfx, create(SMALL, false)?, w, h)?;
        surf.draw(|rt| draw_small(rt, &picture, s, (w as f32, h as f32)))?;
        let me = Rc::new(Self { rest: (room.right - w - edge, room.bottom - h - edge), surf, picture, file: Default::default(), stays, since: Instant::now().into(), leaving: Default::default(), inside: Default::default(), press: Default::default() });
        me.step();
        let _ = unsafe { ShowWindow(me.surf.hwnd, SW_SHOWNOACTIVATE) };
        unsafe { SetTimer(Some(me.surf.hwnd), MOVE, 15, None) };
        Ok(me)
    }

    fn step(&self) {
        let t = self.since.get().elapsed().as_secs_f32();
        let away = slid(t, self.leaving.get());
        let _ = self.surf.present(self.rest.0 + (away * self.surf.w as f32) as i32, self.rest.1, ((1.0 - away) * 255.0) as u8);
        if t < SLIDES {
            return;
        }
        let _ = unsafe { KillTimer(Some(self.surf.hwnd), MOVE) };
        if self.leaving.get() {
            unsafe { PostQuitMessage(0) };
        } else {
            self.wait();
        }
    }

    fn wait(&self) {
        unsafe { SetTimer(Some(self.surf.hwnd), LEAVE, (self.stays * 1000.0) as u32, None) };
    }

    fn leave(&self) {
        if self.leaving.replace(true) {
            return;
        }
        self.since.set(Instant::now());
        unsafe {
            let _ = KillTimer(Some(self.surf.hwnd), LEAVE);
            SetTimer(Some(self.surf.hwnd), MOVE, 15, None);
        }
    }

    fn open(&self) {
        let Some(p) = self.file.borrow().clone() else { return };
        own::preview(&p);
        self.leave();
    }

    fn drag(&self) {
        let Some(p) = self.file.borrow().clone() else { return };
        let _ = unsafe { KillTimer(Some(self.surf.hwnd), LEAVE) };
        if deeds::may_drag(std::slice::from_ref(&p)) {
            let _ = explorer::drag(self.surf.hwnd, &[p]);
        }
        self.leave();
    }

    fn choices(self: &Rc<Self>) -> Vec<Item> {
        let act = |f: fn(&Self, PathBuf)| {
            let me = self.clone();
            move || {
                let Some(p) = me.file.borrow().clone() else { return };
                f(&me, p);
                me.leave();
            }
        };
        vec![
            Item::new("Open", act(|_, p| own::preview(&p))),
            Item::new("Show in Folder", act(|_, p| deeds::reveal(&p))),
            Item::new("Copy File", act(|me, p| {
                deeds::put(me.surf.hwnd, &deeds::Clip { cut: false, paths: vec![p] });
            })),
            Item::line(),
            Item::new("Delete", act(|me, p| deeds::start(me.surf.hwnd, SAVED + 1, move || deeds::Plan { what: deeds::What::Bin, things: deeds::things(vec![p]) }, false))),
        ]
    }

    fn describe(&self) -> String {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.surf.hwnd, &mut r) };
        format!("small file={:?} picture={}x{} leaving={} at={} {} {} {}\n", *self.file.borrow(), self.picture.w, self.picture.h, self.leaving.get(), r.left, r.top, r.right, r.bottom)
    }
}

struct Shell(Rc<Small>);

impl Win for Shell {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let me = &self.0;
        match m {
            WM_TIMER if w.0 == MOVE => me.step(),
            WM_TIMER if w.0 == LEAVE => {
                if !me.inside.get() && !app().menu().open.get() {
                    me.leave();
                }
            }
            SAVED => match *unsafe { Box::from_raw(l.0 as *mut std::result::Result<PathBuf, String>) } {
                Ok(p) => *me.file.borrow_mut() = Some(p),
                Err(e) => {
                    complain(&e);
                    me.leave();
                }
            },
            WM_MOUSEMOVE => {
                if !me.inside.replace(true) {
                    let _ = unsafe { TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }) };
                }
                if me.press.get().is_some_and(|(x, y)| (lo(l) - x).abs() + (hi(l) - y).abs() > 6) {
                    me.press.set(None);
                    let _ = unsafe { ReleaseCapture() };
                    me.drag();
                }
            }
            WM_MOUSELEAVE => {
                me.inside.set(false);
                if !me.leaving.get() {
                    me.wait();
                }
            }
            WM_LBUTTONDOWN => {
                me.press.set(Some((lo(l), hi(l))));
                unsafe { SetCapture(h) };
            }
            WM_LBUTTONUP => {
                let _ = unsafe { ReleaseCapture() };
                if me.press.take().is_some() {
                    me.open();
                }
            }
            WM_RBUTTONUP => {
                let (x, y) = (me.rest.0 + lo(l), me.rest.1 + hi(l));
                let _ = app().menu().show(At::Above(x, y), me.choices());
            }
            WM_CLOSE => unsafe { PostQuitMessage(0) },
            crate::COMMAND => tell(me.describe()),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

fn complain(why: &str) {
    if deeds::only_told(&format!("Could not save: {why}")) {
        return;
    }
    let text = HSTRING::from(format!("The screenshot could not be saved.\n\n{why}\n\nChoose another folder in Desktop Settings > Screenshots."));
    unsafe { MessageBoxW(None, &text, w!("Lumra"), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND) };
}

fn others() -> Vec<HWND> {
    [PICKER, SMALL].into_iter().filter_map(|t| unsafe { FindWindowW(w!("LumraWindow"), t) }.ok()).collect()
}

pub fn describe() {
    for h in others() {
        let _ = unsafe { PostMessageW(Some(h), crate::COMMAND, WPARAM(0), LPARAM(0)) };
    }
}

pub fn pressed(n: i32) {
    let Some((.., word)) = SHORTCUTS.into_iter().find(|s| s.0 == n) else { return };
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Ok(e) = std::env::current_exe() {
        let _ = std::process::Command::new(e).args([WORD, word]).spawn();
    }
}

pub fn run(word: &str) -> Result<()> {
    let Some(kind) = Kind::of(word) else { return Ok(()) };
    unsafe {
        if FindWindowW(w!("LumraWindow"), PICKER).is_ok() {
            return Ok(());
        }
        for h in others() {
            let _ = ShowWindow(h, SW_HIDE);
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            let _ = DwmFlush();
        }
    }
    let whole = Shot::of_everything()?;
    unsafe { OleInitialize(None)? };
    let compose = Compose::new()?;
    let a = own::install(Gfx::new()?, compose, unsafe { GetDpiForSystem() } as f32 / 96.0, HWND::default());
    let _ = a.menu.set(Menu::new(&a.compose)?);
    let chosen = match kind {
        Kind::Screen => Some(Chosen::Place(screen_at(mouse()).rcMonitor)),
        _ => Picker::new(kind, whole.clone())?.ask(),
    };
    let shot = match chosen {
        Some(Chosen::Place(r)) => whole.part(&r),
        Some(Chosen::Window(h)) => Shot::of_window(h, &whole),
        None => None,
    };
    drop(whole);
    let Some(shot) = shot else { return Ok(()) };
    let wish = Wish::of(&a.cfg());
    if wish.stays < 0.5 {
        if let Err(e) = save(&shot, &wish, a.main) {
            complain(&e);
        }
        return Ok(());
    }
    let small = Small::show(&shot, wish.stays)?;
    let h = small.surf.hwnd;
    attach(h, Rc::new(Shell(small)));
    let saving = in_background(shot, wish, h);
    turn();
    let _ = saving.join();
    std::process::exit(0)
}

fn in_background(shot: Shot, wish: Wish, h: HWND) -> JoinHandle<()> {
    let to = h.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = OleInitialize(None);
        let to = HWND(to as *mut _);
        let done = Box::into_raw(Box::new(save(&shot, &wish, to)));
        if PostMessageW(Some(to), SAVED, WPARAM(0), LPARAM(done as isize)).is_err() {
            drop(Box::from_raw(done));
        }
        OleUninitialize();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{files::tests::Temp, reader::tests::com};

    fn box_of(l: i32, t: i32, r: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: r, bottom: b }
    }

    fn shot(at: RECT) -> Shot {
        let px = (at.top..at.bottom).flat_map(|y| (at.left..at.right).map(move |x| 0xff00_0000 | ((x & 255) as u32) << 8 | (y & 255) as u32)).collect();
        Shot { at, px }
    }

    #[test]
    fn a_part_has_the_pixels_of_its_place() {
        let all = shot(box_of(-100, -50, 300, 200));
        let p = all.part(&box_of(-20, 10, 40, 30)).unwrap();
        assert_eq!((p.size(), p.px.len()), ((60, 20), 1200));
        assert_eq!(p.px, shot(box_of(-20, 10, 40, 30)).px);
        assert_eq!(all.part(&box_of(250, 150, 900, 900)).unwrap().at, box_of(250, 150, 300, 200));
        assert!(all.part(&box_of(300, 0, 400, 50)).is_none());
    }

    #[test]
    fn a_part_can_be_drawn_from_any_corner() {
        let (a, b) = (POINT { x: 10, y: 80 }, POINT { x: 49, y: 20 });
        assert_eq!(between(a, b), box_of(10, 20, 50, 81));
        assert_eq!(between(a, b), between(b, a));
    }

    #[test]
    fn what_a_click_takes() {
        let (one, two) = (HWND(1 as *mut _), HWND(2 as *mut _));
        let windows = [(one, box_of(0, 0, 50, 50)), (two, box_of(0, 0, 100, 100))];
        let screen = box_of(0, 0, 90, 90);
        let aim = |kind, from, x, y| {
            let mut a = Aim { kind, from, now: POINT { x, y }, lit: None, over: None };
            (a.lit, a.over) = a.wanted(&windows, &screen);
            a.chosen()
        };
        assert_eq!(aim(Kind::Window, None, 10, 10), Some(Chosen::Window(one)));
        assert_eq!(aim(Kind::Window, None, 60, 10), Some(Chosen::Window(two)));
        assert_eq!(aim(Kind::Window, None, 150, 10), Some(Chosen::Place(screen)));
        assert_eq!(aim(Kind::Area, None, 10, 10), None);
        assert_eq!(aim(Kind::Area, Some(POINT { x: 9, y: 9 }), 10, 60), None);
        assert_eq!(aim(Kind::Area, Some(POINT { x: 0, y: 9 }), 10, 60), Some(Chosen::Place(box_of(0, 9, 11, 61))));
    }

    #[test]
    fn only_the_chosen_part_is_bright() {
        let all = shot(box_of(0, 0, 40, 30));
        let (dim, mut px) = (vec![7; 1200], vec![0; 1200]);
        let lit = box_of(5, 5, 10, 8);
        paint_lit(&mut px, &all, &dim, &all.at, Some(&lit));
        for (i, p) in px.iter().enumerate() {
            let inside = holds(&lit, POINT { x: i as i32 % 40, y: i as i32 / 40 });
            assert_eq!(*p, if inside { all.px[i] } else { 7 });
        }
        paint_lit(&mut px, &all, &dim, &lit, None);
        assert_eq!(px, dim);
    }

    #[test]
    fn pictures_are_saved_as_they_are() {
        com();
        let d = Temp::new("shots");
        let mut s = shot(box_of(0, 0, 61, 33));
        for (jpeg, end) in [(false, "png"), (true, "jpg")] {
            let p = keep(&d.0, "one", end, &s.encoded(jpeg).unwrap()).unwrap();
            let back = crate::pics::fitted(&p, 61, 33).unwrap();
            assert_eq!((back.w, back.h), (61, 33), "{end}");
        }
        assert_eq!(keep(&d.0, "one", "png", b"x").unwrap(), d.0.join("one (2).png"));
        assert!(!s.clear());
        s.px[0] = 0;
        assert!(s.clear() && s.encoded(false).unwrap() != shot(s.at).encoded(false).unwrap());
        assert_eq!(on_white(0), [255; 3]);
        assert_eq!(on_white(0xff01_0203), [3, 2, 1]);
    }

    #[test]
    fn the_clipboard_gets_it_from_the_bottom_up() {
        let s = shot(box_of(0, 0, 3, 2));
        let d = s.dib();
        assert_eq!(d.len(), 40 + 2 * 12);
        assert_eq!(d[40..43], on_white(s.px[3]));
        assert_eq!(d[52..55], on_white(s.px[0]));
    }

    #[test]
    fn the_small_picture_keeps_its_shape() {
        let p = shot(box_of(0, 0, 3840, 2160)).smaller((220, 150));
        assert_eq!((p.w, p.h), (220, 123));
        let tall = shot(box_of(0, 0, 10, 900)).smaller((220, 150));
        assert_eq!((tall.w, tall.h), (1, 150));
        let tiny = shot(box_of(0, 0, 8, 8)).smaller((220, 150));
        assert_eq!((tiny.w, tiny.h), (8, 8));
        assert_eq!((slid(0.0, false), slid(1.0, false), slid(0.0, true), slid(1.0, true)), (1.0, 0.0, 0.0, 1.0));
    }

    #[test]
    fn settings_say_where_and_how() {
        let w = Wish::of(&Cfg::parse(cfg::DEFAULT));
        assert!(w.dir.ends_with("Screenshots") && !w.jpeg && w.copy && w.sound && w.stays == 5.0);
        let w = Wish::of(&Cfg::parse("[shots]\nfolder = \"C:\\Shots\"\nformat = \"jpg\"\nclipboard = false"));
        assert!(w.dir == Path::new("C:\\Shots") && w.jpeg && !w.copy);
        for (_, key, normal, word) in SHORTCUTS {
            assert_eq!(Cfg::parse(cfg::DEFAULT).s(key, ""), normal);
            assert!(crate::search::hotkey(normal).is_some() && Kind::of(word).is_some());
        }
    }

    #[test]
    fn the_sound_is_short_and_not_loud() {
        let s = shutter();
        assert_eq!(s.len(), 44 + 2 * 3150);
        assert!(s[44..].chunks_exact(2).all(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() < 13_000));
    }

    #[test]
    fn it_can_be_drawn() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let s = 1.5;
        let small = Pic::made(300, 180, |x, y| [0.2 + 0.5 * x, 0.4, 0.3 + 0.6 * y]);
        let (w, h) = (small.w as f32 + 2.0 * (SHADOW + 3.0) * s, small.h as f32 + 2.0 * (SHADOW + 3.0) * s);
        let pic = g
            .sprite(w as i32, h as i32, |rt| {
                unsafe { rt.Clear(Some(&rgba(0.62, 0.68, 0.75, 1.0))) };
                draw_small(rt, &small, s, (w, h))
            })
            .unwrap();
        assert!(pic.pixels().iter().any(|p| *p != 0));
        if let Some(p) = std::env::var_os("LUMRA_SHOT") {
            let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
            out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            fs::write(p, out).unwrap();
        }
    }
}
