//! Reads pictures and pages of PDFs for the Preview window, on a thread of its own. The codecs and the PDF part are Windows'
//! own. A file is only opened for reading, and a picture only as long as that takes.
use crate::{
    sheets::{Pose, Wish},
    win::wide,
};
use std::{
    collections::VecDeque,
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};
use windows::{
    Data::Pdf::*,
    Foundation::Rect,
    Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream},
    Win32::{
        Foundation::*,
        Graphics::{Gdi::BITMAPINFOHEADER, Imaging::*},
        System::{Com::*, Memory::*, Threading::{GetCurrentProcess, TerminateProcess}, WinRT::*},
        UI::{
            Shell::{SHCreateMemStream, SHCreateStreamOnFileEx, StrCmpLogicalW},
            WindowsAndMessaging::{PostMessageW, WM_APP},
        },
    },
    core::*,
};

/// An answer is there, see `take`.
pub const READY: u32 = WM_APP + 31;

/// The pictures that the arrows go to.
pub const KINDS: [&str; 14] = ["png", "jpg", "jpeg", "jfif", "gif", "bmp", "dib", "tif", "tiff", "ico", "webp", "heic", "heif", "avif"];

/// Why a file cannot be shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trouble {
    Gone,
    Refused,
    Password,
    Codec(&'static str), // Windows has none for this kind of picture
    Broken,
}

/// A file that was opened.
#[derive(Clone, PartialEq, Debug)]
pub struct About {
    pub pdf: bool,
    pub sizes: Vec<(f64, f64)>, // of the picture in pixels, or of the pages in 1/96 inch
    pub pose: Pose,
}

/// Something that was read. Without a picture that was not possible.
pub struct Shot {
    pub wish: Wish,
    pub px: Option<IWICBitmap>,
}

pub enum Answer {
    Opened(std::result::Result<About, Trouble>),
    Read(Shot),
    Folder(Vec<PathBuf>),
    /// Ready for the clipboard.
    Copy(HGLOBAL, (u32, u32)),
}

#[derive(Clone, PartialEq, Debug)]
enum Task {
    Open(PathBuf),
    Read(Wish),
    Folder(PathBuf),
    Copy(Wish, Pose),
}

#[derive(Default)]
struct Desk {
    file: usize, // counts the files that were opened. Answers about an old one are not looked at
    tasks: VecDeque<Task>,
    now: Option<Task>,
    cancel: Option<Box<dyn Fn() + Send>>, // stops what Windows is doing for us
}

/// What the window and the thread share.
#[derive(Default)]
struct Shared {
    desk: Mutex<Desk>,
    more: Condvar,
    stop: AtomicBool, // nobody waits for what is being read now
}

impl Shared {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn halt(&self, desk: &Desk) {
        self.stop.store(true, SeqCst);
        if let Some(c) = &desk.cancel {
            c();
        }
    }

    /// Waits for Windows, and lets `halt` end that.
    fn during<T>(&self, cancel: impl Fn() + Send + 'static, wait: impl FnOnce() -> T) -> T {
        self.desk().cancel = Some(Box::new(cancel));
        if self.stop.load(SeqCst) {
            self.halt(&self.desk());
        }
        let r = wait();
        self.desk().cancel = None;
        r
    }

    fn going(&self) -> Result<()> {
        if self.stop.load(SeqCst) { Err(E_ABORT.into()) } else { Ok(()) }
    }
}

pub struct Reader(Arc<Shared>);

impl Reader {
    pub fn new(owner: HWND) -> Self {
        let shared = Arc::new(Shared::default());
        let (me, to) = (shared.clone(), owner.0 as isize);
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let mut file = None;
            loop {
                let (n, task) = {
                    let mut d = me.desk();
                    d.now = None;
                    loop {
                        if let Some(t) = d.tasks.pop_front() {
                            d.now = Some(t.clone());
                            me.stop.store(false, SeqCst);
                            break (d.file, t);
                        }
                        d = me.more.wait(d).unwrap_or_else(|e| e.into_inner());
                    }
                };
                let Some(a) = work(&mut file, task, &me) else { continue };
                let b = Box::into_raw(Box::new(a));
                if unsafe { PostMessageW(Some(HWND(to as *mut _)), READY, WPARAM(n), LPARAM(b as isize)) }.is_err() {
                    drop(unsafe { Box::from_raw(b) });
                }
            }
        });
        Self(shared)
    }

    /// Opens another file. Everything about the old one stops. The answers come with the number that this returns.
    pub fn open(&self, p: &Path) -> usize {
        let mut d = self.0.desk();
        d.file += 1;
        d.tasks = [Task::Open(p.into())].into();
        self.0.halt(&d);
        self.0.more.notify_one();
        d.file
    }

    /// Reads these, the first one first. What was wanted before and is not in the list is no longer read.
    pub fn want(&self, all: Vec<Wish>) {
        let mut d = self.0.desk();
        d.tasks.retain(|t| !matches!(t, Task::Read(_)));
        for w in all.iter().rev().filter(|w| d.now != Some(Task::Read(**w))).collect::<Vec<_>>() {
            d.tasks.push_front(Task::Read(*w));
        }
        if matches!(&d.now, Some(Task::Read(w)) if !all.contains(w)) {
            self.0.halt(&d);
        }
        self.0.more.notify_one();
    }

    fn also(&self, t: Task) {
        self.0.desk().tasks.push_back(t);
        self.0.more.notify_one();
    }

    /// Lists the pictures that lie next to this file.
    pub fn folder(&self, p: &Path) {
        self.also(Task::Folder(p.into()));
    }

    /// Reads a sheet as large as `w` says, turned like this, for the clipboard.
    pub fn copy(&self, w: Wish, pose: Pose) {
        self.also(Task::Copy(w, pose));
    }

    /// The answer in a READY message.
    pub fn take(l: LPARAM) -> Answer {
        *unsafe { Box::from_raw(l.0 as *mut Answer) }
    }
}

/// The file that is open. Of a picture only the path is kept, so that nothing keeps the file from being moved or deleted.
enum File {
    Picture(PathBuf),
    Pdf(PdfDocument),
}

fn work(file: &mut Option<File>, task: Task, s: &Shared) -> Option<Answer> {
    Some(match task {
        Task::Open(p) => {
            *file = None;
            let r = open(&p, s);
            s.going().ok()?;
            Answer::Opened(r.map(|(f, about)| {
                *file = Some(f);
                about
            }))
        }
        Task::Read(wish) => {
            let px = file.as_ref()?.read(&wish, s).ok();
            s.going().ok()?;
            Answer::Read(Shot { wish, px })
        }
        Task::Folder(p) => Answer::Folder(beside(&p)),
        Task::Copy(w, pose) => {
            let px = file.as_ref()?.read(&w, s).ok()?;
            Answer::Copy(dib(&px, pose).ok()?, pose.size(w.size))
        }
    })
}

pub fn wic() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn stream(p: &Path) -> Result<IStream> {
    unsafe { SHCreateStreamOnFileEx(PCWSTR(path(p).as_ptr()), (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None) }
}

/// What the first bytes say about a file.
#[derive(PartialEq, Debug)]
enum Kind {
    Pdf,
    /// A picture that only newer codecs read, and what they are called in the Microsoft Store.
    New(&'static str),
    Other,
}

fn kind(head: &[u8]) -> Kind {
    if head.windows(5).any(|w| w == b"%PDF-") {
        return Kind::Pdf;
    }
    match (head.get(..4), head.get(4..8), head.get(8..12)) {
        (_, Some(b"ftyp"), Some(b"avif" | b"avis")) => Kind::New("AVIF"),
        (_, Some(b"ftyp"), Some(b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"mif1" | b"msf1")) => Kind::New("HEIC"),
        (Some(b"RIFF"), _, Some(b"WEBP")) => Kind::New("WebP"),
        _ => Kind::Other,
    }
}

/// PDFs up to this size are read as a whole, so that the file stays free. Of larger ones only what is needed is read.
const SMALL: u64 = 32 << 20;

fn open(p: &Path, s: &Shared) -> std::result::Result<(File, About), Trouble> {
    use std::io::Read;
    let why = |e: std::io::Error| if e.kind() == std::io::ErrorKind::NotFound { Trouble::Gone } else { Trouble::Refused };
    let mut f = fs::File::open(p).map_err(why)?;
    let mut head = vec![];
    f.by_ref().take(1024).read_to_end(&mut head).map_err(why)?;
    match kind(&head) {
        Kind::Pdf => {
            let from = if f.metadata().is_ok_and(|m| m.len() <= SMALL) {
                f.read_to_end(&mut head).map_err(why)?;
                unsafe { SHCreateMemStream(Some(&head)) }.ok_or(Trouble::Broken)?
            } else {
                stream(p).map_err(|_| Trouble::Refused)?
            };
            drop((head, f));
            pdf(&from, s).map(|(d, sizes)| (File::Pdf(d), About { pdf: true, sizes, pose: Pose::default() })).map_err(|e| if e.code() == ERROR_WRONG_PASSWORD.to_hresult() { Trouble::Password } else { Trouble::Broken })
        }
        k => {
            drop(f);
            let r = look(p).map_err(|e| match k {
                // The codec for the box is there, but not the one for what is in it.
                Kind::New(name) if [WINCODEC_ERR_COMPONENTNOTFOUND, WINCODEC_ERR_COMPONENTINITIALIZEFAILURE, HRESULT(0xc00d5212_u32 as i32)].contains(&e.code()) => Trouble::Codec(name),
                _ => Trouble::Broken,
            })?;
            Ok((File::Picture(p.into()), r))
        }
    }
}

fn pdf(from: &IStream, s: &Shared) -> Result<(PdfDocument, Vec<(f64, f64)>)> {
    let from: IRandomAccessStream = unsafe { CreateRandomAccessStreamOverStream(from, BSOS_DEFAULT)? };
    let op = PdfDocument::LoadFromStreamAsync(&from)?;
    let c = op.clone();
    let d = s.during(move || drop(c.Cancel()), || op.join())?;
    let mut sizes = vec![];
    for i in 0..d.PageCount()? {
        s.going()?;
        let z = d.GetPage(i)?.Size()?;
        sizes.push((z.Width.max(1.0) as f64, z.Height.max(1.0) as f64));
    }
    if sizes.is_empty() { Err(E_FAIL.into()) } else { Ok((d, sizes)) }
}

/// The picture in a file. An icon holds the same one in several sizes, and the largest counts. Of others it is the first.
fn frame(p: &Path) -> Result<IWICBitmapFrameDecode> {
    unsafe {
        let d = wic()?.CreateDecoderFromStream(&stream(p)?, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        if d.GetContainerFormat()? != GUID_ContainerFormatIco {
            return d.GetFrame(0);
        }
        let all: Vec<_> = (0..d.GetFrameCount()?).filter_map(|i| d.GetFrame(i).ok()).collect();
        all.into_iter().max_by_key(|f| size(f).map_or(0, |s| s.0)).ok_or(E_FAIL.into())
    }
}

fn size(f: &IWICBitmapSource) -> Result<(u32, u32)> {
    let (mut w, mut h) = (0, 0);
    unsafe { f.GetSize(&mut w, &mut h)? };
    if w == 0 || h == 0 { Err(E_FAIL.into()) } else { Ok((w, h)) }
}

fn look(p: &Path) -> Result<About> {
    let f = frame(p)?;
    let (w, h) = size(&f)?;
    // Some codecs only notice here that a part of them is missing, and a broken file is noticed before a window is made for it.
    let mut one = [0u8; 16];
    unsafe {
        let c = plain(&wic()?, &f)?;
        c.CopyPixels(&WICRect { X: 0, Y: 0, Width: 1, Height: 1 }, 4, &mut one[..4])?;
    }
    Ok(About { pdf: false, sizes: vec![(w as f64, h as f64)], pose: Pose::of(held(&f).unwrap_or(1)) })
}

/// How the camera was held.
fn held(f: &IWICBitmapFrameDecode) -> Result<u16> {
    let mut v = StructuredStorage::PROPVARIANT::default();
    unsafe { f.GetMetadataQueryReader()?.GetMetadataByName(w!("System.Photo.Orientation"), &mut v)? };
    u16::try_from(&v)
}

/// The pixels as Direct2D wants them.
fn plain(f: &IWICImagingFactory, from: &IWICBitmapSource) -> Result<IWICBitmapSource> {
    unsafe {
        let c = f.CreateFormatConverter()?;
        c.Initialize(from, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        c.cast()
    }
}

fn resized(f: &IWICImagingFactory, from: &IWICBitmapSource, (w, h): (u32, u32)) -> Result<IWICBitmapSource> {
    unsafe {
        let k = f.CreateBitmapScaler()?;
        k.Initialize(from, w, h, WICBitmapInterpolationModeFant)?;
        k.cast()
    }
}

impl File {
    fn read(&self, w: &Wish, s: &Shared) -> Result<IWICBitmap> {
        match self {
            File::Picture(p) => picture(p, w, s),
            File::Pdf(d) => page(d, w, s),
        }
    }
}

/// Reads a part of a picture, made smaller on the way. Only the result is kept in memory.
fn picture(p: &Path, w: &Wish, s: &Shared) -> Result<IWICBitmap> {
    let (f, from) = (wic()?, frame(p)?);
    unsafe {
        let from: IWICBitmapSource = if size(&from)? == w.size {
            plain(&f, &from)?
        } else {
            let less = |b: &IWICBitmapSource| resized(&f, b, w.size);
            // The codec for JPEG can make a picture smaller itself, which is much faster, if nothing stands between the two.
            if from.GetPixelFormat()? == GUID_WICPixelFormat24bppBGR { plain(&f, &less(&from)?)? } else { less(&plain(&f, &from)?)? }
        };
        let [x, y, wide, high] = w.part;
        let out = f.CreateBitmap(wide, high, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        {
            let lock = out.Lock(&WICRect { X: 0, Y: 0, Width: wide as i32, Height: high as i32 }, WICBitmapLockWrite.0 as u32)?;
            let (step, mut len, mut to) = (lock.GetStride()?, 0, std::ptr::null_mut());
            lock.GetDataPointer(&mut len, &mut to)?;
            let to = std::slice::from_raw_parts_mut(to, len as usize);
            // Bit by bit, so that it can stop when nobody waits for it any more.
            const LINES: u32 = 64;
            for (i, some) in to.chunks_mut((step * LINES) as usize).enumerate() {
                s.going()?;
                let at = i as u32 * LINES;
                from.CopyPixels(&WICRect { X: x as i32, Y: (y + at) as i32, Width: wide as i32, Height: LINES.min(high - at) as i32 }, step, some)?;
            }
        }
        Ok(out)
    }
}

/// Lets Windows draw a page, or a part of it. It hands out a file, here one that is quick to write and to read.
fn page(d: &PdfDocument, w: &Wish, s: &Shared) -> Result<IWICBitmap> {
    let p = d.GetPage(w.sheet as u32)?;
    let o = PdfPageRenderOptions::new()?;
    if !w.whole() {
        let z = p.Size()?;
        let (kx, ky) = (z.Width / w.size.0 as f32, z.Height / w.size.1 as f32);
        let [x, y, wide, high] = w.part.map(|v| v as f32);
        o.SetSourceRect(Rect { X: x * kx, Y: y * ky, Width: wide * kx, Height: high * ky })?;
    }
    o.SetDestinationWidth(w.part[2])?;
    o.SetDestinationHeight(w.part[3])?;
    o.SetBitmapEncoderId(CLSID_WICBmpEncoder)?;
    let to = InMemoryRandomAccessStream::new()?;
    let op = p.RenderWithOptionsToStreamAsync(&to, &o)?;
    let c = op.clone();
    s.during(move || drop(c.Cancel()), || op.join())?;
    unsafe {
        let f = wic()?;
        let from: IStream = CreateStreamOverRandomAccessStream(&to)?;
        from.Seek(0, STREAM_SEEK_SET, None)?;
        let b = f.CreateDecoderFromStream(&from, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let drawn = plain(&f, &b)?;
        let asked = (w.part[2], w.part[3]);
        let right = if size(&drawn)? == asked { drawn } else { resized(&f, &drawn, asked)? };
        f.CreateBitmapFromSource(&right, WICBitmapCacheOnLoad)
    }
}

/// The pictures in the folder of this file, as Explorer sorts them by name.
fn beside(p: &Path) -> Vec<PathBuf> {
    let Some(dir) = p.parent() else { return vec![] };
    let is = |p: &Path| p.extension().is_some_and(|e| KINDS.iter().any(|k| e.eq_ignore_ascii_case(k)));
    let all = fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()));
    let mut v: Vec<(Vec<u16>, PathBuf)> = all.map(|e| e.path()).filter(|p| is(p)).map(|p| (p.file_name().map(|n| wide(&n.to_string_lossy())).unwrap_or(vec![0]), p)).collect();
    v.sort_by(|a, b| unsafe { StrCmpLogicalW(PCWSTR(a.0.as_ptr()), PCWSTR(b.0.as_ptr())) }.cmp(&0));
    v.into_iter().map(|v| v.1).collect()
}

pub fn cover(p: &Path, most: u32) -> Option<(u32, u32, Vec<u32>)> {
    let s = Shared::default();
    let (file, about) = open(p, &s).ok()?;
    let (w, h) = *about.sizes.first()?;
    let k = most as f64 / w.max(h);
    let size = ((w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32);
    let drawn = file.read(&Wish::all(0, size, false), &s).ok()?;
    pixels(&drawn, |px, _| (size.0, size.1, px.to_vec())).ok()
}

/// The pixels of a picture. `f` gets them line by line without space between.
pub fn pixels<T>(b: &IWICBitmap, f: impl FnOnce(&[u32], (usize, usize)) -> T) -> Result<T> {
    unsafe {
        let (w, h) = size(b)?;
        let lock = b.Lock(&WICRect { X: 0, Y: 0, Width: w as i32, Height: h as i32 }, WICBitmapLockRead.0 as u32)?;
        let (mut len, mut at) = (0, std::ptr::null_mut());
        lock.GetDataPointer(&mut len, &mut at)?;
        if lock.GetStride()? != w * 4 || at as usize % 4 != 0 {
            return Err(E_UNEXPECTED.into());
        }
        Ok(f(std::slice::from_raw_parts(at as *const u32, (w * h) as usize), (w as usize, h as usize)))
    }
}

/// A picture as programs expect it on the clipboard: 24 bits, the lowest line first. What can be seen through becomes white.
fn dib(b: &IWICBitmap, pose: Pose) -> Result<HGLOBAL> {
    pixels(b, |px, (w, h)| unsafe {
        let (ow, oh) = pose.size((w, h));
        let step = (ow * 3).next_multiple_of(4);
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: ow as i32, biHeight: oh as i32, biPlanes: 1, biBitCount: 24, biSizeImage: (step * oh) as u32, ..Default::default() };
        let g = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&head) + step * oh)?;
        let to = GlobalLock(g) as *mut u8;
        if to.is_null() {
            let _ = GlobalFree(Some(g));
            return Err(E_OUTOFMEMORY.into());
        }
        (to as *mut BITMAPINFOHEADER).write_unaligned(head);
        let to = std::slice::from_raw_parts_mut(to.add(size_of_val(&head)), step * oh);
        for (y, line) in to.chunks_exact_mut(step).rev().enumerate() {
            line[ow * 3..].fill(0);
            for (x, out) in line.chunks_exact_mut(3).take(ow).enumerate() {
                let (u, v) = match pose.turns {
                    0 => (x, y),
                    1 => (y, h - 1 - x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (w - 1 - y, x),
                };
                let p = px[v * w + if pose.flip { w - 1 - u } else { u }].to_le_bytes();
                (0..3).for_each(|i| out[i] = p[i].saturating_add(255 - p[3]));
            }
        }
        let _ = GlobalUnlock(g);
        Ok(g)
    })?
}

/// Ends this program at once. The PDF part of Windows draws with the graphics driver, and in a normal end of a program that
/// driver can wait forever for its own threads, which are gone by then. The program then never ends and keeps a processor busy.
pub fn end(code: u32) -> ! {
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), code) };
    std::process::abort()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, panic};

    /// Runs a test that draws pages in a program of its own, because of what `end` says.
    pub fn apart(name: &str, test: impl FnOnce()) {
        if std::env::var_os("LUMRA_APART").is_some_and(|n| n == name) {
            end(panic::catch_unwind(panic::AssertUnwindSafe(test)).is_err() as u32);
        }
        let me = std::env::current_exe().unwrap();
        let o = std::process::Command::new(me).args([name, "--exact", "--nocapture"]).env("LUMRA_APART", name).creation_flags(0x0800_0000).output().unwrap(); // without a console
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }

    /// A folder for one test, gone at its end.
    pub struct Folder(pub PathBuf);
    impl Folder {
        pub fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("lumra-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        pub fn put(&self, name: &str, data: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            fs::write(&p, data).unwrap();
            p
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub fn com() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    }

    /// Writes a picture with Windows' own codec. `held` is what a camera would say.
    pub fn write(p: &Path, container: &GUID, w: u32, h: u32, held: Option<u16>, at: impl Fn(u32, u32) -> u32) -> Result<()> {
        unsafe {
            let f = wic()?;
            let to = f.CreateStream()?;
            to.InitializeFromFilename(PCWSTR(path(p).as_ptr()), GENERIC_WRITE.0)?;
            let e = f.CreateEncoder(container, std::ptr::null())?;
            e.Initialize(&to, WICBitmapEncoderNoCache)?;
            let mut one = None;
            e.CreateNewFrame(&mut one, std::ptr::null_mut())?;
            let one = one.ok_or(E_FAIL)?;
            one.Initialize(None)?;
            one.SetSize(w, h)?;
            if let Some(n) = held {
                one.GetMetadataQueryWriter()?.SetMetadataByName(w!("System.Photo.Orientation"), &n.into())?;
            }
            let px: Vec<u8> = (0..w * h).flat_map(|i| at(i % w, i / w).to_le_bytes()).collect();
            let b = f.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, w * 4, &px)?;
            one.WriteSource(&b, std::ptr::null())?;
            one.Commit()?;
            e.Commit()
        }
    }

    /// A PDF made by hand: pages with a border, a dark box at the top left and a line of text.
    pub fn made(sizes: &[(i32, i32)]) -> Vec<u8> {
        let n = sizes.len();
        let mut all = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), format!("<< /Type /Pages /Count {n} /Kids [{}] >>", (0..n).map(|i| format!("{} 0 R ", 4 + 2 * i)).collect::<String>()), "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".into()];
        for (i, (w, h)) in sizes.iter().enumerate() {
            all.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /Font << /F 3 0 R >> >> /Contents {} 0 R >>", 5 + 2 * i));
            let lines: String = (0..30).take_while(|n| *h > 230 + 26 * n).map(|n| format!("0.78 g 54 {} {} 7 re f ", h - 200 - 26 * n, w - 108 - 37 * (n * 7 % 5))).collect();
            let t = format!("0.16 0.30 0.55 rg 54 {} 90 60 re f 0.1 g BT /F 26 Tf 162 {} Td (Chapter {}) Tj ET {lines}", h - 114, h - 94, i + 1);
            all.push(format!("<< /Length {} >>\nstream\n{t}\nendstream", t.len()));
        }
        let (mut out, mut at) = ("%PDF-1.4\n".to_string(), vec![]);
        for (i, o) in all.iter().enumerate() {
            at.push(out.len());
            out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let end = out.len();
        out += &format!("xref\n0 {}\n0000000000 65535 f \n", all.len() + 1);
        at.iter().for_each(|a| out += &format!("{a:010} 00000 n \n"));
        out += &format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{end}\n%%EOF\n", all.len() + 1);
        out.into_bytes()
    }

    pub fn opened(p: &Path) -> std::result::Result<(Given, About), Trouble> {
        open(p, &Shared::default()).map(|(f, a)| (Given(f), a))
    }

    /// A file for tests elsewhere.
    pub struct Given(File);
    impl Given {
        pub fn read(&self, w: &Wish) -> Shot {
            Shot { wish: *w, px: self.0.read(w, &Shared::default()).ok() }
        }
    }

    fn px(s: &Shot) -> (Vec<u32>, (usize, usize)) {
        pixels(s.px.as_ref().unwrap(), |p, s| (p.to_vec(), s)).unwrap()
    }

    /// Red at the top left, green at the top right, blue at the bottom left, white at the bottom right.
    fn corners(w: u32, h: u32) -> impl Fn(u32, u32) -> u32 {
        move |x, y| match (x < w / 2, y < h / 2) {
            (true, true) => 0xffff0000,
            (false, true) => 0xff00ff00,
            (true, false) => 0xff0000ff,
            _ => 0xffffffff,
        }
    }

    fn near(a: u32, b: u32) -> bool {
        a.to_le_bytes().iter().zip(b.to_le_bytes()).all(|(a, b)| a.abs_diff(b) < 12)
    }

    #[test]
    fn pictures_of_every_kind_are_read() {
        com();
        let d = Folder::new("kinds");
        for (name, c) in [("a.png", GUID_ContainerFormatPng), ("a.jpg", GUID_ContainerFormatJpeg), ("a.bmp", GUID_ContainerFormatBmp), ("a.tif", GUID_ContainerFormatTiff), ("a.gif", GUID_ContainerFormatGif)] {
            let p = d.0.join(name);
            write(&p, &c, 320, 200, None, corners(320, 200)).unwrap();
            let (f, about) = opened(&p).unwrap();
            assert_eq!(about, About { pdf: false, sizes: vec![(320.0, 200.0)], pose: Pose::default() }, "{name}");
            for (size, part) in [((320, 200), [0, 0, 320, 200]), ((160, 100), [0, 0, 160, 100]), ((320, 200), [100, 40, 90, 130]), ((240, 150), [10, 10, 200, 130])] {
                let s = f.read(&Wish { sheet: 0, size, part, small: false });
                let (v, (w, h)) = px(&s);
                assert_eq!((w, h), (part[2] as usize, part[3] as usize));
                let ends = [v[2 * w + 2], v[3 * w - 3], v[(h - 3) * w + 2], v[(h - 2) * w - 3]];
                assert!(ends.iter().zip([0xffff0000, 0xff00ff00, 0xff0000ff, 0xffffffff]).all(|(a, b)| near(*a, b)), "{name} {size:?} {ends:x?}");
            }
            fs::remove_file(&p).expect("nothing keeps the file open");
        }
        // Windows writes no icons, so this one is made by hand: two sizes, each a PNG
        let small = |n: u32| {
            let p = d.0.join("icon.png");
            write(&p, &GUID_ContainerFormatPng, n, n, None, |_, _| if n == 48 { 0xff112233 } else { 0xffaabbcc }).unwrap();
            fs::read(p).unwrap()
        };
        let (a, b) = (small(48), small(16));
        let mut ico = vec![0, 0, 1, 0, 2, 0];
        for (n, data, at) in [(48u8, &a, 38), (16, &b, 38 + a.len())] {
            ico.extend([n, n, 0, 0, 1, 0, 32, 0]);
            ico.extend((data.len() as u32).to_le_bytes());
            ico.extend((at as u32).to_le_bytes());
        }
        ico.extend(a.iter().chain(&b));
        let (f, about) = opened(&d.put("a.ico", &ico)).unwrap();
        assert_eq!(about.sizes, [(48.0, 48.0)], "the largest one");
        assert_eq!(px(&f.read(&Wish::all(0, (48, 48), false))).0[1000], 0xff112233);
    }

    #[test]
    fn photos_say_how_they_were_held() {
        com();
        let d = Folder::new("held");
        for (name, c) in [("a.jpg", GUID_ContainerFormatJpeg), ("a.tif", GUID_ContainerFormatTiff)] {
            for n in [1, 3, 6, 8] {
                let p = d.0.join(name);
                let _ = fs::remove_file(&p);
                write(&p, &c, 64, 32, Some(n), corners(64, 32)).unwrap();
                let (_, about) = opened(&p).unwrap();
                assert_eq!((about.pose, about.sizes[0]), (Pose::of(n), (64.0, 32.0)), "{name} {n}");
            }
        }
    }

    #[test]
    fn broken_files_say_why() {
        com();
        let d = Folder::new("broken");
        let why = |p: &Path| opened(p).err();
        assert_eq!(why(&d.0.join("none.png")), Some(Trouble::Gone));
        assert_eq!(why(&d.0), Some(Trouble::Refused), "a folder");
        assert_eq!(why(&d.put("empty.png", b"")), Some(Trouble::Broken));
        assert_eq!(why(&d.put("text.jpg", b"only some words")), Some(Trouble::Broken));
        let p = d.0.join("a.png");
        write(&p, &GUID_ContainerFormatPng, 300, 300, None, |x, y| 0xff000000 | (x * 7919 + y * 104729) & 0xffffff).unwrap();
        let all = fs::read(&p).unwrap();
        assert_eq!(why(&d.put("short.png", &all[..60])), Some(Trouble::Broken));
        // cut in the middle: it opens, and reading it fails or shows a part of it, but nothing worse
        if let Ok((f, _)) = opened(&d.put("half.png", &all[..all.len() / 2])) {
            f.read(&Wish::all(0, (300, 300), false));
        }
        let pdf = made(&[(300, 400)]);
        assert_eq!(why(&d.put("a.pdf", b"%PDF-1.7\nand nothing else")), Some(Trouble::Broken));
        assert_eq!(why(&d.put("b.pdf", &pdf[..200])), Some(Trouble::Broken));
        // a PDF that says it is encrypted, with a key that no empty password gives
        let t = String::from_utf8(pdf).unwrap();
        let (o, u) = ("11".repeat(32), "22".repeat(32));
        let t = t.replace("/Root 1 0 R", &format!("/Root 1 0 R /ID [<{0}> <{0}>] /Encrypt << /Filter /Standard /V 1 /R 2 /O <{o}> /U <{u}> /P -44 >>", "ab".repeat(16)));
        assert_eq!(why(&d.put("c.pdf", t.as_bytes())), Some(Trouble::Password));
    }

    #[test]
    fn new_kinds_are_known_by_their_first_bytes() {
        assert_eq!(kind(b"\0\0\0\x18ftypheic\0\0\0\0"), Kind::New("HEIC"));
        assert_eq!(kind(b"\0\0\0\x18ftypavif\0\0\0\0"), Kind::New("AVIF"));
        assert_eq!(kind(b"RIFF\x10\0\0\0WEBPVP8 "), Kind::New("WebP"));
        assert_eq!((kind(b"junk %PDF-1.4"), kind(b"RIFF\x10\0\0\0WAVE"), kind(b"")), (Kind::Pdf, Kind::Other, Kind::Other));
    }

    #[test]
    fn a_tiny_pdf_is_drawn_without_a_window() {
        apart("reader::tests::a_tiny_pdf_is_drawn_without_a_window", tiny);
    }

    fn tiny() {
        com();
        let d = Folder::new("pdf");
        let p = d.put("tiny.pdf", &made(&[(600, 800), (400, 300)]));
        let (f, about) = opened(&p).unwrap();
        fs::remove_file(&p).expect("nothing keeps the file open");
        assert!(about.pdf);
        assert!((about.sizes[0].0 - 800.0).abs() < 1.0 && (about.sizes[0].1 - 1066.7).abs() < 1.0, "in 1/96 inch: {:?}", about.sizes);
        assert!((about.sizes[1].0 / about.sizes[1].1 - 4.0 / 3.0).abs() < 0.01);
        let (v, (w, h)) = px(&f.read(&Wish::all(0, (600, 800), false)));
        assert_eq!((w, h), (600, 800));
        let blue = 0xff294d8c;
        assert!(v[5 * w + 5] == 0xffffffff && near(v[80 * w + 100], blue), "{:x} {:x}", v[5 * w + 5], v[80 * w + 100]);
        assert!(v[60 * w + 162..].chunks(w).take(50).any(|l| l[..200].iter().any(|p| *p == 0xff1a1a1a || p & 0xff < 0x40)), "the text is there");
        // the same spot from a part of a page twice as large
        let (v, (w, h)) = px(&f.read(&Wish { sheet: 0, size: (1200, 1600), part: [180, 140, 40, 40], small: false }));
        assert!((w, h) == (40, 40) && v.iter().all(|p| near(*p, blue)), "{:x}", v[0]);
        let (v, (w, h)) = px(&f.read(&Wish { sheet: 0, size: (1200, 1600), part: [98, 148, 20, 20], small: false }));
        assert!(near(v[10 * w + 2], 0xffffffff) && near(v[10 * w + 16], blue), "{h}: the edge of the box is at 108");
        assert!(f.read(&Wish::all(7, (10, 10), false)).px.is_none(), "there is no such page");
    }

    #[test]
    fn a_page_has_the_size_that_was_asked_for() {
        apart("reader::tests::a_page_has_the_size_that_was_asked_for", || {
            use windows::Win32::UI::HiDpi::*;
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }.unwrap();
            com();
            let d = Folder::new("pdf-size");
            let (f, _) = opened(&d.put("a.pdf", &made(&[(600, 800)]))).unwrap();
            for (size, part) in [((600, 800), [0, 0, 600, 800]), ((1200, 1600), [180, 140, 40, 40]), ((333, 444), [7, 9, 101, 53])] {
                assert_eq!(px(&f.read(&Wish { sheet: 0, size, part, small: false })).1, (part[2] as usize, part[3] as usize));
            }
        });
    }

    #[test]
    fn a_folder_is_sorted_as_in_explorer() {
        let d = Folder::new("folder");
        for n in ["a10.png", "a2.PNG", "a1.jpg", "b.txt", "c.pdf", "none"] {
            d.put(n, b"");
        }
        fs::create_dir(d.0.join("x.png")).unwrap();
        let v: Vec<String> = beside(&d.0.join("a1.jpg")).iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(v, ["a1.jpg", "a2.PNG", "a10.png"]);
    }

    #[test]
    fn a_copy_is_turned_like_the_picture() {
        com();
        let d = Folder::new("copy");
        let p = d.0.join("a.png");
        write(&p, &GUID_ContainerFormatPng, 6, 4, None, corners(6, 4)).unwrap();
        let (f, _) = opened(&p).unwrap();
        let s = f.read(&Wish::all(0, (6, 4), false));
        // what is then at the top left, top right, bottom left and bottom right
        let (r, g, b, w) = ([0, 0, 255], [0, 255, 0], [255, 0, 0], [255, 255, 255]);
        for (n, want) in [(1, [r, g, b, w]), (6, [b, r, w, g]), (3, [w, b, g, r]), (8, [g, w, r, b]), (2, [g, r, w, b])] {
            let pose = Pose::of(n);
            let (ow, oh) = pose.size((6usize, 4usize));
            let step = (ow * 3).next_multiple_of(4);
            unsafe {
                let m = dib(s.px.as_ref().unwrap(), pose).unwrap();
                let v = std::slice::from_raw_parts(GlobalLock(m) as *const u8, 40 + step * oh).to_vec();
                let _ = GlobalUnlock(m);
                let _ = GlobalFree(Some(m));
                assert_eq!((v[0], v[4] as usize, v[8] as usize, v[14]), (40, ow, oh, 24));
                let at = |x: usize, y: usize| { let i = 40 + (oh - 1 - y) * step + x * 3; [v[i], v[i + 1], v[i + 2]] };
                assert_eq!([at(0, 0), at(ow - 1, 0), at(0, oh - 1), at(ow - 1, oh - 1)], want, "{n}");
            }
        }
    }

    #[test]
    fn a_new_wish_stops_the_old_one() {
        com();
        let s = Shared::default();
        let d = Folder::new("stop");
        let p = d.0.join("a.png");
        write(&p, &GUID_ContainerFormatPng, 64, 64, None, corners(64, 64)).unwrap();
        s.halt(&s.desk());
        assert_eq!(picture(&p, &Wish::all(0, (64, 64), false), &s).unwrap_err().code(), E_ABORT);
        let pdf = d.put("a.pdf", &made(&[(600, 800)]));
        assert!(open(&pdf, &s).is_err());
        // what is wanted now comes first, and what is no longer wanted is dropped
        let r = Reader(Arc::new(Shared::default()));
        let w = |i| Wish::all(i, (10, 10), false);
        r.open(&p);
        r.folder(&p);
        r.want(vec![w(1), w(2)]);
        r.want(vec![w(2), w(3)]);
        assert_eq!(r.0.desk().tasks, [Task::Read(w(2)), Task::Read(w(3)), Task::Open(p.clone()), Task::Folder(p.clone())]);
        r.0.desk().now = Some(Task::Read(w(2)));
        r.0.stop.store(false, SeqCst);
        r.want(vec![w(2), w(4)]);
        assert!(!r.0.stop.load(SeqCst) && r.0.desk().tasks[0] == Task::Read(w(4)), "it goes on");
        r.want(vec![w(4)]);
        assert!(r.0.stop.load(SeqCst));
        assert_eq!(r.open(&p), 2);
        assert_eq!(r.0.desk().tasks, [Task::Open(p)]);
    }
}
