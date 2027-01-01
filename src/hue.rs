use crate::{
    app::{self, App},
    gfx::rgba,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

pub const NAMES: [(&str, &str); 8] =
    [("neutral", "Neutral"), ("blue", "Blue"), ("purple", "Purple"), ("pink", "Pink"), ("red", "Red"), ("orange", "Orange"), ("yellow", "Yellow"), ("green", "Green")];

#[derive(Clone, Copy)]
pub struct Hue {
    pub select: D2D1_COLOR_F,
    pub select_ink: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_ink: D2D1_COLOR_F,
    pub switch: D2D1_COLOR_F,
}

impl Hue {
    pub fn marked(&self, light: bool) -> D2D1_COLOR_F {
        if self.select.a < 1.0 { faded(self.select, 0.30) } else { faded(self.accent, if light { 0.28 } else { 0.55 }) }
    }
}

pub fn now(light: bool) -> Hue {
    if app::ready() { of(&app::app().cfg().s("look.accent", "neutral"), light) } else { of("neutral", light) }
}

pub fn faded(c: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { a, ..c }
}

pub fn named(name: &str) -> Option<D2D1_COLOR_F> {
    Some(match name {
        "blue" => rgba(0.0, 0.48, 1.0, 1.0),
        "purple" => rgba(0.58, 0.32, 0.80, 1.0),
        "pink" => rgba(0.91, 0.25, 0.53, 1.0),
        "red" => rgba(0.88, 0.22, 0.24, 1.0),
        "orange" => rgba(0.89, 0.42, 0.07, 1.0),
        "yellow" => rgba(0.98, 0.78, 0.16, 1.0),
        "green" => rgba(0.20, 0.58, 0.24, 1.0),
        _ => return None,
    })
}

fn of(name: &str, light: bool) -> Hue {
    let Some(colour) = named(name) else {
        let (accent, accent_ink) = if light { (rgba(0.30, 0.30, 0.33, 1.0), rgba(1.0, 1.0, 1.0, 1.0)) } else { (rgba(0.91, 0.91, 0.93, 1.0), rgba(0.0, 0.0, 0.0, 0.88)) };
        return Hue { select: App::ink_on(light, if light { 0.13 } else { 0.18 }), select_ink: App::ink_on(light, 1.0), accent, accent_ink, switch: rgba(0.20, 0.72, 0.35, 1.0) };
    };
    let ink = if name == "yellow" { rgba(0.0, 0.0, 0.0, 0.88) } else { rgba(1.0, 1.0, 1.0, 1.0) };
    Hue { select: colour, select_ink: ink, accent: colour, accent_ink: ink, switch: colour }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bright(c: D2D1_COLOR_F) -> f32 {
        let l = |v: f32| if v <= 0.04 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * l(c.r) + 0.7152 * l(c.g) + 0.0722 * l(c.b)
    }

    #[test]
    fn words_can_be_read_on_every_colour() {
        for (name, _) in NAMES {
            for light in [false, true] {
                let h = of(name, light);
                let (a, b) = (bright(h.accent), bright(h.accent_ink));
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(contrast > 3.0, "{name} {light}: {contrast}");
            }
        }
    }

    #[test]
    fn nothing_is_blue_until_someone_chooses_it() {
        for light in [false, true] {
            let h = of("neutral", light);
            for c in [h.select, h.accent, h.switch] {
                assert!(c.b - c.r.max(c.g) < 0.05);
            }
            assert_eq!(of("something else", light).accent, h.accent);
        }
    }
}
