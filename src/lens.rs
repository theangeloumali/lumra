use crate::screens;
use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::Entry},
    sync::{
        Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    UI::Composition::*,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::Common::D2D_RECT_F,
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Gdi::HRGN,
        },
        System::{Threading::*, WinRT::Composition::ICompositorInterop},
        UI::{Magnification::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Vector2;

pub const MOST: usize = 16;
const QUICK: Duration = Duration::from_millis(33);
const SLOW: Duration = Duration::from_millis(264);
const AGAIN: Duration = Duration::from_secs(1);
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub bend: f32,
    pub frost: f32,
    pub shine: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Piece {
    pub rect: D2D_RECT_F,
    pub radius: f32,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Shape {
    pub at: (i32, i32),
    pub size: (i32, i32),
    pub pieces: Vec<Piece>,
    pub tint: [f32; 4],
    pub rim: f32,
    pub scale: f32,
    pub text: bool,
}

#[derive(Clone)]
pub struct Scene {
    pub hwnd: isize,
    pub shape: Shape,
    pub comp: Compositor,
    pub sprite: SpriteVisual,
    pub frosted: Vec<ContainerVisual>,
}

struct Told {
    scene: Scene,
    asked: u64,
    drawn: u64,
}

#[derive(Default)]
struct State {
    told: Vec<Told>,
    asked: u64,
    look: Option<Look>,
    covered: bool,
    device: Option<Shared>,
    areas: Vec<RECT>,
    dirty: Vec<RECT>,
    moved: bool,
}

impl State {
    fn put(&mut self, scene: Scene) -> bool {
        let old = self.told.iter().position(|t| t.scene.hwnd == scene.hwnd);
        if old.is_some_and(|i| self.told[i].scene.shape == scene.shape && self.told[i].scene.frosted.len() == scene.frosted.len()) {
            return false;
        }
        self.asked += 1;
        let drawn = old.map_or(0, |i| self.told.swap_remove(i).drawn);
        self.told.push(Told { scene, asked: self.asked, drawn });
        true
    }
    fn drop_scene(&mut self, hwnd: isize) -> bool {
        let before = self.told.len();
        self.told.retain(|t| t.scene.hwnd != hwnd);
        self.told.len() != before
    }
}

#[derive(Clone)]
struct Shared(ID3D11Device);
unsafe impl Send for Shared {}

struct Hub {
    state: Mutex<State>,
    drawn: Condvar,
    watch: Condvar,
    wake: usize,
    ready: AtomicBool,
    broken: AtomicBool,
    was_on: AtomicBool,
}

static HUB: OnceLock<Hub> = OnceLock::new();

impl Hub {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn wake(&self) {
        let _ = unsafe { SetEvent(HANDLE(self.wake as *mut _)) };
    }
}

pub fn on() -> bool {
    HUB.get().is_some_and(|h| !h.broken.load(Ordering::Relaxed) && h.state().look.is_some())
}

pub fn set(look: Option<Look>) -> bool {
    if HUB.get().is_none() {
        if look.is_none() {
            return false;
        }
        let Ok(wake) = (unsafe { CreateEventW(None, false, false, None) }) else { return false };
        let _ = HUB.set(Hub { state: Default::default(), drawn: Condvar::new(), watch: Condvar::new(), wake: wake.0 as usize, ready: AtomicBool::new(false), broken: AtomicBool::new(false), was_on: AtomicBool::new(false) });
        let named = |name: &str| std::thread::Builder::new().name(name.into());
        if named("glass").spawn(draw).is_err() || named("glass watch").spawn(watch).is_err() {
            return false;
        }
    }
    let Some(h) = HUB.get() else { return false };
    let was = std::mem::replace(&mut h.state().look, look);
    if was != look {
        h.wake();
    }
    let now = on();
    h.was_on.swap(now, Ordering::Relaxed) != now
}

pub fn cover(on: bool) {
    let Some(h) = HUB.get() else { return };
    if std::mem::replace(&mut h.state().covered, on) != on {
        h.wake();
    }
}

pub fn tell(scene: Scene) {
    let Some(h) = HUB.get() else { return };
    if h.state().put(scene) {
        h.wake();
    }
}

pub fn forget(hwnd: isize) {
    let Some(h) = HUB.get() else { return };
    if h.state().drop_scene(hwnd) {
        h.wake();
    }
}

pub fn wait(hwnd: isize, most: Duration) {
    let Some(h) = HUB.get().filter(|h| h.ready.load(Ordering::Relaxed)) else { return };
    let s = h.state();
    if s.look.is_some() {
        let _ = h.drawn.wait_timeout_while(s, most, |s| s.told.iter().any(|t| t.scene.hwnd == hwnd && t.drawn < t.asked));
    }
}

fn rest_after(failures: u32) -> Duration {
    Duration::from_secs(1 << failures.clamp(1, 4) >> 1)
}

fn until_rest(covered: bool, glass: usize, idle: &mut Option<Instant>, now: Instant) -> Option<Duration> {
    *idle = (covered && glass == 0).then(|| idle.unwrap_or(now));
    idle.map(|since| PATIENCE.saturating_sub(now - since))
}

fn touches(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn holds(a: &RECT, b: &RECT) -> bool {
    a.left <= b.left && a.top <= b.top && a.right >= b.right && a.bottom >= b.bottom
}

fn blur(frost: f32) -> f32 {
    if frost < 0.5 { frost * 14.0 } else { 7.0 + (frost - 0.5) * 38.0 }
}

fn needed(s: &Shape, frost: f32, screen: &RECT) -> Option<RECT> {
    let pad = (12.0 + 2.0 * blur(frost)) * s.scale;
    let all = s.pieces.iter().map(|p| p.rect).filter(|r| r.right > r.left && r.bottom > r.top).reduce(|a, b| D2D_RECT_F { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) })?;
    let r = RECT {
        left: (s.at.0 + (all.left - pad).floor() as i32).max(screen.left),
        top: (s.at.1 + (all.top - pad).floor() as i32).max(screen.top),
        right: (s.at.0 + (all.right + pad).ceil() as i32).min(screen.right),
        bottom: (s.at.1 + (all.bottom + pad).ceil() as i32).min(screen.bottom),
    };
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

fn grid(s: &Shape, frost: f32) -> i32 {
    if blur(frost) * s.scale > 20.0 { 32 } else { 16 }
}

fn roomy(r: &RECT, across: i32, screen: &RECT) -> RECT {
    let along = 128;
    let (x, y) = if r.right - r.left >= r.bottom - r.top { (along, across) } else { (across, along) };
    let (down, up) = (|v: i32, step: i32| v.div_euclid(step) * step, |v: i32, step: i32| (v + step - 1).div_euclid(step) * step);
    RECT { left: down(r.left, x).max(screen.left), top: down(r.top, y).max(screen.top), right: up(r.right, x).min(screen.right), bottom: up(r.bottom, y).min(screen.bottom) }
}

fn pace(now: Duration, changed: bool) -> Duration {
    if changed { QUICK } else { (now * 2).clamp(QUICK, SLOW) }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Facts {
    size: [f32; 2],
    from: [f32; 2],
    area: [f32; 2],
    mouse: [f32; 2],
    tint: [f32; 4],
    bend: f32,
    frost: f32,
    shine: f32,
    rim: f32,
    scale: f32,
    text: f32,
    count: u32,
    unused: u32,
    boxes: [[f32; 4]; MOST],
    corners: [[f32; 4]; MOST],
}

fn facts(s: &Shape, look: &Look, shot: &RECT, mouse: (i32, i32)) -> Facts {
    let (mut boxes, mut corners) = ([[0.0; 4]; MOST], [[0.0; 4]; MOST]);
    for (i, p) in s.pieces.iter().take(MOST).enumerate() {
        let (w, h) = (p.rect.right - p.rect.left, p.rect.bottom - p.rect.top);
        boxes[i] = [p.rect.left, p.rect.top, w, h];
        corners[i][0] = p.radius.min(w * 0.5).min(h * 0.5).max(0.0);
    }
    Facts {
        size: [s.size.0 as f32, s.size.1 as f32],
        from: [(s.at.0 - shot.left) as f32, (s.at.1 - shot.top) as f32],
        area: [(shot.right - shot.left) as f32, (shot.bottom - shot.top) as f32],
        mouse: [(mouse.0 - s.at.0) as f32, (mouse.1 - s.at.1) as f32],
        tint: s.tint,
        bend: look.bend,
        frost: look.frost,
        shine: look.shine,
        rim: s.rim,
        scale: s.scale,
        text: s.text as u8 as f32,
        count: s.pieces.len().min(MOST) as u32,
        unused: 0,
        boxes,
        corners,
    }
}

struct Brush {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    even: ID3D11SamplerState,
    facts: ID3D11Buffer,
}

const VERTEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vs.cso"));
const PIXEL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ps.cso"));

fn device(software: bool) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut d, mut c) = (None, None);
    let kind = if software { D3D_DRIVER_TYPE_WARP } else { D3D_DRIVER_TYPE_HARDWARE };
    unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS, None, D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c))? };
    d.zip(c).ok_or_else(|| E_FAIL.into())
}

impl Brush {
    fn new(software: bool) -> Result<Self> {
        let (device, context) = device(software)?;
        unsafe {
            let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let (mut vertex, mut pixel, mut even, mut facts) = (None, None, None, None);
            device.CreateVertexShader(VERTEX, None, Some(&mut vertex))?;
            device.CreatePixelShader(PIXEL, None, Some(&mut pixel))?;
            let clamp = D3D11_TEXTURE_ADDRESS_CLAMP;
            device.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: clamp, AddressV: clamp, AddressW: clamp, MaxLOD: f32::MAX, ..Default::default() }, Some(&mut even))?;
            device.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size_of::<Facts>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut facts))?;
            let none = || Error::from(E_FAIL);
            Ok(Self { device, context, vertex: vertex.ok_or_else(none)?, pixel: pixel.ok_or_else(none)?, even: even.ok_or_else(none)?, facts: facts.ok_or_else(none)? })
        }
    }

    fn picture(&self, w: u32, h: u32) -> Result<Picture> {
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 0,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                ..Default::default()
            };
            let (mut image, mut view) = (None, None);
            self.device.CreateTexture2D(&desc, None, Some(&mut image))?;
            let image: ID3D11Texture2D = image.ok_or_else(|| Error::from(E_FAIL))?;
            self.device.CreateShaderResourceView(&image, None, Some(&mut view))?;
            Ok(Picture { size: (w as i32, h as i32), image, view: view.ok_or_else(|| Error::from(E_FAIL))? })
        }
    }

    fn fill(&self, p: &Picture, data: &[u8], row: u32) {
        unsafe {
            self.context.UpdateSubresource(&p.image, 0, None, data.as_ptr() as *const _, row, 0);
            self.context.GenerateMips(&p.view);
        }
    }

    fn target(&self, t: &ID3D11Texture2D) -> Result<ID3D11RenderTargetView> {
        let mut v = None;
        unsafe { self.device.CreateRenderTargetView(t, None, Some(&mut v))? };
        v.ok_or_else(|| E_FAIL.into())
    }

    fn paint(&self, to: &ID3D11RenderTargetView, p: &Picture, f: &Facts) {
        unsafe {
            let c = &self.context;
            c.UpdateSubresource(&self.facts, 0, None, f as *const _ as *const _, 0, 0);
            c.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: f.size[0], Height: f.size[1], MaxDepth: 1.0, ..Default::default() }]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vertex, None);
            c.PSSetShader(&self.pixel, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.facts.clone())]));
            c.PSSetShaderResources(0, Some(&[Some(p.view.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.even.clone())]));
            c.Draw(3, 0);
            c.PSSetShaderResources(0, Some(&[None]));
            c.OMSetRenderTargets(None, None);
        }
    }

    fn chain(&self, w: u32, h: u32) -> Result<IDXGISwapChain1> {
        unsafe {
            let factory: IDXGIFactory2 = self.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            factory.CreateSwapChainForComposition(&self.device, &desc, None)
        }
    }
}

struct Picture {
    size: (i32, i32),
    image: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
}

thread_local! {
    static SEEN: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static FINDER: RefCell<Option<Finder>> = const { RefCell::new(None) };
}

unsafe extern "system" fn taken(_: HWND, from: *mut core::ffi::c_void, head: MAGIMAGEHEADER, _: *mut core::ffi::c_void, _: MAGIMAGEHEADER, _: RECT, _: RECT, _: HRGN) -> BOOL {
    let (row, rows, stride) = (head.width as usize * 4, head.height as usize, head.stride as usize);
    if from.is_null() || stride < row {
        return false.into();
    }
    SEEN.with_borrow_mut(|v| {
        v.clear();
        v.reserve(row * rows);
        for y in 0..rows {
            v.extend_from_slice(unsafe { std::slice::from_raw_parts((from as *const u8).add(head.offset as usize + y * stride), row) });
        }
    });
    true.into()
}

struct Finder {
    host: HWND,
    glass: HWND,
    size: (i32, i32),
    hidden: Vec<isize>,
}

impl Drop for Finder {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.host) };
    }
}

impl Finder {
    fn new() -> Result<Self> {
        unsafe {
            let host = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Static"), w!("lumra lens"), WS_POPUP, 0, 0, 0, 0, None, None, None, None)?;
            let mut f = Self { host, glass: HWND::default(), size: (0, 0), hidden: Vec::new() };
            SetLayeredWindowAttributes(host, COLORREF(0), 255, LWA_ALPHA)?;
            f.glass = CreateWindowExW(WINDOW_EX_STYLE(0), WC_MAGNIFIERW, w!(""), WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, Some(host), None, None, None)?;
            Ok(f)
        }
    }

    fn look(r: RECT, above: Vec<isize>) -> Result<()> {
        FINDER.with_borrow_mut(|kept| {
            let mut finder = kept.take().map_or_else(Finder::new, Ok)?;
            finder.fit((r.right - r.left, r.bottom - r.top))?;
            if !finder.take(r, above) {
                return Err(E_FAIL.into());
            }
            *kept = Some(finder);
            Ok(())
        })
    }

    fn fit(&mut self, size: (i32, i32)) -> Result<()> {
        if self.size != size {
            unsafe {
                if self.size != (0, 0) {
                    MagSetImageScalingCallback(self.glass, None).ok()?;
                }
                SetWindowPos(self.glass, None, 0, 0, size.0, size.1, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE)?;
                MagSetImageScalingCallback(self.glass, Some(taken)).ok()?;
            }
            self.size = size;
        }
        Ok(())
    }

    fn take(&mut self, r: RECT, above: Vec<isize>) -> bool {
        unsafe {
            if above != self.hidden {
                let mut list: Vec<HWND> = above.iter().map(|h| HWND(*h as *mut _)).collect();
                if !MagSetWindowFilterList(self.glass, MW_FILTERMODE_EXCLUDE, list.len() as i32, list.as_mut_ptr()).as_bool() {
                    return false;
                }
                self.hidden = above;
            }
            SEEN.with_borrow_mut(Vec::clear);
            MagSetWindowSource(self.glass, r).as_bool() && SEEN.with_borrow(|v| v.len() == ((r.right - r.left) * (r.bottom - r.top) * 4) as usize)
        }
    }
}

pub fn above(glass: HWND, r: &RECT) -> Vec<isize> {
    let mut v = Vec::new();
    let mut h = unsafe { GetTopWindow(None) }.unwrap_or_default();
    while !h.is_invalid() && v.len() < 200 {
        let mut b = RECT::default();
        if h == glass || (unsafe { IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut b).is_ok() } && touches(&b, r)) {
            v.push(h.0 as isize);
        }
        if h == glass {
            break;
        }
        h = unsafe { GetWindow(h, GW_HWNDNEXT) }.unwrap_or_default();
    }
    v
}

struct Work {
    chain: IDXGISwapChain1,
    target: ID3D11RenderTargetView,
    size: (i32, i32),
    shot: RECT,
    data: Vec<u8>,
    picture: Option<Picture>,
    stale: bool,
    due: Instant,
    pace: Duration,
    drawn: u64,
    look: Option<Look>,
    dressed: Option<usize>,
}

fn dress(s: &Scene, on: bool) {
    let _ = s.sprite.SetIsVisible(on);
    for f in &s.frosted {
        let _ = f.SetIsVisible(!on);
    }
}

struct Now<'a> {
    look: Look,
    screen: RECT,
    dirty: &'a [RECT],
    moved: bool,
}

impl Work {
    fn new(b: &Brush, s: &Scene) -> Result<Self> {
        let (w, h) = s.shape.size;
        let chain = b.chain(w as u32, h as u32)?;
        let target = b.target(&unsafe { chain.GetBuffer(0)? })?;
        let surface = unsafe { s.comp.cast::<ICompositorInterop>()?.CreateCompositionSurfaceForSwapChain(&chain)? };
        let brush = s.comp.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        s.sprite.SetBrush(&brush)?;
        Ok(Self { chain, target, size: (w, h), shot: RECT::default(), data: Vec::new(), picture: None, stale: true, due: Instant::now(), pace: QUICK, drawn: 0, look: None, dressed: None })
    }

    fn look_behind(&mut self, b: &Brush, hwnd: HWND, r: RECT) -> Result<bool> {
        let size = (r.right - r.left, r.bottom - r.top);
        if self.picture.as_ref().is_none_or(|p| p.size != size) {
            self.picture = Some(b.picture(size.0 as u32, size.1 as u32)?);
            self.data.clear();
        }
        let Some(p) = &self.picture else { return Err(E_FAIL.into()) };
        Finder::look(r, above(hwnd, &r))?;
        self.stale = false;
        let changed = SEEN.with_borrow_mut(|v| {
            let other = *v != self.data;
            if other {
                std::mem::swap(v, &mut self.data);
            }
            other
        });
        if changed {
            b.fill(p, &self.data, size.0 as u32 * 4);
        }
        let other = changed || self.shot != r;
        self.shot = r;
        Ok(other)
    }

    fn step(&mut self, b: &Brush, s: &Scene, asked: u64, n: &Now) -> Result<()> {
        let Some(need) = needed(&s.shape, n.look.frost, &n.screen) else {
            if self.dressed.take().is_some() {
                dress(s, false);
            }
            self.drawn = asked;
            return Ok(());
        };
        if self.size != s.shape.size {
            *self = Self { dressed: self.dressed, ..Self::new(b, s)? };
        }
        let now = Instant::now();
        self.stale |= n.dirty.iter().any(|d| touches(d, &self.shot));
        let outside = !holds(&self.shot, &need);
        let mut redraw = self.drawn != asked || self.look != Some(n.look);
        if outside || (self.stale && now >= self.due) {
            let changed = self.look_behind(b, HWND(s.hwnd as *mut _), roomy(&need, grid(&s.shape, n.look.frost), &n.screen))?;
            self.pace = pace(self.pace, changed);
            self.due = now + self.pace;
            redraw |= changed;
        }
        let mut m = POINT::default();
        let _ = unsafe { GetCursorPos(&mut m) };
        let near = RECT { left: m.x - 300, top: m.y - 300, right: m.x + 300, bottom: m.y + 300 };
        redraw |= n.moved && touches(&near, &need);
        if !redraw {
            return Ok(());
        }
        let Some(p) = &self.picture else { return Err(E_FAIL.into()) };
        b.paint(&self.target, p, &facts(&s.shape, &n.look, &self.shot, (m.x, m.y)));
        unsafe { self.chain.Present(0, DXGI_PRESENT(0)).ok()? };
        if self.dressed != Some(s.frosted.len()) {
            self.dressed = Some(s.frosted.len());
            s.sprite.SetSize(Vector2 { X: self.size.0 as f32, Y: self.size.1 as f32 })?;
            dress(s, true);
        }
        self.drawn = asked;
        self.look = Some(n.look);
        Ok(())
    }

    fn waits(&self, now: Instant) -> Option<Duration> {
        self.stale.then(|| self.due.saturating_duration_since(now))
    }
}

fn screen() -> RECT {
    unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
    }
}

fn pause(wake: HANDLE, most: Option<Duration>) {
    unsafe {
        let ms = most.map_or(INFINITE, |d| d.as_millis().min(60_000) as u32 + 1);
        MsgWaitForMultipleObjects(Some(&[wake]), false, ms, QS_ALLINPUT);
        let mut m = MSG::default();
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&m);
        }
    }
}

fn draw() {
    let Some(h) = HUB.get() else { return };
    let wake = HANDLE(h.wake as *mut _);
    if !unsafe { MagInitialize() }.as_bool() {
        h.broken.store(true, Ordering::Relaxed);
        return;
    }
    let mut brush: Option<Brush> = None;
    let mut works: HashMap<isize, (Scene, Work)> = HashMap::new();
    let mut rest: Option<Instant> = None;
    let mut idle: Option<Instant> = None;
    let mut failures = 0;
    loop {
        let (look, covered, list, dirty, moved) = {
            let mut s = h.state();
            let list: Vec<(Scene, u64)> = s.told.iter().map(|t| (t.scene.clone(), t.asked)).collect();
            (s.look, s.covered, list, std::mem::take(&mut s.dirty), std::mem::take(&mut s.moved))
        };
        let now = Instant::now();
        rest = rest.filter(|r| now < *r);
        let left = until_rest(covered, list.len(), &mut idle, now);
        let resting = rest.is_some();
        works.retain(|id, (s, _)| {
            let keep = look.is_some() && !resting && list.iter().any(|(s, _)| s.hwnd == *id);
            if !keep {
                dress(s, false);
                let _ = s.sprite.SetBrush(None);
            }
            keep
        });
        let Some(look) = look.filter(|_| left != Some(Duration::ZERO)) else {
            brush = None;
            FINDER.set(None);
            h.ready.store(false, Ordering::Relaxed);
            let mut s = h.state();
            s.device = None;
            s.areas.clear();
            drop(s);
            h.drawn.notify_all();
            pause(wake, None);
            continue;
        };
        if resting {
            pause(wake, rest.map(|r| r.saturating_duration_since(now)));
            continue;
        }
        if brush.is_none() {
            brush = Brush::new(false).ok();
            h.state().device = brush.as_ref().map(|b| Shared(b.device.clone()));
            h.ready.store(brush.is_some(), Ordering::Relaxed);
            h.broken.store(brush.is_none(), Ordering::Relaxed);
        }
        let Some(b) = &brush else {
            rest = Some(now + AGAIN * 60);
            continue;
        };
        let n = Now { look, screen: screen(), dirty: &dirty, moved };
        let mut failed = false;
        for (s, asked) in &list {
            if let Entry::Vacant(e) = works.entry(s.hwnd)
                && let Ok(w) = Work::new(b, s)
            {
                e.insert((s.clone(), w));
            }
            failed |= !works.contains_key(&s.hwnd);
            if let Some((old, w)) = works.get_mut(&s.hwnd) {
                *old = s.clone();
                failed |= w.step(b, s, *asked, &n).is_err();
            }
        }
        if failed {
            brush = None;
            h.ready.store(false, Ordering::Relaxed);
            failures += 1;
            rest = Some(Instant::now() + rest_after(failures));
        } else if !works.is_empty() {
            failures = 0;
        }
        let mut s = h.state();
        for t in &mut s.told {
            if let Some((_, w)) = works.get(&t.scene.hwnd) {
                t.drawn = w.drawn;
            }
        }
        s.areas = works.values().map(|(_, w)| w.shot).collect();
        drop(s);
        h.drawn.notify_all();
        h.watch.notify_all();
        let now = Instant::now();
        pause(wake, works.values().filter_map(|(_, w)| w.waits(now)).chain(rest.map(|r| r.saturating_duration_since(now))).chain(left).min());
    }
}

fn our_screen(d: &ID3D11Device) -> Result<(IDXGIOutputDuplication, RECT)> {
    unsafe {
        let a = d.cast::<IDXGIDevice>()?.GetAdapter()?;
        let at = screens::here();
        let mut i = 0;
        loop {
            let o = a.EnumOutputs(i)?;
            let r = o.GetDesc()?.DesktopCoordinates;
            if r.left <= at.left && r.top <= at.top && r.right > at.left && r.bottom > at.top {
                return Ok((o.cast::<IDXGIOutput1>()?.DuplicateOutput(d)?, r));
            }
            i += 1;
        }
    }
}

fn changes(d: &IDXGIOutputDuplication, at: &RECT) -> Result<(Vec<RECT>, bool)> {
    unsafe {
        let (mut info, mut image) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
        d.AcquireNextFrame(500, &mut info, &mut image)?;
        let mut all = Vec::new();
        if info.LastPresentTime != 0 {
            let mut used = 0;
            let mut moves = vec![DXGI_OUTDUPL_MOVE_RECT::default(); info.TotalMetadataBufferSize as usize / size_of::<DXGI_OUTDUPL_MOVE_RECT>() + 1];
            let read = d.GetFrameMoveRects((moves.len() * size_of::<DXGI_OUTDUPL_MOVE_RECT>()) as u32, moves.as_mut_ptr(), &mut used);
            all.extend(moves.iter().take(used as usize / size_of::<DXGI_OUTDUPL_MOVE_RECT>()).map(|m| m.DestinationRect));
            let mut rects = vec![RECT::default(); info.TotalMetadataBufferSize as usize / size_of::<RECT>() + 1];
            let read = read.and_then(|_| d.GetFrameDirtyRects((rects.len() * size_of::<RECT>()) as u32, rects.as_mut_ptr(), &mut used));
            all.extend(rects.iter().take(used as usize / size_of::<RECT>()));
            if read.is_err() {
                all = vec![RECT { left: 0, top: 0, right: at.right - at.left, bottom: at.bottom - at.top }];
            }
        }
        d.ReleaseFrame()?;
        for r in &mut all {
            *r = RECT { left: r.left + at.left, top: r.top + at.top, right: r.right + at.left, bottom: r.bottom + at.top };
        }
        Ok((all, info.LastMouseUpdateTime != 0))
    }
}

fn watch() {
    let Some(h) = HUB.get() else { return };
    let mut eye: Option<(IDXGIOutputDuplication, RECT)> = None;
    loop {
        let device = {
            let mut s = h.state();
            while s.areas.is_empty() || s.device.is_none() {
                eye = None;
                s = h.watch.wait(s).unwrap_or_else(PoisonError::into_inner);
            }
            s.device.clone()
        };
        if eye.is_none() {
            eye = device.and_then(|d| our_screen(&d.0).ok());
        }
        let (dirty, moved) = match eye.as_ref().map(|(d, r)| changes(d, r)) {
            Some(Ok(found)) => found,
            Some(Err(e)) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
            _ => {
                eye = None;
                std::thread::sleep(AGAIN / 2);
                (h.state().areas.clone(), false)
            }
        };
        let mut s = h.state();
        let hit: Vec<RECT> = dirty.into_iter().filter(|d| s.areas.iter().any(|a| touches(a, d))).collect();
        if !hit.is_empty() || moved {
            s.moved |= moved;
            if s.dirty.len() < 256 {
                s.dirty.extend(hit);
            }
            drop(s);
            h.wake();
        } else {
            drop(s);
        }
        std::thread::sleep(QUICK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Look = Look { bend: 1.0, frost: 0.0, shine: 0.0 };

    fn shape(pieces: Vec<Piece>) -> Shape {
        Shape { at: (100, 200), size: (200, 120), pieces, tint: [0.0; 4], rim: 24.0, scale: 1.0, text: false }
    }
    fn piece(l: f32, t: f32, r: f32, b: f32) -> Piece {
        Piece { rect: D2D_RECT_F { left: l, top: t, right: r, bottom: b }, radius: 20.0 }
    }
    fn screen() -> RECT {
        RECT { left: 0, top: 0, right: 1000, bottom: 800 }
    }

    fn painted(s: &Shape, look: &Look, colour: impl Fn(i32, i32) -> [u8; 3]) -> Vec<[u8; 4]> {
        painted_from(RECT { left: 60, top: 160, right: 340, bottom: 360 }, s, look, colour)
    }
    fn painted_from(shot: RECT, s: &Shape, look: &Look, colour: impl Fn(i32, i32) -> [u8; 3]) -> Vec<[u8; 4]> {
        let b = Brush::new(true).unwrap();
        let (w, h) = (shot.right - shot.left, shot.bottom - shot.top);
        let data: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| { let [r, g, b] = colour(x + shot.left - s.at.0, y + shot.top - s.at.1); [b, g, r, 255] }).collect();
        let p = b.picture(w as u32, h as u32).unwrap();
        b.fill(&p, &data, w as u32 * 4);
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC { Width: s.size.0 as u32, Height: s.size.1 as u32, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default() };
            let (mut to, mut read) = (None, None);
            b.device.CreateTexture2D(&desc, None, Some(&mut to)).unwrap();
            b.device.CreateTexture2D(&D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..desc }, None, Some(&mut read)).unwrap();
            let (to, read) = (to.unwrap(), read.unwrap());
            b.context.ClearRenderTargetView(&b.target(&to).unwrap(), &[0.0; 4]);
            b.paint(&b.target(&to).unwrap(), &p, &facts(s, look, &shot, (-5000, -5000)));
            b.context.CopyResource(&read, &to);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            b.context.Map(&read, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            (0..s.size.1 as usize).flat_map(|y| std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize) as *const [u8; 4], s.size.0 as usize).to_vec()).collect()
        }
    }
    fn at(p: &[[u8; 4]], x: usize, y: usize) -> [u8; 4] {
        p[y * 200 + x]
    }
    fn stripes(x: i32, _: i32) -> [u8; 3] {
        let v = (x + 40).clamp(0, 255) as u8;
        [v, v, v]
    }

    #[test]
    fn the_middle_is_clear_and_the_edge_bends() {
        let s = shape(vec![piece(10.0, 10.0, 190.0, 110.0)]);
        let p = painted(&s, &LOOK, stripes);
        assert_eq!(at(&p, 2, 60), [0; 4], "nothing beside the glass");
        let middle = at(&p, 100, 60);
        assert!((middle[1] as i32 - 140).abs() <= 1 && middle[3] == 255, "{middle:?}");
        let edge = at(&p, 13, 60);
        assert!(edge[1] as i32 > 53 + 8, "the left edge shows what lies further right: {edge:?}");
        let flat = at(&painted(&s, &Look { bend: 0.0, ..LOOK }, stripes), 13, 60);
        assert!((flat[1] as i32 - 53).abs() <= 1, "{flat:?}");
    }

    #[test]
    fn frost_blurs_and_light_shines_on_the_edge() {
        let s = shape(vec![piece(10.0, 10.0, 190.0, 110.0)]);
        let half = |x: i32, _: i32| if x < 100 { [0; 3] } else { [255; 3] };
        let sharp = at(&painted(&s, &LOOK, half), 97, 60)[1];
        let soft = at(&painted(&s, &Look { frost: 1.0, ..LOOK }, half), 97, 60)[1];
        assert!(sharp < 5 && (60..190).contains(&soft), "{sharp} {soft}");
        let grey = |_: i32, _: i32| [60; 3];
        let lit = painted(&s, &Look { shine: 1.0, ..LOOK }, grey);
        assert!(at(&lit, 100, 11)[1] > at(&lit, 100, 60)[1] + 60);
    }

    #[test]
    fn text_stays_readable_on_a_bright_page() {
        let mut s = Shape { tint: [0.1, 0.1, 0.1, 0.2], ..shape(vec![piece(10.0, 10.0, 190.0, 110.0)]) };
        let white = |_: i32, _: i32| [255; 3];
        let dock = at(&painted(&s, &LOOK, white), 100, 60)[1];
        s.text = true;
        let menu = at(&painted(&s, &LOOK, white), 100, 60)[1];
        let night = at(&painted(&s, &LOOK, |_, _| [20; 3]), 100, 60)[1];
        assert!(dock > 190 && menu < 100 && night < 30, "{dock} {menu} {night}");
    }

    #[test]
    fn only_what_lies_behind_the_glass_is_read() {
        let s = shape(vec![piece(10.0, 10.0, 90.0, 50.0), piece(100.0, 60.0, 190.0, 110.0)]);
        let r = needed(&s, 0.0, &screen()).unwrap();
        assert_eq!(r, RECT { left: 98, top: 198, right: 302, bottom: 322 });
        assert_eq!(needed(&s, 1.0, &screen()).unwrap(), RECT { left: 46, top: 146, right: 354, bottom: 374 }, "strong blur reaches further");
        let wide = roomy(&r, 16, &screen());
        assert!(holds(&wide, &r) && wide == RECT { left: 0, top: 192, right: 384, bottom: 336 }, "{wide:?}");
        let tall = RECT { left: 20, top: 100, right: 90, bottom: 700 };
        assert_eq!(roomy(&tall, 16, &screen()), RECT { left: 16, top: 0, right: 96, bottom: 768 });
        assert_eq!(needed(&shape(vec![]), 0.5, &screen()), None);
        assert_eq!(needed(&Shape { at: (2000, 0), ..s }, 0.5, &screen()), None);
    }

    #[test]
    fn a_tight_strip_shows_the_same_picture_as_the_whole_screen() {
        let busy = |x: i32, y: i32| [(x * 7 + y * 3) as u8, if (x / 9 + y / 7) % 2 == 0 { 230 } else { 25 }, (x * x / 40 + y * 5) as u8];
        for (frost, scale, text) in [(0.0, 1.0, false), (0.42, 1.0, false), (0.42, 1.5, false), (0.42, 1.5, true), (0.7, 1.5, false), (1.0, 1.5, false)] {
            let look = Look { frost, bend: 1.0, shine: 1.0 };
            let s = Shape { at: (137, 411), size: (700, 130), tint: [0.2, 0.2, 0.2, 0.2], scale, text, ..shape(vec![piece(30.0, 30.0, 670.0, 100.0)]) };
            let all = RECT { left: 0, top: 0, right: 1024, bottom: 1024 };
            let tight = roomy(&needed(&s, frost, &all).unwrap(), grid(&s, frost), &all);
            let (a, b) = (painted_from(all, &s, &look, busy), painted_from(tight, &s, &look, busy));
            let most = a.iter().zip(&b).flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b))).max().unwrap();
            assert!(most <= 2, "frost {frost}, scale {scale}, text {text}: {most} of 255 off");
        }
    }

    #[test]
    fn memory_is_given_back_only_after_a_while_in_full_screen() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut idle = None;
        assert_eq!(until_rest(false, 0, &mut idle, at(0)), None, "a dock that hides by itself comes back at once");
        assert_eq!(until_rest(true, 1, &mut idle, at(1)), None, "a menu over a film");
        assert_eq!(until_rest(true, 0, &mut idle, at(2)), Some(PATIENCE));
        assert_eq!(until_rest(true, 0, &mut idle, at(5)), Some(PATIENCE - Duration::from_secs(3)));
        assert_eq!(until_rest(true, 0, &mut idle, at(60)), Some(Duration::ZERO));
        assert_eq!(until_rest(false, 0, &mut idle, at(61)), None);
        assert_eq!(until_rest(true, 0, &mut idle, at(62)), Some(PATIENCE), "the next film starts anew");
    }

    #[test]
    fn a_still_picture_is_looked_at_less_often() {
        let calm = (0..6).fold(QUICK, |p, _| pace(p, false));
        assert_eq!((pace(QUICK, false), calm, pace(calm, true)), (QUICK * 2, SLOW, QUICK));
    }

    #[test]
    fn a_menu_that_opens_again_at_once_is_drawn_again() {
        std::thread::spawn(|| {
            let c = crate::glass::Compose::new().unwrap();
            let scene = |x: f32| Scene { hwnd: 7, shape: shape(vec![piece(x, 10.0, 90.0, 50.0)]), comp: c.comp.clone(), sprite: c.comp.CreateSpriteVisual().unwrap(), frosted: vec![] };
            let mut s = State::default();
            assert!(s.put(scene(10.0)) && !s.put(scene(10.0)), "the same glass is not news");
            let first = s.told[0].asked;
            assert!(s.drop_scene(7) && !s.drop_scene(7));
            assert!(s.put(scene(20.0)) && s.told[0].asked > first && s.told.len() == 1);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_failure_is_tried_again_soon_and_then_less_often() {
        assert_eq!([1, 2, 3, 4, 9].map(|n| rest_after(n).as_secs()), [1, 2, 4, 8, 8]);
    }

    #[test]
    fn the_shader_and_the_program_agree() {
        assert_eq!((size_of::<Facts>(), size_of::<Facts>() % 16), (80 + 2 * 16 * MOST, 0));
    }
}
