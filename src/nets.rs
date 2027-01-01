//! The Wi-Fi list in Control Center: the networks nearby, joining one that Windows already knows, and how the list looks.
//! A new network with a password goes through Windows' own list, so Lumra never sees a Wi-Fi password.
use crate::{
    gfx::*,
    signs::{Sign, sign},
};
use windows::{
    Win32::{
        Foundation::{ERROR_ACCESS_DENIED, HANDLE},
        Graphics::Direct2D::{Common::*, *},
        NetworkManagement::WiFi::*,
    },
    core::*,
};
use windows_numerics::Vector2;

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Near {
    pub name: String,
    pub profile: String, // empty for a network that Windows does not know yet
    pub signal: u32,     // 0 to 100
    pub locked: bool,
    pub here: bool, // in use now
    pub adapter: GUID,
}

/// What Windows says about the networks nearby.
#[derive(Clone, PartialEq, Default, Debug)]
pub enum Around {
    #[default]
    Unknown,
    /// Windows' Location setting does not let programs see networks.
    Blocked,
    Seen(Vec<Near>),
}

struct Wlan(HANDLE);
impl Wlan {
    fn open() -> Option<Self> {
        let (mut version, mut h) = (0, HANDLE::default());
        unsafe { (WlanOpenHandle(2, None, &mut version, &mut h) == 0).then_some(Self(h)) }
    }
    fn adapters(&self) -> Vec<GUID> {
        unsafe {
            let mut p = std::ptr::null_mut();
            if WlanEnumInterfaces(self.0, None, &mut p) != 0 {
                return vec![];
            }
            let v = std::slice::from_raw_parts((*p).InterfaceInfo.as_ptr(), (*p).dwNumberOfItems as usize).iter().map(|i| i.InterfaceGuid).collect();
            WlanFreeMemory(p as _);
            v
        }
    }
}
impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.0, None) };
    }
}

/// The name of a network is bytes that anybody nearby can choose, so nothing in it may move or hide other text.
fn clean(b: &[u8]) -> String {
    let odd = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    String::from_utf8_lossy(b).chars().filter(|c| !odd(*c)).collect::<String>().trim().into()
}

/// One entry for each name, in an order that does not change with the signal: the one in use, the known ones, the others.
fn tidy(all: Vec<Near>) -> Vec<Near> {
    let mut v: Vec<Near> = vec![];
    for n in all.into_iter().filter(|n| !n.name.is_empty()) {
        match v.iter_mut().find(|o| o.name == n.name) {
            Some(o) => {
                let signal = o.signal.max(n.signal);
                if (n.here, !n.profile.is_empty()) > (o.here, !o.profile.is_empty()) {
                    *o = n;
                }
                o.signal = signal;
            }
            None => v.push(n),
        }
    }
    v.sort_by_cached_key(|n| (!n.here, n.profile.is_empty(), n.name.to_lowercase(), n.name.clone()));
    v
}

/// Reads the list that Windows has. `scan` also asks for a new look around, which shows in the next lists.
pub fn around(scan: bool) -> Around {
    if let Some(v) = made_up() {
        return Around::Seen(tidy(v));
    }
    let Some(w) = Wlan::open() else { return Around::Unknown };
    let mut all = vec![];
    for adapter in w.adapters() {
        unsafe {
            if scan {
                WlanScan(w.0, &adapter, None, None, None);
            }
            let mut p = std::ptr::null_mut();
            match WlanGetAvailableNetworkList(w.0, &adapter, 0, None, &mut p) {
                0 => {}
                e if e == ERROR_ACCESS_DENIED.0 => return Around::Blocked,
                _ => continue,
            }
            for n in std::slice::from_raw_parts((*p).Network.as_ptr(), (*p).dwNumberOfItems as usize) {
                all.push(Near {
                    name: clean(&n.dot11Ssid.ucSSID[..(n.dot11Ssid.uSSIDLength as usize).min(32)]),
                    profile: from_wide(&n.strProfileName),
                    signal: n.wlanSignalQuality,
                    locked: n.bSecurityEnabled.as_bool(),
                    here: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    adapter,
                });
            }
            WlanFreeMemory(p as _);
        }
    }
    Around::Seen(tidy(all))
}

fn from_wide(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())])
}

/// Asks Windows to join a network that it knows. The answer only says whether it tries.
pub fn join(n: &Near) -> bool {
    // A copy with its own settings folder is a test: it only writes down what it would have done.
    if std::env::var_os("LUMRA_CONFIG").is_some() {
        return std::fs::write(crate::cfg::dir().join("wifi.txt"), &n.profile).is_ok();
    }
    let Some(w) = Wlan::open() else { return false };
    let name = HSTRING::from(&n.profile);
    let p = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: PCWSTR(name.as_ptr()), dot11BssType: dot11_BSS_type_any, ..Default::default() };
    unsafe { WlanConnect(w.0, &n.adapter, &p, None) == 0 }
}

/// Networks for the tests, one per line: name, signal, then any of the words known, locked and here.
fn made_up() -> Option<Vec<Near>> {
    std::env::var_os("LUMRA_CONFIG")?;
    Some(parse(&std::fs::read_to_string(crate::cfg::dir().join("networks.txt")).ok()?))
}
fn parse(t: &str) -> Vec<Near> {
    t.lines()
        .filter_map(|l| {
            let mut p = l.split('|');
            let (name, signal, words) = (p.next()?, p.next()?.trim().parse().ok()?, p.next().unwrap_or_default());
            let has = |w| words.split_whitespace().any(|x| x == w);
            Some(Near { name: name.into(), profile: if has("known") { name.into() } else { String::new() }, signal, locked: has("locked"), here: has("here"), ..Default::default() })
        })
        .collect()
}

/// The places in the list that can be clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spot {
    Back,
    Switch,
    Net(usize),
    Location,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Line {
    Head(&'static str),
    Net(usize),
    Note(&'static str),
    Allow,
}

/// Everything that the list shows.
pub struct List<'a> {
    pub on: Option<bool>,
    pub around: &'a Around,
    pub first: usize, // the first line, after scrolling
    pub joining: Option<&'a str>,
    pub failed: Option<&'a str>,
}

const TOP: f32 = 46.0;
const HEAD: f32 = 25.0;
const ROW: f32 = 36.0;
const MOST: f32 = 340.0; // of the lines together
const END: f32 = 46.0;

impl List<'_> {
    fn lines(&self) -> Vec<Line> {
        if self.on != Some(true) {
            return vec![Line::Note("Wi-Fi is off")];
        }
        let v = match self.around {
            Around::Unknown => return vec![Line::Note("Looking for networks...")],
            Around::Blocked => return vec![Line::Note("Windows hides them while Location is off"), Line::Allow],
            Around::Seen(v) if v.is_empty() => return vec![Line::Note("No networks found")],
            Around::Seen(v) => v,
        };
        let known = v.iter().filter(|n| !n.profile.is_empty() || n.here).count();
        let mut l = vec![];
        if known > 0 {
            l.push(Line::Head(if known == 1 { "Known Network" } else { "Known Networks" }));
            l.extend((0..known).map(Line::Net));
        }
        if known < v.len() {
            l.push(Line::Head("Other Networks"));
            l.extend((known..v.len()).map(Line::Net));
        }
        l
    }
    fn high(l: &Line) -> f32 {
        if matches!(l, Line::Head(_)) { HEAD } else { ROW }
    }
    /// How far the list can be scrolled, in lines.
    pub fn end(&self) -> usize {
        let (l, mut h) = (self.lines(), 0.0);
        l.len() - l.iter().rev().take_while(|l| { h += Self::high(l); h <= MOST }).count()
    }
    /// The lines on the screen and their places, before scaling.
    fn places(&self, w: f32) -> Vec<(Line, D2D_RECT_F)> {
        let mut y = TOP;
        let mut v = vec![];
        for l in self.lines().into_iter().skip(self.first.min(self.end())) {
            let h = Self::high(&l);
            if y + h > TOP + MOST {
                break;
            }
            v.push((l, rect(6.0, y, w - 6.0, y + h)));
            y += h;
        }
        v
    }
    /// What can be clicked, and the height of the list.
    pub fn layout(&self, w: f32) -> (Vec<(Spot, D2D_RECT_F)>, f32) {
        let mut v = vec![(Spot::Back, rect(6.0, 6.0, w - 66.0, TOP - 4.0))];
        if self.on.is_some() {
            v.push((Spot::Switch, rect(w - 62.0, 6.0, w - 8.0, TOP - 4.0)));
        }
        let lines = self.places(w);
        let end = lines.last().map_or(TOP, |l| l.1.bottom);
        v.extend(lines.into_iter().filter_map(|(l, r)| match l {
            Line::Net(i) => Some((Spot::Net(i), r)),
            Line::Allow => Some((Spot::Location, r)),
            _ => None,
        }));
        v.push((Spot::Settings, rect(6.0, end + 9.0, w - 6.0, end + END - 6.0)));
        (v, end + END)
    }

    /// Draws the list on its glass. `s` is the scale of the screen.
    pub fn draw(&self, rt: &ID2D1RenderTarget, g: &Gfx, w: f32, s: f32, light: bool, hover: Option<Spot>, focus: Option<Spot>) -> Result<()> {
        let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
        let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: big(r), radiusX: k * s, radiusY: k * s };
        let circle = |x: f32, y: f32, r: f32| D2D1_ELLIPSE { point: Vector2 { X: x * s, Y: y * s }, radiusX: r * s, radiusY: r * s };
        let of = |a| crate::app::App::ink_on(light, a);
        let (ink, soft, faint, off, warm) = (brush(rt, of(1.0))?, brush(rt, of(0.70))?, brush(rt, of(0.30))?, brush(rt, of(0.15))?, brush(rt, of(0.09))?);
        let hue = crate::hue::now(light);
        let (white, accent, on_accent, switch) = (brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?, brush(rt, hue.accent)?, brush(rt, hue.accent_ink)?, brush(rt, hue.switch)?);
        let (title, name, small, head) = (g.font_cut(14.0 * s, 600)?, g.font_cut(13.0 * s, 500)?, g.font_cut(11.5 * s, 500)?, g.font_cut(11.5 * s, 600)?);
        let (spots, _) = self.layout(w);
        let at = |p: Spot| spots.iter().find(|i| i.0 == p).map(|i| i.1);
        unsafe {
            if let Some(r) = hover.filter(|h| *h != Spot::Switch).and_then(at) {
                rt.FillRoundedRectangle(&round(r, 10.0), &warm);
            }
            // The way back, the title and the switch
            let y = (6.0 + TOP - 4.0) / 2.0;
            let line = |a: (f32, f32), b: (f32, f32)| rt.DrawLine(Vector2 { X: a.0 * s, Y: a.1 * s }, Vector2 { X: b.0 * s, Y: b.1 * s }, &ink, 1.8 * s, None);
            line((22.0, y - 5.0), (17.0, y + 0.3));
            line((22.0, y + 5.0), (17.0, y - 0.3));
            text(rt, &title, "Wi-Fi", big(rect(33.0, y - 11.0, w - 70.0, y + 11.0)), &ink, Align::Left);
            if let (Some(on), Some(r)) = (self.on, at(Spot::Switch)) {
                let (l, t) = (r.right - 48.0, y - 11.0);
                rt.FillRoundedRectangle(&round(rect(l, t, l + 40.0, t + 22.0), 11.0), if on { &switch } else { &off });
                let k = if on { l + 40.0 - 11.0 } else { l + 11.0 };
                rt.FillEllipse(&circle(k, y + 0.6, 9.4), &brush(rt, rgba(0.0, 0.0, 0.0, 0.16))?);
                rt.FillEllipse(&circle(k, y, 9.0), &white);
            }
            for (l, r) in self.places(w) {
                let y = (r.top + r.bottom) / 2.0;
                match l {
                    Line::Head(t) => text(rt, &head, t, big(rect(17.0, r.top + 3.0, r.right - 8.0, r.bottom)), &soft, Align::Left),
                    Line::Note(t) => text(rt, &name, t, big(rect(12.0, r.top, w - 12.0, r.bottom)), &soft, Align::Center),
                    Line::Allow => text(rt, &name, "Open Location Settings...", big(r), &ink, Align::Center),
                    Line::Net(i) => {
                        let Around::Seen(v) = self.around else { continue };
                        let n = &v[i];
                        let busy = self.joining == Some(&n.name);
                        rt.FillEllipse(&circle(29.0, y, 13.0), if n.here { &accent } else { &off });
                        let icon = big(rect(16.0, y - 13.0, 42.0, y + 13.0));
                        if n.here {
                            sign(rt, Sign::Wifi, icon, 14.5 * s, &on_accent)?;
                        } else {
                            sign(rt, Sign::Wifi, icon, 14.5 * s, &faint)?;
                            sign(rt, Sign::Waves(waves(n.signal)), icon, 14.5 * s, &ink)?;
                        }
                        let more = match () {
                            _ if busy && !n.here => "Connecting...",
                            _ if n.here => "Connected",
                            _ if self.failed == Some(&n.name) => "Could not connect",
                            _ => "",
                        };
                        let up = if more.is_empty() { 0.0 } else { 7.5 };
                        let right = r.right - if n.locked { 34.0 } else { 12.0 };
                        text(rt, &name, &n.name, big(rect(51.0, y - 10.0 - up, right, y + 10.0 - up)), &ink, Align::Left);
                        text(rt, &small, more, big(rect(51.0, y - 1.0, right, y + 16.0)), &soft, Align::Left);
                        if n.locked {
                            sign(rt, Sign::Lock, big(rect(r.right - 28.0, y - 8.0, r.right - 12.0, y + 8.0)), 12.5 * s, &soft)?;
                        }
                    }
                }
            }
            if let Some(r) = at(Spot::Settings) {
                rt.FillRectangle(&big(rect(17.0, r.top - 5.0, w - 17.0, r.top - 4.0)), &off);
                text(rt, &name, "Wi-Fi Settings...", big(rect(17.0, r.top, r.right - 10.0, r.bottom)), &ink, Align::Left);
            }
            if let Some(r) = focus.and_then(at) {
                rt.DrawRoundedRectangle(&round(rect(r.left + 1.0, r.top + 1.0, r.right - 1.0, r.bottom - 1.0), 9.0), &accent, 2.0 * s, None);
            }
        }
        Ok(())
    }
}

/// How many of the three parts of the Wi-Fi symbol are filled.
fn waves(signal: u32) -> u8 {
    1 + (signal >= 35) as u8 + (signal >= 67) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 292.0;
    fn some() -> Around {
        Around::Seen(tidy(parse("Studio|88|known locked here\nHome 5G|64|known locked\nLibrary|50|\nCoffee Corner Guest With A Long Name|30|\nNeighbour|71|locked\nHome 5G|80|locked\n|90|locked")))
    }
    fn list(around: &Around) -> List<'_> {
        List { on: Some(true), around, first: 0, joining: None, failed: None }
    }

    #[test]
    fn one_line_for_each_name() {
        let Around::Seen(v) = some() else { panic!() };
        assert_eq!(v.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["Studio", "Home 5G", "Coffee Corner Guest With A Long Name", "Library", "Neighbour"]);
        assert_eq!((v[1].profile.as_str(), v[1].signal), ("Home 5G", 80), "the known one stays, with the better signal");
    }

    /// What Windows says on this PC, without any names: cargo test windows_answers -- --ignored --nocapture
    #[test]
    #[ignore]
    fn windows_answers() {
        let start = std::time::Instant::now();
        match around(true) {
            Around::Seen(v) => println!("{} networks, {} known, {} in use, after {} ms", v.len(), v.iter().filter(|n| !n.profile.is_empty()).count(), v.iter().filter(|n| n.here).count(), start.elapsed().as_millis()),
            a => println!("{a:?}"),
        }
    }

    #[test]
    fn names_cannot_play_tricks() {
        assert_eq!(clean("Caf\u{e9}\u{202e}\n\0 ".as_bytes()), "Caf\u{e9}");
        assert_eq!(clean(&[0xff, b'a']), "\u{fffd}a");
        assert_eq!(clean(b"\0\0"), "");
    }

    #[test]
    fn lines_stay_inside_and_apart() {
        let many = Around::Seen(tidy(parse(&(0..40).map(|i| format!("N{i}|{i}|{}\n", if i < 7 { "known" } else { "" })).collect::<String>())));
        for a in [&some(), &many, &Around::Blocked, &Around::Unknown, &Around::Seen(vec![])] {
            let mut l = list(a);
            for on in [Some(true), Some(false), None] {
                l.on = on;
                for first in 0..=l.end() + 1 {
                    l.first = first;
                    let (v, h) = l.layout(W);
                    assert!(h <= TOP + MOST + END);
                    for (i, (p, r)) in v.iter().enumerate() {
                        assert!(r.left >= 0.0 && r.right <= W && r.bottom <= h && r.top < r.bottom, "{p:?} is outside");
                        assert!(v[i + 1..].iter().all(|(_, o)| r.right <= o.left || o.right <= r.left || r.bottom <= o.top || o.bottom <= r.top));
                    }
                }
            }
        }
        // Scrolling to the end shows the last network, and every one can be reached.
        let mut l = list(&many);
        let mut seen = std::collections::HashSet::new();
        for first in 0..=l.end() {
            l.first = first;
            seen.extend(l.layout(W).0.into_iter().filter_map(|p| if let Spot::Net(i) = p.0 { Some(i) } else { None }));
        }
        assert_eq!(seen.len(), 40);
    }

    /// With LUMRA_NETS set, pictures of the list are written there (PPM): light and dark, and each state.
    #[test]
    fn every_state_can_be_drawn() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let some = some();
        let s = 1.25;
        let mut states = vec![];
        for (around, on, joining, failed, hover) in [
            (&some, Some(true), None, None, Some(Spot::Net(1))),
            (&some, Some(true), Some("Home 5G"), Some("Library"), None),
            (&Around::Blocked, Some(true), None, None, Some(Spot::Location)),
            (&some, Some(false), None, None, Some(Spot::Back)),
        ] {
            states.push((List { on, around, first: 0, joining, failed }, hover));
        }
        let (w, h) = ((W * s) as i32 + 20, 480);
        let pic = g
            .sprite(w * 4, h * 2, |rt| unsafe {
                for (row, light) in [true, false].into_iter().enumerate() {
                    for (i, (l, hover)) in states.iter().enumerate() {
                        let (x, y) = ((i as i32 * w) as f32, (row as i32 * h) as f32);
                        rt.SetTransform(&windows_numerics::Matrix3x2::translation(x, y));
                        rt.FillRectangle(&rect(0.0, 0.0, w as f32, h as f32), &brush(rt, if light { rgba(0.55, 0.62, 0.72, 1.0) } else { rgba(0.10, 0.12, 0.20, 1.0) })?);
                        let high = l.layout(W).1;
                        let k = 24.0 * s;
                        rt.SetTransform(&windows_numerics::Matrix3x2::translation(x + 10.0, y + 10.0));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, W * s, high * s), radiusX: k, radiusY: k }, &brush(rt, if light { rgba(0.96, 0.96, 0.98, 0.49) } else { rgba(0.12, 0.12, 0.13, 0.49) })?);
                        panel_edge(rt, W * s, high * s, k, light)?;
                        l.draw(rt, &g, W, s, light, *hover, None)?;
                    }
                }
                Ok(())
            })
            .unwrap();
        assert!(pic.pixels().iter().any(|p| *p != 0));
        if let Some(p) = std::env::var_os("LUMRA_NETS") {
            let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
            out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(p, out).unwrap();
        }
    }
}
