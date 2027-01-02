//! The settings window, a program of its own (see own.rs). It changes the same text file that can be edited by hand.
use crate::{
    app::app,
    apps,
    ask::{self, Question},
    cfg::{self, Cfg},
    field::{Did, Field},
    folder,
    game,
    gfx::*,
    icons, leave, lock,
    menu::{At, Item},
    own::{self, CORNER, Frame, Inside, SETTINGS, WELCOME},
    sets,
    side::SIDES,
    signs::{Sign, sign},
    update::{self, State},
    walls::{self, Shots},
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
        System::DataExchange::COPYDATASTRUCT,
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Vector2;

pub const WALLPAPER: usize = 2;
pub const DOCK: usize = 4;
pub const BAR: usize = 6;
pub const ISLAND: usize = 7;
pub const FILES: usize = 9;
pub const LUMRA: usize = 16;
const NEWS: u32 = WM_APP + 21; // a thread of ours has asked or downloaded something

struct Slide {
    from: f32,
    to: f32,
    step: f32,
    usual: f32,
    ends: (&'static str, &'static str),
    say: fn(f32) -> String,
}

enum Kind {
    /// Three small pictures: like Windows, light, dark.
    Looks,
    Switch(bool),
    Slide(Slide),
    /// The usual value, then each value with its name.
    Pick(&'static str, &'static [(&'static str, &'static str)]),
    /// The picture on the desktop now, and a button for another one.
    Wall,
    /// All pictures to choose from.
    Grid,
    /// Programs, chosen from the ones that are running.
    Programs,
    Folders,
    Several(&'static [(&'static str, &'static str)]),
    Ready,
    /// Which version this is, and a button for what is new in it.
    About,
    /// Whether there is a newer version, and a button that looks for it and then installs it.
    Updates,
    /// A button that uninstalls. With true it deletes the settings too.
    Leave(&'static str, bool),
}
use Kind::*;

struct Row {
    key: &'static str,
    label: &'static str,
    note: &'static str,
    kind: Kind,
    needs: &'static str, // a switch that has to be on for this to matter
}

const fn row(key: &'static str, label: &'static str, kind: Kind) -> Row {
    Row { key, label, note: "", kind, needs: "" }
}
const fn under(needs: &'static str, row: Row) -> Row {
    Row { needs, ..row }
}
const fn noted(note: &'static str, row: Row) -> Row {
    Row { note, ..row }
}
const fn slide(from: f32, to: f32, step: f32, usual: f32, ends: (&'static str, &'static str), say: fn(f32) -> String) -> Kind {
    Slide(self::Slide { from, to, step, usual, ends, say })
}

struct Page {
    name: &'static str,
    sign: Sign,
    colour: [f32; 3],
    groups: &'static [&'static [Row]],
}

fn plain(v: f32) -> String {
    format!("{v:.0}")
}
fn share(v: f32) -> String {
    match (v * 100.0).round() as i32 {
        0 => "Clear".into(),
        100 => "Tinted".into(),
        p => format!("{p}%"),
    }
}
fn percent(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}
fn growth(v: f32) -> String {
    if v < 1.01 { "Off".into() } else { format!("{:.0}%", v * 100.0) }
}
fn seconds(v: f32) -> String {
    match v as i32 {
        0 => "None".into(),
        1 => "1 second".into(),
        n => format!("{n} seconds"),
    }
}
fn wait(v: f32) -> String {
    if v < 1.0 { "At once".into() } else { format!("{:.2} seconds", v / 1000.0) }
}

const LOOKS: [(&str, &str); 3] = [("auto", "Like Windows"), ("light", "Light"), ("dark", "Dark")];

const IN_A_CORNER: &[(&str, &str)] = &[("", "Nothing"), ("windows", "All windows"), ("desktop", "Desktop"), ("lock", "Lock")];

const ON_SCREENS: &[(&str, &str)] = &[("all", "Every screen"), ("main", "Main screen"), ("2", "Screen 2"), ("3", "Screen 3"), ("4", "Screen 4")];

static PAGES: [Page; 17] = [
    Page {
        name: "Appearance",
        sign: Sign::Halves,
        colour: [0.13, 0.13, 0.15],
        groups: &[
            &[row("look.theme", "Appearance", Looks)],
            &[noted("Glass, sizes and corners in one go", row("", "Ready-made look", Ready))],
            &[
                row("look.accent", "Accent colour", Pick("neutral", &crate::hue::NAMES)),
                row("look.corner", "Corners", slide(0.0, 40.0, 1.0, 20.0, ("Square", "Round"), plain)),
                row("look.font", "Font", Pick("Inter", &[("Inter", "Inter"), ("Segoe UI Variable Text", "Segoe UI"), ("Bahnschrift", "Bahnschrift"), ("Calibri", "Calibri"), ("Verdana", "Verdana")])),
            ],
        ],
    },
    Page {
        name: "Glass",
        sign: Sign::Drop(true),
        colour: [0.45, 0.46, 0.50],
        groups: &[
            &[
                row("look.style", "Style", Pick("liquid", &[("liquid", "Liquid"), ("frosted", "Frosted"), ("solid", "Solid")])),
                Row { key: "look.battery", label: "Liquid glass on battery too", note: "Frosted saves power", kind: Switch(false), needs: "" },
            ],
            &[
                row("look.bend", "Bending at the edge", slide(0.0, 1.5, 0.05, 1.0, ("Flat", "Strong"), percent)),
                row("look.blur", "Blur", slide(0.0, 1.0, 0.02, 0.42, ("Sharp", "Soft"), percent)),
                row("look.shine", "Light on the edge", slide(0.0, 1.5, 0.05, 1.0, ("None", "Bright"), percent)),
                row("look.glass", "Tint", slide(0.0, 1.0, 0.01, 0.35, ("Clear", "Tinted"), share)),
            ],
        ],
    },
    Page { name: "Wallpaper", sign: Sign::Picture, colour: [0.20, 0.60, 0.95], groups: &[&[row("", "", Wall)], &[row("", "", Grid)]] },
    Page {
        name: "Desktop",
        sign: Sign::Windows,
        colour: [0.95, 0.55, 0.15],
        groups: &[
            &[noted("With Shift, Windows' own", row("desktop.menu", "Right-click on the desktop opens Lumra's menu", Switch(true)))],
            &[noted("It moves every second, so it uses a little more power", row("widgets.seconds", "Second hand on the clock widget", Switch(false)))],
        ],
    },
    Page {
        name: "Dock",
        sign: Sign::Dock,
        colour: [0.13, 0.13, 0.15],
        groups: &[
            &[noted("Without it there is the Windows taskbar", row("dock.enabled", "Dock", Switch(true)))],
            &[
                under("dock.enabled", row("dock.size", "Size", slide(24.0, 96.0, 1.0, 40.0, ("Small", "Large"), plain))),
                under("dock.enabled", row("dock.magnify", "Magnification", slide(1.0, 2.2, 0.05, 1.5, ("Off", "Large"), growth))),
                under("dock.enabled", row("dock.gap", "Space to the edge", slide(0.0, 40.0, 1.0, 6.0, ("None", "Large"), plain))),
            ],
            &[
                under("dock.enabled", row("dock.side", "Position on screen", Pick("bottom", &SIDES))),
                under("dock.enabled", row("dock.minimize", "Minimize windows using", Pick("genie", &[("genie", "Genie Effect"), ("scale", "Scale Effect")]))),
                under("dock.enabled", row("dock.autohide", "Automatically hide and show the Dock", Switch(false))),
                Row { key: "dock.autohide_delay", label: "Wait before showing", note: "", kind: slide(0.0, 1000.0, 50.0, 100.0, ("At once", "1 second"), wait), needs: "dock.autohide" },
            ],
            &[
                under("dock.enabled", row("dock.badges", "Number of new notifications on icons", Switch(true))),
                under("dock.enabled", row("dock.icon_plates", "Same tile behind every icon", Switch(true))),
                under("dock.enabled", row("dock.hide_windows_taskbar", "Hide the Windows taskbar", Switch(true))),
            ],
        ],
    },
    Page {
        name: "Dock Apps",
        sign: Sign::Dock,
        colour: [0.20, 0.60, 0.95],
        groups: &[
            &[
                Row { key: "dock.apps", label: "Apps in the Dock", note: "Pin an app in Windows and it is here too", kind: Pick("taskbar", &[("taskbar", "Same as the taskbar"), ("own", "My own")]), needs: "dock.enabled" },
            ],
            &[
                Row { key: "dock.attention", label: "Apps that want attention hop", note: "And keep an orange dot until you look at them", kind: Switch(true), needs: "dock.enabled" },
                Row { key: "dock.questions", label: "Show waiting admin prompts", note: "A shield, until you answer", kind: Switch(true), needs: "dock.enabled" },
                under("dock.enabled", row("dock.background", "Grey dot for apps that run without a window", Switch(true))),
                Row { key: "dock.app_actions", label: "An app's own actions in its menu", note: "Such as a new private window, as on the taskbar", kind: Switch(true), needs: "dock.enabled" },
            ],
        ],
    },
    Page {
        name: "Menu Bar",
        sign: Sign::Control,
        colour: [0.45, 0.46, 0.50],
        groups: &[
            &[noted("Without it, settings are in the menu of the Dock and the desktop", row("bar.enabled", "Menu bar", Switch(true)))],
            &[
                under("bar.enabled", row("bar.height", "Height", slide(22.0, 44.0, 1.0, 28.0, ("Low", "High"), plain))),
                under("bar.enabled", row("bar.text", "Text colour", Pick("auto", &[("auto", "Automatic"), ("white", "White"), ("black", "Black")]))),
            ],
            &[
                under("bar.enabled", row("bar.clock_date", "Date", Pick("ddd MMM d", &[("ddd MMM d", "Sat Dec 26"), ("ddd d MMM", "Sat 26 Dec"), ("d MMM", "26 Dec"), ("dddd d MMMM", "Saturday 26 December")]))),
                under("bar.enabled", row("bar.clock_time", "Time", Pick("h:mm tt", &[("h:mm tt", "9:41 PM"), ("h:mm", "9:41"), ("HH:mm", "21:41")]))),
            ],
            &[
                under("bar.enabled", row("bar.show_battery_percent", "Battery percentage", Switch(true))),
                under("bar.enabled", row("bar.show_cpu", "Processor use", Switch(false))),
                under("bar.enabled", row("bar.show_ram", "Memory use", Switch(false))),
            ],
            &[Row { key: "notifications.banners", label: "Notification banners as on a Mac", note: "Windows' own come back when this is off", kind: Switch(false), needs: "" }],
            &[
                Row { key: "bar.tray", label: "Icons of other programs", note: "The ones in the Windows taskbar. New, not yet tried much", kind: Switch(false), needs: "bar.enabled" },
                Row { key: "bar.tray_hide", label: "Keep behind the arrow", note: "None", kind: Programs, needs: "bar.tray" },
            ],
        ],
    },
    Page {
        name: "Island",
        sign: Sign::Island,
        colour: [0.13, 0.13, 0.15],
        groups: &[
            &[
                row("island.enabled", "Island", Switch(true)),
                Row { key: "island.idle", label: "Show it when nothing happens", note: "", kind: Switch(true), needs: "island.enabled" },
            ],
            &[
                Row { key: "island.music", label: "What is playing", note: "Click it for the player, move away to close it", kind: Switch(true), needs: "island.enabled" },
                under("island.music", row("island.player", "Only from", Pick("", &[("", "Every app"), ("spotify", "Spotify"), ("chrome", "Chrome"), ("msedge", "Edge"), ("firefox", "Firefox"), ("brave", "Brave"), ("vlc", "VLC")]))),
                Row { key: "island.volume", label: "Volume changes", note: "", kind: Switch(true), needs: "island.enabled" },
                Row { key: "island.power", label: "Charger and low battery", note: "", kind: Switch(true), needs: "island.enabled" },
            ],
            &[
                Row {
                    key: "island.timers",
                    label: "Quick timers",
                    note: "Click the empty island for them",
                    kind: Pick("5 10 25", &[("5 10 25", "5, 10, 25 minutes"), ("1 5 15", "1, 5, 15 minutes"), ("15 30 60", "15, 30, 60 minutes"), ("", "None")]),
                    needs: "island.enabled",
                },
                Row { key: "island.sound", label: "Ring when a timer ends", note: "", kind: Switch(true), needs: "island.enabled" },
            ],
        ],
    },
    Page {
        name: "Search",
        sign: Sign::Search,
        colour: [0.45, 0.46, 0.50],
        groups: &[
            &[row("search.enabled", "Search", Switch(true))],
            &[
                under("search.enabled", row("search.hotkey", "Open search", Pick("alt+space", &[("alt+space", "Alt + Space"), ("ctrl+space", "Ctrl + Space"), ("ctrl+alt+space", "Ctrl + Alt + Space")]))),
                under("search.enabled", row("search.apps_hotkey", "Show all apps", Pick("alt+a", &[("alt+a", "Alt + A"), ("ctrl+alt+a", "Ctrl + Alt + A"), ("", "None")]))),
            ],
            &[
                Row { key: "search.files", label: "Find files", note: "By name, on all drives of this PC", kind: Switch(true), needs: "search.enabled" },
                Row { key: "search.skip", label: "Leave out these folders", note: "None", kind: Folders, needs: "search.files" },
                Row { key: "search.web", label: "Ask the web", note: "Nothing is sent until you choose it", kind: Switch(true), needs: "search.enabled" },
                under("search.web", row("search.web_address", "With", Pick("https://www.google.com/search?q=", &[("https://www.google.com/search?q=", "Google"), ("https://www.bing.com/search?q=", "Bing"), ("https://duckduckgo.com/?q=", "DuckDuckGo"), ("https://search.brave.com/search?q=", "Brave Search"), ("https://www.ecosia.org/search?q=", "Ecosia")]))),
            ],
            &[
                Row { key: "search.clipboard", label: "Remember what I copied", note: "In memory only, for 8 hours. Not what password managers mark as private", kind: Switch(false), needs: "search.enabled" },
                Row { key: "search.clipboard_hotkey", label: "Show what I copied", note: "", kind: Pick("alt+shift+v", &[("alt+shift+v", "Alt + Shift + V"), ("ctrl+alt+v", "Ctrl + Alt + V"), ("", "None")]), needs: "search.clipboard" },
            ],
        ],
    },
    Page {
        name: "Files",
        sign: Sign::Folder,
        colour: [0.20, 0.60, 0.95],
        groups: &[
            &[
                noted("From the Dock, the desktop and Windows+E", row("files.folders", "Open folders with", Pick("explorer", &[("explorer", "File Explorer"), ("files", "Files")]))),
                row("files.view", "New windows open as", Pick("last", &[("last", "The last one was"), ("icons", "Icons"), ("list", "List"), ("columns", "Columns"), ("gallery", "Gallery")])),
                row("files.start", "New windows show", Pick("home", &[("home", "Home"), ("desktop", "Desktop"), ("documents", "Documents"), ("downloads", "Downloads")])),
                row("files.icon_size", "Size of the icons", slide(32.0, 160.0, 8.0, 64.0, ("Small", "Large"), plain)),
            ],
            &[
                noted("Ctrl+T for a new one. Without them, a new window opens", row("files.tabs", "Open folders in tabs", Switch(true))),
                noted("Ctrl+Shift+P", row("files.preview", "Preview at the side", Switch(false))),
                noted("The way to the folder, at the bottom. Click a part to go there", row("files.path_bar", "Path bar", Switch(true))),
                noted("Ctrl+H", row("files.hidden", "Show hidden files", Switch(false))),
            ],
            &[noted("Folders you added stay until you remove them", row("files.sidebar_hide", "Sidebar shows", Several(&crate::folder::SIDEBAR_LINES))), noted("Right-click a tag in the sidebar of Files to give it a name", row("files.tags_hide", "Tags to choose from", Several(&crate::tags::USUAL_NAMES)))],
        ],
    },
    Page {
        name: "Keyboard",
        sign: Sign::Windows,
        colour: [0.35, 0.34, 0.84],
        groups: &[
            &[
                Row { key: "switcher.enabled", label: "Alt + Tab switches apps as on a Mac", note: "Hold Alt to see them all", kind: Switch(true), needs: "" },
                Row { key: "overview.enabled", label: "Windows + Tab shows all windows", note: "With your desktops at the top", kind: Switch(true), needs: "" },
                under("search.enabled", row("search.windows_key", "The Windows key opens", Pick("apps", &[("apps", "All apps"), ("search", "Search"), ("start", "Windows' Start menu")]))),
            ],
            &[Row { key: "switcher.fullscreen", label: "In full-screen apps and games too", note: "Anti-cheat programs may not like the keyboard hook it needs", kind: Switch(false), needs: "" }],
        ],
    },
    Page {
        name: "Windows & Corners",
        sign: Sign::Columns,
        colour: [0.16, 0.56, 0.52],
        groups: &[
            &[
                noted("Two arrows one after the other give a quarter", row("tiles.keys", "Halves: the arrows with", Pick("ctrl+win+alt", &[("ctrl+win+alt", "Ctrl + Windows + Alt"), ("shift+win+alt", "Shift + Windows + Alt"), ("ctrl+alt", "Ctrl + Alt"), ("", "None")]))),
                row("tiles.centre", "To the middle", Pick("ctrl+win+alt+c", &[("ctrl+win+alt+c", "Ctrl + Windows + Alt + C"), ("shift+win+alt+c", "Shift + Windows + Alt + C"), ("ctrl+alt+c", "Ctrl + Alt + C"), ("", "None")])),
                row("tiles.fill", "Fill the screen", Pick("ctrl+win+alt+enter", &[("ctrl+win+alt+enter", "Ctrl + Windows + Alt + Enter"), ("shift+win+alt+enter", "Shift + Windows + Alt + Enter"), ("ctrl+alt+enter", "Ctrl + Alt + Enter"), ("", "None")])),
                row("tiles.back", "Back as it was", Pick("ctrl+win+alt+backspace", &[("ctrl+win+alt+backspace", "Ctrl + Windows + Alt + Backspace"), ("shift+win+alt+backspace", "Shift + Windows + Alt + Backspace"), ("ctrl+alt+backspace", "Ctrl + Alt + Backspace"), ("", "None")])),
            ],
            &[noted("Also for windows you drag to an edge", row("tiles.gap", "Space between windows", slide(0.0, 40.0, 1.0, 8.0, ("None", "Large"), plain)))],
            &[
                row("corners.top_left", "Mouse in the corner at the top left", Pick("", IN_A_CORNER)),
                row("corners.top_right", "At the top right", Pick("", IN_A_CORNER)),
                row("corners.bottom_left", "At the bottom left", Pick("", IN_A_CORNER)),
                row("corners.bottom_right", "At the bottom right", Pick("", IN_A_CORNER)),
            ],
        ],
    },
    Page {
        name: "Screenshots",
        sign: Sign::Corners,
        colour: [0.35, 0.36, 0.40],
        groups: &[
            &[
                row("shots.screen_hotkey", "Whole screen", Pick("alt+shift+3", &[("alt+shift+3", "Alt + Shift + 3"), ("ctrl+alt+3", "Ctrl + Alt + 3"), ("", "None")])),
                noted("Space picks a window instead", row("shots.area_hotkey", "Part of the screen", Pick("alt+shift+4", &[("alt+shift+4", "Alt + Shift + 4"), ("ctrl+alt+4", "Ctrl + Alt + 4"), ("printscreen", "Print Screen"), ("", "None")]))),
                row("shots.window_hotkey", "One window", Pick("alt+shift+5", &[("alt+shift+5", "Alt + Shift + 5"), ("ctrl+alt+5", "Ctrl + Alt + 5"), ("", "None")])),
            ],
            &[
                noted("In Pictures it is the folder Screenshots", row("shots.folder", "Save in", Pick("pictures", &[("pictures", "Pictures"), ("desktop", "Desktop"), ("documents", "Documents"), ("downloads", "Downloads")]))),
                row("shots.format", "Format", Pick("png", &[("png", "PNG"), ("jpg", "JPEG")])),
                row("shots.clipboard", "Copy it too", Switch(true)),
                row("shots.sound", "Sound", Switch(true)),
            ],
            &[noted("Click it, drag it into a chat, or leave it", row("shots.stays", "Small picture in the corner", slide(0.0, 15.0, 1.0, 5.0, ("None", "15 seconds"), seconds)))],
        ],
    },
    Page {
        name: "Lock Screen",
        sign: Sign::Lock,
        colour: [0.13, 0.13, 0.15],
        groups: &[
            &[
                Row { key: "lock.mac_style", label: "Lock screen as on a Mac", note: "For Lock Screen in the menu and the shortcut", kind: Switch(true), needs: "" },
                row("lock.hotkey", "Shortcut", Pick("ctrl+alt+q", &[("ctrl+alt+q", "Ctrl + Alt + Q"), ("ctrl+alt+l", "Ctrl + Alt + L"), ("", "None")])),
                Row {
                    key: "lock.display_off",
                    label: "Turn the display off after",
                    note: "",
                    kind: Pick("60", &[("30", "30 seconds"), ("60", "1 minute"), ("120", "2 minutes"), ("300", "5 minutes"), ("0", "Never")]),
                    needs: "lock.mac_style",
                },
            ],
            &[row("lock.wallpaper", "Wallpaper on Windows' lock screen", Switch(true))],
        ],
    },
    Page {
        name: "Game Mode",
        sign: Sign::Pad,
        colour: [0.20, 0.68, 0.36],
        groups: &[
            &[
                Row { key: "game.enabled", label: "Game mode", note: "The desktop keeps quiet while a game has the whole screen", kind: Switch(true), needs: "" },
                Row { key: "game.when", label: "Turn it on for", note: "", kind: Pick("games", &[("games", "Games"), ("fullscreen", "Every full-screen app")]), needs: "game.enabled" },
                Row { key: "game.ask", label: "Ask when it is not sure", note: "Once, after an app had the whole screen", kind: Switch(true), needs: "game.enabled" },
                under("game.ask", row("game.ask_after", "For at least", Pick("60", &[("15", "15 seconds"), ("60", "1 minute"), ("300", "5 minutes"), ("900", "15 minutes")]))),
            ],
            &[Row { key: "game.slow", label: "Slow these apps meanwhile", note: "None. They stay open, and are as before after the game", kind: Programs, needs: "game.enabled" }],
            &[
                Row { key: "game.games", label: "Also games", note: "The ones you said yes to", kind: Programs, needs: "game.enabled" },
                Row { key: "game.not_games", label: "Not games", note: "The ones you said no to", kind: Programs, needs: "game.enabled" },
            ],
        ],
    },
    Page {
        name: "Screens",
        sign: Sign::Windows,
        colour: [0.24, 0.45, 0.72],
        groups: &[
            &[
                noted("Screen 2 is the first one beside the main screen", under("bar.enabled", row("screens.bar", "Menu bar on", Pick("all", ON_SCREENS)))),
                noted("One that is not connected counts as the main screen", under("dock.enabled", row("screens.dock", "Dock on", Pick("all", ON_SCREENS)))),
            ],
            &[
                under("dock.enabled", row("screens.windows", "A Dock shows the windows of", Pick("all", &[("all", "Every screen"), ("own", "Its own screen")]))),
                under("dock.enabled", row("screens.dock_size", "Dock on the other screens", Pick("same", &[("same", "The same size"), ("32", "Small"), ("44", "Medium"), ("60", "Large"), ("80", "Very large")]))),
            ],
        ],
    },
    Page {
        name: "Lumra",
        sign: Sign::Apps,
        colour: [0.20, 0.60, 0.95],
        groups: &[
            &[row("", "", About)],
            &[
                row("", "", Updates),
                Row { key: "update.check", label: "Look for updates once a day", note: "Asks GitHub. Nothing is installed until you say so", kind: Switch(false), needs: "" },
            ],
            &[
                Row { key: "", label: "Uninstall Lumra", note: "Windows goes back to how it was. Your settings stay", kind: Leave("Uninstall...", false), needs: "" },
                Row { key: "", label: "Uninstall and delete my settings", note: "Also your Dock icons, widgets and notes", kind: Leave("Delete All...", true), needs: "" },
            ],
        ],
    },
];

const W: f32 = 690.0;
const H: f32 = 712.0;
const SIDE: f32 = 196.0;
const M: f32 = 20.0;
const TOP: f32 = 52.0;
const LIST: f32 = TOP + 38.0;
const MOST: usize = 14;
const BETWEEN: f32 = 12.0;
const TRACK: f32 = 224.0;
const KNOB: f32 = 22.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Close,
    Mini,
    Page(usize),
    Find,
    Found(usize),
    Reset,
    File,
    Look(usize),
    Row(usize),
    Add,
    /// A picture, counted from the first one in the list.
    Shot(usize),
}

const COLS: usize = 4;
const LINES: usize = 4;
const SHOT: (f32, f32) = (99.0, 62.0); // and the space to the next one:
const APART: (f32, f32) = (10.0, 12.0);

/// The place of a picture, counted from the first one that can be seen.
fn shot(r: &D2D_RECT_F, i: usize) -> D2D_RECT_F {
    let (l, t) = (r.left + 14.0 + (i % COLS) as f32 * (SHOT.0 + APART.0), r.top + 14.0 + (i / COLS) as f32 * (SHOT.1 + APART.1));
    rect(l, t, l + SHOT.0, t + SHOT.1)
}

impl Row {
    fn height(&self) -> f32 {
        match self.kind {
            Looks => 106.0,
            Slide(_) => 54.0,
            Wall | About => 98.0,
            Updates => 54.0,
            Grid => 28.0 + LINES as f32 * (SHOT.1 + APART.1) - APART.1,
            _ if self.note.is_empty() => 38.0,
            _ => 54.0,
        }
    }
}

/// Every row of a page with its place, and the boxes behind them. All before scaling.
fn rows(page: usize) -> (Vec<(&'static Row, D2D_RECT_F)>, Vec<D2D_RECT_F>) {
    let (l, r) = (SIDE + M, W - M);
    let (mut v, mut boxes, mut y) = (vec![], vec![], TOP);
    for g in PAGES[page].groups {
        let top = y;
        for row in *g {
            v.push((row, rect(l, y, r, y + row.height())));
            y += row.height();
        }
        boxes.push(rect(l, top, r, y));
        y += BETWEEN;
    }
    (v, boxes)
}

/// The part of a row that takes the mouse.
fn control(row: &Row, r: &D2D_RECT_F) -> D2D_RECT_F {
    let y = (r.top + r.bottom) / 2.0;
    match row.kind {
        Switch(_) => rect(r.right - 60.0, y - 17.0, r.right - 6.0, y + 17.0),
        Slide(_) => rect(r.right - 14.0 - TRACK - 6.0, r.top + 6.0, r.right - 8.0, r.top + 36.0),
        Wall => rect(r.right - 14.0 - 108.0, r.bottom - 14.0 - 27.0, r.right - 14.0, r.bottom - 14.0),
        About | Updates | Leave(..) => rect(r.right - 14.0 - 108.0, y - 13.5, r.right - 14.0, y + 13.5),
        _ => rect(r.right - 214.0, r.top + 5.0, r.right - 6.0, r.bottom - 5.0),
    }
}

fn look(r: &D2D_RECT_F, i: usize) -> D2D_RECT_F {
    let l = r.right - 14.0 - 3.0 * 82.0 - 2.0 * 14.0 + 96.0 * i as f32;
    rect(l, r.top + 14.0, l + 82.0, r.top + 66.0)
}

/// The value for a mouse position on a slider, in its own steps.
fn value(s: &Slide, x: f32, r: &D2D_RECT_F) -> f32 {
    let (l, w) = (r.right - 14.0 - TRACK + KNOB / 2.0, TRACK - KNOB);
    let v = s.from + (s.to - s.from) * ((x - l) / w).clamp(0.0, 1.0);
    snap(s, v)
}

fn snap(s: &Slide, v: f32) -> f32 {
    (s.from + ((v - s.from) / s.step).round() * s.step).clamp(s.from, s.to)
}

/// A number as it is written to the file, without needless zeros.
fn number(v: f32) -> String {
    let t = format!("{v:.2}");
    t.trim_end_matches('0').trim_end_matches('.').into()
}

fn changed(page: usize, c: &Cfg) -> sets::Values {
    let usual = sets::usual();
    let keys = PAGES[page].groups.iter().flat_map(|g| g.iter()).map(|r| r.key).filter(|k| !k.is_empty());
    keys.map(|k| (k.to_string(), usual.s(k, ""))).filter(|(k, v)| !sets::same(&c.s(k, v), v)).collect()
}

fn find(words: &str) -> Vec<(usize, Option<usize>)> {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return vec![];
    }
    let has = |text: &str| words.iter().all(|w| text.to_lowercase().contains(w));
    let pages = (0..PAGES.len()).filter(|p| has(PAGES[*p].name)).map(|p| (p, None));
    let rows = PAGES.iter().enumerate().flat_map(|(p, page)| page.groups.iter().flat_map(|g| g.iter()).enumerate().map(move |(i, r)| (p, i, r)));
    let choices = |r: &Row| if let Pick(_, all) = &r.kind { all.iter().map(|a| a.1).collect::<Vec<_>>().join(" ") } else { String::new() };
    let rows = rows.filter(|(p, _, r)| !r.label.is_empty() && has(&format!("{} {} {} {}", PAGES[*p].name, r.label, r.note, choices(r))) && !has(PAGES[*p].name)).map(|(p, i, _)| (p, Some(i)));
    pages.chain(rows).take(MOST).collect()
}

/// Opens the window at one of its pages, or brings it to the front.
pub fn open(page: usize) {
    SETTINGS.open(page);
}

pub fn open_file() {
    apps::run("notepad.exe", &format!("\"{}\"", cfg::file().display()));
}

/// Tells the desktop about a value that is being tried out ("dock.size=44"), or with "" that the file has changed.
fn tell(what: &str) {
    unsafe {
        let Ok(h) = FindWindowW(w!("LumraWindow"), crate::MAIN) else { return };
        let d = COPYDATASTRUCT { dwData: 0, cbData: what.len() as u32, lpData: what.as_ptr() as *mut _ };
        let _ = SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&d as *const _ as isize), SMTO_ABORTIFHUNG, 300, None);
    }
}

/// The desktop's side of `tell`.
pub fn heard(l: LPARAM) {
    let d = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
    let text = if d.cbData == 0 || d.lpData.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(d.lpData as *const u8, d.cbData.min(200) as usize) } };
    let a = app();
    let Some((key, v)) = std::str::from_utf8(text).ok().and_then(|t| t.split_once('=')) else {
        a.trying.set(false);
        crate::apply_settings();
        if let Some(d) = a.dock.get() {
            d.edge(false);
        }
        return;
    };
    let mut c = (*a.cfg()).clone();
    c.put(key, v);
    *a.cfg.borrow_mut() = Rc::new(c);
    a.trying.set(true);
    if key == "look.glass" {
        crate::widgets::tint();
    }
    if key.starts_with("look.") {
        a.follow_glass();
    }
    if let Some(d) = a.dock.get() {
        if key == "look.glass" {
            d.retint();
        } else if key.starts_with("dock.") || key == "look.corner" {
            let _ = d.layout();
        }
        if !key.starts_with("bar.") {
            d.edge(true); // a hidden dock comes out, so one sees what changes
        }
    }
    if let (Some(b), true) = (a.bar.get(), key.starts_with("bar.")) {
        let _ = b.layout();
    }
}

struct Settings {
    frame: Frame,
    page: Cell<usize>,
    hover: Cell<Option<Zone>>,
    pressed: Cell<Option<Zone>>,
    mouse: Cell<isize>, // where it was last
    focus: Cell<Option<Zone>>,
    tried: Cell<Option<(usize, f32)>>, // a slider that is being moved: its row and value
    shots: Shots,
    walls: RefCell<Vec<PathBuf>>, // read when that page is first shown
    wall: RefCell<PathBuf>,       // the one on the desktop
    first: Cell<usize>,           // the first line of pictures that can be seen
    query: RefCell<Field>,
    typing: Cell<bool>,
    found: Cell<usize>,
    before: RefCell<Option<sets::Values>>,
    news: RefCell<State>,         // about a newer version
}

impl Settings {
    fn zones(&self) -> Vec<(Zone, D2D_RECT_F)> {
        let c = app().cfg();
        let mut v = vec![(Zone::Close, rect(13.0, 13.0, 31.0, 31.0)), (Zone::Mini, rect(33.0, 13.0, 51.0, 31.0))];
        v.push((Zone::Find, rect(10.0, TOP - 4.0, SIDE - 10.0, TOP + 26.0)));
        let line = |i: usize| rect(10.0, LIST + 34.0 * i as f32, SIDE - 10.0, LIST + 32.0 + 34.0 * i as f32);
        if self.query.borrow().is_empty() {
            v.extend((0..PAGES.len()).map(|i| (Zone::Page(i), line(i))));
        } else {
            v.extend((0..find(&self.query.borrow().text()).len()).map(|i| (Zone::Found(i), line(i))));
        }
        if !changed(self.page.get(), &c).is_empty() {
            v.push((Zone::Reset, rect(W - M - 124.0, 12.0, W - M, 38.0)));
        }
        for (i, (row, r)) in rows(self.page.get()).0.iter().enumerate() {
            if matches!(row.kind, Looks) {
                v.extend((0..3).map(|n| (Zone::Look(n), look(r, n))));
            } else if matches!(row.kind, Wall) {
                v.push((Zone::Add, control(row, r)));
            } else if matches!(row.kind, Grid) {
                let from = self.first.get() * COLS;
                v.extend((from..self.walls.borrow().len().min(from + LINES * COLS)).map(|n| (Zone::Shot(n), shot(r, n - from))));
            } else if matches!(row.kind, Updates) && word(&self.news.borrow()).is_empty() {
                continue; // it is busy
            } else if on(&c, row.needs) && (!matches!(row.kind, Leave(..)) || leave::possible()) {
                v.push((Zone::Row(i), control(row, r)));
            }
        }
        v.push((Zone::File, rect(10.0, H - 42.0, SIDE - 10.0, H - 12.0)));
        v
    }

    fn zone_at(&self, x: f32, y: f32) -> Option<Zone> {
        self.zones().into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|z| z.0)
    }

    fn row(&self, i: usize) -> (&'static Row, D2D_RECT_F) {
        rows(self.page.get()).0[i]
    }

    /// The number a slider shows: the one being tried, or the one in the file.
    fn number(&self, i: usize, row: &Row, s: &Slide) -> f32 {
        match self.tried.get() {
            Some((n, v)) if n == i => v,
            _ => app().cfg().n(row.key, s.usual, s.from, s.to),
        }
    }

    fn save(&self, key: &str, v: &str) {
        self.save_all(&[(key.into(), v.into())]);
    }

    fn save_all(&self, v: &[(String, String)]) {
        let _ = cfg::set_all(v);
        self.read();
        tell("");
    }

    /// Takes the settings from the file again and shows them.
    fn read(&self) {
        let a = app();
        if let Ok(c) = Cfg::read() {
            *a.cfg.borrow_mut() = Rc::new(c);
        }
        a.gfx.use_font(&a.cfg().s("look.font", "Inter"));
        let _ = self.show();
    }

    fn show(&self) -> Result<()> {
        app().tint(&self.frame.glass)?;
        self.render()
    }

    fn slide(&self, i: usize, v: f32) {
        let (row, _) = self.row(i);
        if self.tried.replace(Some((i, v))) != Some((i, v)) {
            let a = app();
            let mut c = (*a.cfg()).clone();
            c.put(row.key, &number(v));
            *a.cfg.borrow_mut() = Rc::new(c);
            let _ = self.show();
            tell(&format!("{}={}", row.key, number(v)));
        }
    }

    /// The slider rests: now its value goes into the file.
    fn rest(&self) {
        if let Some((i, v)) = self.tried.take() {
            self.save(self.row(i).0.key, &number(v));
        }
    }

    fn search(&self, change: impl FnOnce(&mut Field) -> Did) {
        let did = change(&mut self.query.borrow_mut());
        if did == Did::Changed {
            self.found.set(0);
            self.focus.set(None);
        }
        if did != Did::Nothing {
            let _ = self.render();
        }
    }

    fn leave_search(&self) {
        self.typing.set(false);
        *self.query.borrow_mut() = Field::default();
        self.found.set(0);
        let _ = self.render();
    }

    fn go_to(&self, n: usize) {
        let Some(&(page, row)) = find(&self.query.borrow().text()).get(n) else { return };
        self.leave_search();
        self.turn(page);
        self.focus.set(row.map(|i| if matches!(self.row(i).0.kind, Looks) { Zone::Look(0) } else { Zone::Row(i) }));
        let _ = self.render();
    }

    fn turn(&self, page: usize) {
        if page < PAGES.len() && self.page.replace(page) != page {
            self.focus.set(None);
            self.find_walls();
            let _ = self.render();
        }
    }

    /// Looks which pictures there are, when they are about to be shown.
    fn find_walls(&self) {
        if self.page.get() == WALLPAPER {
            let mut all = walls::list();
            let now = lock::wallpaper().unwrap_or_default();
            if now.is_file() && !all.iter().any(|p| walls::same(p, &now)) {
                all.insert(0, now.clone());
            }
            (*self.walls.borrow_mut(), *self.wall.borrow_mut()) = (all, now);
            self.scroll(0);
        }
    }

    fn scroll(&self, by: i32) {
        let most = self.walls.borrow().len().div_ceil(COLS).saturating_sub(LINES);
        let to = (self.first.get() as i32 + by).clamp(0, most as i32) as usize;
        if self.first.replace(to) != to {
            let _ = self.render();
        }
    }

    fn choose(&self, p: &Path) {
        self.shots.choose(p);
        *self.wall.borrow_mut() = p.into();
        let _ = self.render();
    }

    /// The menu with all programs. It comes back after each choice, because one often wants several.
    fn programs(self: &Rc<Self>, key: &'static str, all: Vec<(String, String)>, at: At) {
        let chosen = game::names(&app().cfg().s(key, ""));
        let one = |(file, name): &(String, String)| {
            let (me, file, all) = (self.clone(), file.clone(), all.clone());
            let on = chosen.contains(&file);
            Item::new(name, move || {
                me.save(key, &game::turned(game::names(&app().cfg().s(key, "")), &file));
                me.programs(key, all.clone(), at);
            })
            .check(on)
        };
        let _ = app().menu().show(at, all.iter().map(one).collect());
    }

    fn folders(self: &Rc<Self>, key: &'static str, at: At) {
        let names: Vec<String> = app().cfg().s(key, "").split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
        let mut items: Vec<Item> = (0..names.len())
            .map(|i| {
                let (me, mut rest) = (self.clone(), names.clone());
                let name = rest.remove(i);
                Item::new(&name, move || me.save(key, &rest.join(", "))).check(true)
            })
            .collect();
        if !items.is_empty() {
            items.push(Item::line());
        }
        let me = self.clone();
        items.push(Item::new("Add Folder...", move || {
            let picked = crate::stack::pick(Some(me.frame.hwnd), w!("Choose a folder that search leaves out"));
            let name = picked.ok().and_then(|p| Some(p.file_name()?.to_string_lossy().to_string()));
            if let Some(name) = name.filter(|n| !n.contains(',') && !names.iter().any(|o| o.eq_ignore_ascii_case(n))) {
                me.save(key, &names.iter().chain([&name]).cloned().collect::<Vec<_>>().join(", "));
            }
        }));
        let _ = app().menu().show(at, items);
    }

    fn several(self: &Rc<Self>, key: &'static str, all: &'static [(&'static str, &'static str)], at: At) {
        let hidden = game::names(&app().cfg().s(key, ""));
        let one = |(word, name): &(&'static str, &str)| {
            let (me, word) = (self.clone(), *word);
            Item::new(name, move || {
                me.save(key, &game::turned(game::names(&app().cfg().s(key, "")), word));
                me.several(key, all, at);
            })
            .check(!hidden.iter().any(|h| h == word))
        };
        let _ = app().menu().show(at, all.iter().map(one).collect());
    }

    fn ready_looks(self: &Rc<Self>, at: At) {
        let c = app().cfg();
        let now = sets::now(&c);
        let item = |name: &str, v: sets::Values| {
            let me = self.clone();
            Item::new(name, move || {
                let c = app().cfg();
                if sets::now(&c).is_none() {
                    *me.before.borrow_mut() = Some(sets::current(&c));
                }
                me.save_all(&v);
            })
        };
        let mut items: Vec<Item> = sets::LOOKS.iter().enumerate().map(|(i, l)| item(l.0, sets::values(l)).check(now == Some(i))).collect();
        if let (Some(v), Some(_)) = (self.before.borrow().clone(), now) {
            items.extend([Item::line(), item("My Own, as Before", v)]);
        }
        let _ = app().menu().show(at, items);
    }

    fn file_menu(self: &Rc<Self>, at: At) {
        let (out, back) = (self.clone(), self.clone());
        let items = vec![
            Item::new("Open in Notepad", open_file),
            Item::line(),
            Item::new("Save a Copy...", move || {
                if let Some(Err(e)) = sets::save_to(out.frame.hwnd).map(|p| std::fs::write(p, sets::whole(&app().cfg()))) {
                    out.say(&format!("The copy could not be saved.\n\n{e}"));
                }
            }),
            Item::new("Use a Saved Copy...", move || {
                let Some(p) = sets::open_from(back.frame.hwnd) else { return };
                match sets::read(&p) {
                    v if v.is_empty() => back.say("There are no settings of Lumra in this file."),
                    v => back.save_all(&v),
                }
            }),
        ];
        let _ = app().menu().show(at, items);
    }

    fn say(&self, what: &str) {
        unsafe { MessageBoxW(Some(self.frame.hwnd), &HSTRING::from(what), w!("Desktop Settings"), MB_OK) };
    }

    fn run(self: &Rc<Self>, z: Zone) {
        let (s, corner) = (app().scale, self.frame.corner());
        let below = |x: f32, y: f32| At::Below(corner.0 + (x * s) as i32, corner.1 + (y * s) as i32);
        match z {
            Zone::Find => {
                self.typing.set(true);
                let _ = self.render();
            }
            Zone::Found(n) => self.go_to(n),
            Zone::Reset => {
                let (me, page) = (self.clone(), self.page.get());
                let sure = Item::new(&format!("Set {} back to the usual", PAGES[page].name), move || me.save_all(&changed(page, &app().cfg())));
                let _ = app().menu().show(below(W - M - 210.0, 40.0), vec![sure]);
            }
            Zone::Close => unsafe { PostQuitMessage(0) },
            Zone::Mini => own::minimise(&**self),
            Zone::Page(i) => self.turn(i),
            Zone::File => self.file_menu(At::RightOf(corner.0 + (SIDE * s) as i32, corner.1 + ((H - 46.0) * s) as i32)),
            Zone::Look(i) => self.save("look.theme", LOOKS[i].0),
            Zone::Add => {
                if let Some(p) = walls::ask(self.frame.hwnd) {
                    walls::remember(&p);
                    self.find_walls();
                    self.first.set(0);
                    self.choose(&p);
                }
            }
            Zone::Shot(i) => {
                let p = self.walls.borrow().get(i).cloned();
                if let Some(p) = p {
                    self.choose(&p);
                }
            }
            Zone::Row(i) => {
                let (row, r) = self.row(i);
                match row.kind {
                    Switch(usual) => {
                        let now = app().cfg().b(row.key, usual);
                        self.save(row.key, if now { "false" } else { "true" });
                    }
                    Pick(usual, all) => {
                        let now = app().cfg().s(row.key, usual);
                        let mut list: Vec<Item> = all
                            .iter()
                            .map(|(v, name)| {
                                let me = self.clone();
                                Item::new(name, move || me.save(row.key, v)).check(*v == now)
                            })
                            .collect();
                        if !all.iter().any(|a| a.0 == now) {
                            list.push(Item::new(&now, || ()).check(true)); // written by hand
                        }
                        let _ = app().menu().show(below(r.right - 196.0, r.bottom - 6.0), list);
                    }
                    Programs => {
                        let chosen = game::names(&app().cfg().s(row.key, ""));
                        self.programs(row.key, game::choices(&chosen), below(r.right - 236.0, r.bottom - 6.0));
                    }
                    Folders => self.folders(row.key, below(r.right - 236.0, r.bottom - 6.0)),
                    Several(all) => self.several(row.key, all, below(r.right - 196.0, r.bottom - 6.0)),
                    Ready => self.ready_looks(below(r.right - 196.0, r.bottom - 6.0)),
                    About => WELCOME.open(crate::welcome::NEW),
                    Updates => self.update(),
                    Leave(_, all) => self.leave(all),
                    _ => {}
                }
            }
        }
    }

    /// The button for updates: looks for one, and with one at hand asks and then installs it.
    fn update(self: &Rc<Self>) {
        let now = self.news.borrow().clone();
        let State::Found(f) = now else { return self.work(State::Asking, |_| update::ask()) };
        if !update::possible() {
            return apps::open(update::PAGE);
        }
        let list: String = f.changes.iter().map(|c| format!("\u{2022} {c}\n")).collect();
        let text = format!("{list}{}Lumra closes for a moment. Your settings stay.", if list.is_empty() { "" } else { "\n" });
        let me = self.clone();
        let act = Rc::new(move || me.work(State::Loading(0), |seen| update::load(seen)));
        let _ = ask::show(Question { glyph: "\u{E896}", title: format!("Update to Lumra {}?", f.version), text, yes: "Update".into(), act, careful: false });
    }

    /// Does something slow on a thread of its own. What it says arrives as NEWS.
    fn work(&self, first: State, f: impl FnOnce(&mut dyn FnMut(u32)) -> State + Send + 'static) {
        self.heard(first);
        let h = self.frame.hwnd.0 as isize;
        std::thread::spawn(move || {
            let say = |s: State| {
                let p = Box::into_raw(Box::new(s));
                if unsafe { PostMessageW(Some(HWND(h as *mut _)), NEWS, WPARAM(0), LPARAM(p as isize)) }.is_err() {
                    drop(unsafe { Box::from_raw(p) });
                }
            };
            let mut last = 0;
            let end = f(&mut |n| {
                if n != std::mem::replace(&mut last, n) {
                    say(State::Loading(n));
                }
            });
            say(end);
        });
    }

    fn heard(&self, s: State) {
        if let State::Ready(folder, version) = &s {
            match update::go(folder, version) {
                Ok(()) => return unsafe { PostQuitMessage(0) },
                Err(e) => *self.news.borrow_mut() = State::Failed(format!("The update could not start. {e}")),
            }
        } else {
            *self.news.borrow_mut() = s;
        }
        let _ = self.render();
    }

    /// Asks, and then uninstalls.
    fn leave(&self, all: bool) {
        let (title, text, yes) = if all {
            ("Uninstall Lumra and delete your settings?", "This also deletes your Dock icons, widgets and notes. It cannot be undone.", "Delete All")
        } else {
            ("Uninstall Lumra?", "The taskbar and Windows' own settings come back as they were. Your Lumra settings stay on this PC.", "Uninstall")
        };
        let act = Rc::new(move || match leave::go(all) {
            Ok(()) => unsafe { PostQuitMessage(0) },
            Err(e) => {
                let text = format!("Nothing was changed. {e}");
                let _ = ask::show(Question { glyph: "\u{E783}", title: "The uninstaller could not start".into(), text, yes: "OK".into(), act: Rc::new(|| ()), careful: false });
            }
        });
        let _ = ask::show(Question { glyph: "\u{E74D}", title: title.into(), text: text.into(), yes: yes.into(), act, careful: true });
    }

    fn key(self: &Rc<Self>, k: VIRTUAL_KEY) -> bool {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        match (k, self.focus.get()) {
            (VK_W, _) if down(VK_CONTROL) => unsafe { PostQuitMessage(0) },
            (VK_F, _) if down(VK_CONTROL) => self.run(Zone::Find),
            (VK_ESCAPE, _) if self.typing.get() => self.leave_search(),
            (VK_RETURN, _) if self.typing.get() => self.go_to(self.found.get()),
            (VK_UP | VK_DOWN, _) if self.typing.get() => {
                let last = find(&self.query.borrow().text()).len().saturating_sub(1);
                self.found.set(if k == VK_UP { self.found.get().saturating_sub(1) } else { (self.found.get() + 1).min(last) });
                let _ = self.render();
            }
            (VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_BACK | VK_DELETE | VK_A, _) if self.typing.get() => self.search(|f| f.key(k, down(VK_CONTROL), down(VK_SHIFT))),
            (VK_SPACE, _) if self.typing.get() => return false,
            (VK_LEFT | VK_RIGHT, Some(Zone::Row(i))) if matches!(self.row(i).0.kind, Slide(_)) => {
                let (row, _) = self.row(i);
                if let Slide(s) = &row.kind {
                    let by = s.step * if (s.to - s.from) / s.step > 50.0 { 5.0 } else { 1.0 };
                    self.slide(i, snap(s, self.number(i, row, s) + if k == VK_LEFT { -by } else { by }));
                    self.rest();
                }
            }
            (VK_SPACE | VK_RETURN, Some(z)) => self.run(z),
            (VK_PRIOR, _) => self.scroll(-(LINES as i32)),
            (VK_NEXT, _) => self.scroll(LINES as i32),
            (VK_UP, None | Some(Zone::Page(_))) => self.turn(self.page.get().wrapping_sub(1)),
            (VK_DOWN, None | Some(Zone::Page(_))) => self.turn(self.page.get() + 1),
            (VK_TAB | VK_UP | VK_DOWN, _) => {
                let v: Vec<Zone> = self.zones().into_iter().map(|z| z.0).filter(|z| matches!(z, Zone::Row(_) | Zone::Look(_) | Zone::Add | Zone::Shot(_) | Zone::Reset | Zone::File)).collect();
                let back = k == VK_UP || k == VK_TAB && down(VK_SHIFT);
                let i = v.iter().position(|z| Some(*z) == self.focus.get());
                let i = match i {
                    Some(i) => (i + if back { v.len() - 1 } else { 1 }) % v.len(),
                    None if back => v.len() - 1,
                    None => 0,
                };
                self.focus.set(Some(v[i]));
                let _ = self.render();
            }
            _ => return false,
        }
        true
    }

    fn render(&self) -> Result<()> {
        let a = app();
        let (s, light, c) = (a.scale, a.light(), a.cfg());
        let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
        let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: big(r), radiusX: k * s, radiusY: k * s };
        let page = self.page.get();
        let (list, boxes) = rows(page);
        let zones = self.zones();
        let hot = |z: Zone| self.hover.get() == Some(z) || self.pressed.get() == Some(z);
        self.frame.surf().draw(|rt| unsafe {
            let ink = brush(rt, a.ink(1.0))?;
            let soft = brush(rt, a.ink(0.55))?;
            let faint = brush(rt, a.ink(0.045))?;
            let line = brush(rt, a.ink(0.09))?;
            let off = brush(rt, a.ink(0.16))?;
            let warm = brush(rt, a.ink(0.07))?;
            let white = brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?;
            let hue = crate::hue::now(light);
            let (accent, on_accent, select, select_ink, switch) = (brush(rt, hue.accent)?, brush(rt, hue.accent_ink)?, brush(rt, hue.select)?, brush(rt, hue.select_ink)?, brush(rt, hue.switch)?);
            let dark = |v: f32| brush(rt, rgba(0.0, 0.0, 0.0, v));
            let font = |n: f32, w: i32| a.gfx.font_cut(n * s, w);
            let (name, small) = (font(13.0, 400)?, font(11.0, 400)?);
            // the page is solid, the list at the side is glass
            let (all, thick) = (rect(0.0, 0.0, W, H), if self.frame.solid.get() { 1.0 } else { 0.45 });
            rt.PushAxisAlignedClip(&big(rect(SIDE, 0.0, W, H)), D2D1_ANTIALIAS_MODE_ALIASED);
            rt.FillRoundedRectangle(&round(all, CORNER), &brush(rt, if light { rgba(0.975, 0.975, 0.985, 1.0) } else { rgba(0.118, 0.118, 0.128, 1.0) })?);
            rt.PopAxisAlignedClip();
            rt.PushAxisAlignedClip(&big(rect(0.0, 0.0, SIDE, H)), D2D1_ANTIALIAS_MODE_ALIASED);
            rt.FillRoundedRectangle(&round(all, CORNER), &brush(rt, if light { rgba(0.93, 0.93, 0.95, thick) } else { rgba(0.16, 0.16, 0.18, thick) })?);
            rt.PopAxisAlignedClip();
            rt.FillRectangle(&big(rect(SIDE - 0.4, 0.0, SIDE + 0.4, H)), &line);
            panel_edge(rt, W * s, H * s, CORNER * s, light)?;
            own::lights(rt, s, light, self.frame.active.get(), matches!(self.hover.get(), Some(Zone::Close | Zone::Mini)), false)?;
            let results = find(&self.query.borrow().text());
            if results.is_empty() && !self.query.borrow().is_empty() {
                text(rt, &name, "Nothing found", big(rect(20.0, LIST, SIDE - 10.0, LIST + 32.0)), &soft, Align::Left);
            }
            // the list of pages
            for (z, r) in &zones {
                match z {
                    Zone::Page(i) => {
                        let (p, here) = (&PAGES[*i], *i == page);
                        if here {
                            rt.FillRoundedRectangle(&round(*r, 9.0), if self.frame.active.get() { &select } else { &off });
                        } else if hot(*z) {
                            rt.FillRoundedRectangle(&round(*r, 9.0), &warm);
                        }
                        let y = (r.top + r.bottom) / 2.0;
                        let t = rect(r.left + 8.0, y - 10.5, r.left + 29.0, y + 10.5);
                        let k = p.colour;
                        rt.FillRoundedRectangle(&round(t, 5.6), &brush(rt, rgba(k[0], k[1], k[2], 1.0))?);
                        rt.DrawRoundedRectangle(&round(rect(t.left + 0.4, t.top + 0.4, t.right - 0.4, t.bottom - 0.4), 5.2), &brush(rt, rgba(1.0, 1.0, 1.0, 0.22))?, 0.8 * s, None);
                        sign(rt, p.sign, big(t), 13.0 * s, &white)?;
                        text(rt, &name, p.name, big(rect(r.left + 37.0, r.top, r.right - 6.0, r.bottom)), if here && self.frame.active.get() { &select_ink } else { &ink }, Align::Left);
                    }
                    Zone::Find => {
                        let (q, on) = (self.query.borrow(), self.typing.get());
                        rt.FillRoundedRectangle(&round(*r, 8.0), &warm);
                        rt.DrawRoundedRectangle(&round(rect(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), 7.5), if on { &accent } else { &line }, if on { 1.6 } else { 0.8 } * s, None);
                        sign(rt, Sign::Search, big(rect(r.left + 6.0, r.top, r.left + 26.0, r.bottom)), 12.0 * s, &soft)?;
                        let area = rect(r.left + 30.0, r.top, r.right - 8.0, r.bottom);
                        if q.is_empty() {
                            text(rt, &name, "Search", big(area), &soft, Align::Left);
                        }
                        folder::Look { g: &a.gfx, rt, s, light, active: true, solid: true, now: 0 }.field(&name, &q, area, on)?;
                    }
                    Zone::Found(n) => {
                        let Some(&(p, i)) = results.get(*n) else { continue };
                        let here = self.found.get() == *n;
                        if here || hot(*z) {
                            rt.FillRoundedRectangle(&round(*r, 9.0), if here { &select } else { &warm });
                        }
                        let (ink, soft) = if here { (&select_ink, &select_ink) } else { (&ink, &soft) };
                        let (up, down) = (big(rect(r.left + 10.0, r.top + 1.0, r.right - 6.0, r.top + 18.0)), big(rect(r.left + 10.0, r.top + 16.0, r.right - 6.0, r.bottom - 1.0)));
                        match i.map(|i| rows(p).0[i].0.label) {
                            Some(label) => {
                                text(rt, &font(12.0, 400)?, label, up, ink, Align::Left);
                                text(rt, &font(10.0, 400)?, PAGES[p].name, down, soft, Align::Left);
                            }
                            None => text(rt, &name, PAGES[p].name, big(rect(r.left + 10.0, r.top, r.right - 6.0, r.bottom)), ink, Align::Left),
                        }
                    }
                    Zone::Reset => {
                        if hot(*z) {
                            rt.FillRoundedRectangle(&round(*r, 8.0), &warm);
                        }
                        text(rt, &font(12.0, 400)?, "Reset This Page", big(*r), &soft, Align::Center);
                    }
                    Zone::File => {
                        if hot(*z) {
                            rt.FillRoundedRectangle(&round(*r, 9.0), &warm);
                        }
                        text(rt, &name, "Settings File...", big(rect(r.left + 10.0, r.top, r.right, r.bottom)), &soft, Align::Left);
                    }
                    _ => {}
                }
            }
            text(rt, &font(15.0, 700)?, PAGES[page].name, big(rect(SIDE + M + 2.0, 10.0, W - M, 42.0)), &ink, Align::Left);
            for b in &boxes {
                rt.FillRoundedRectangle(&round(*b, 12.0), &faint);
            }
            for (i, (row, r)) in list.iter().enumerate() {
                if !boxes.iter().any(|b| b.top == r.top) {
                    rt.FillRectangle(&big(rect(r.left + 14.0, r.top - 0.4, r.right - 14.0, r.top + 0.4)), &line);
                }
                let live = on(&c, row.needs) && (!matches!(row.kind, Leave(..)) || leave::possible());
                let (ink, soft) = (if live { &ink } else { &off }, if live { &soft } else { &off });
                let y = (r.top + r.bottom) / 2.0;
                let (l, end) = (r.left + 14.0, r.right - 14.0);
                let mut under = row.note.to_string();
                // A picture with round corners, or an empty tile until it is there.
                let tile = |p: &Path, t: D2D_RECT_F, radius: f32| -> Result<()> {
                    rt.FillRoundedRectangle(&round(t, radius), &warm);
                    let (w, h) = (((t.right - t.left) * s).round() as u32, ((t.bottom - t.top) * s).round() as u32);
                    self.shots.with(p, w, h, |px| {
                        let format = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
                        let b = rt.CreateBitmapBrush(&rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr().cast()), w * 4, &format)?, None, None)?;
                        let at = Vector2 { X: (t.left * s).round(), Y: (t.top * s).round() };
                        b.SetTransform(&windows_numerics::Matrix3x2::translation(at.X, at.Y));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(at.X, at.Y, at.X + w as f32, at.Y + h as f32), radiusX: radius * s, radiusY: radius * s }, &b);
                        Ok(())
                    })?;
                    rt.DrawRoundedRectangle(&round(rect(t.left + 0.4, t.top + 0.4, t.right - 0.4, t.bottom - 0.4), radius - 0.4), &dark(0.18)?, 0.8 * s, None);
                    Ok(())
                };
                match &row.kind {
                    Wall => {
                        let now = self.wall.borrow();
                        let t = rect(l, r.top + 14.0, l + 112.0, r.top + 84.0);
                        tile(&now, t, 9.0)?;
                        let b = control(row, r);
                        let room = b.right - t.right - 14.0;
                        let name = if now.as_os_str().is_empty() { "A plain colour".into() } else { walls::name(&now) };
                        text(rt, &font(13.0, 600)?, &name, big(rect(t.right + 14.0, r.top + 14.0, t.right + 14.0 + room, r.top + 34.0)), ink, Align::Left);
                        let note = if c.b("lock.wallpaper", true) { "On this desktop and on the lock screen" } else { "On this desktop" };
                        text(rt, &small, note, big(rect(t.right + 14.0, r.top + 33.0, t.right + 14.0 + room, r.top + 49.0)), soft, Align::Left);
                        rt.FillRoundedRectangle(&round(b, 7.0), if hot(Zone::Add) { &off } else { &warm });
                        text(rt, &font(12.0, 500)?, "Add Photo...", big(b), ink, Align::Center);
                        continue;
                    }
                    About => {
                        let (x, y) = ((l * s).round(), ((r.top + 18.0) * s).round());
                        rt.SetTransform(&windows_numerics::Matrix3x2::translation(x, y));
                        let drawn = icons::lumra(rt, (62.0 * s).round(), light);
                        rt.SetTransform(&windows_numerics::Matrix3x2::identity());
                        drawn?;
                        let from = l + 62.0 + 16.0;
                        text(rt, &font(17.0, 700)?, "Lumra", big(rect(from, r.top + 27.0, end, r.top + 49.0)), ink, Align::Left);
                        text(rt, &font(12.0, 400)?, concat!("Version ", env!("CARGO_PKG_VERSION")), big(rect(from, r.top + 49.0, end, r.top + 68.0)), soft, Align::Left);
                        let b = control(row, r);
                        rt.FillRoundedRectangle(&round(b, 7.0), if hot(Zone::Row(i)) { &off } else { &warm });
                        text(rt, &font(12.0, 500)?, "What's New...", big(b), ink, Align::Center);
                        continue;
                    }
                    Leave(word, _) => {
                        let b = control(row, r);
                        rt.FillRoundedRectangle(&round(b, 7.0), if live && hot(Zone::Row(i)) { &off } else { &warm });
                        let red = brush(rt, if light { rgba(0.80, 0.13, 0.11, 1.0) } else { rgba(1.0, 0.45, 0.41, 1.0) })?;
                        text(rt, &font(12.0, 500)?, word, big(b), if live { &red } else { ink }, Align::Center);
                        if !live {
                            under = "Use Uninstall.cmd in the folder of the download".into();
                        }
                    }
                    Updates => {
                        let now = self.news.borrow();
                        let (head, note) = tells(&now);
                        text(rt, &name, &head, big(rect(l, y - 18.0, end - 120.0, y + 2.0)), ink, Align::Left);
                        text(rt, &small, &note, big(rect(l, y + 1.0, end - if word(&now).is_empty() { 0.0 } else { 120.0 }, y + 17.0)), soft, Align::Left);
                        let b = control(row, r);
                        if let State::Loading(n) = &*now {
                            let bar = rect(b.left, y - 2.5, b.right, y + 2.5);
                            rt.FillRoundedRectangle(&round(bar, 2.5), &off);
                            rt.FillRoundedRectangle(&round(rect(bar.left, bar.top, bar.left + 5.0 + (bar.right - bar.left - 5.0) * *n as f32 / 100.0, bar.bottom), 2.5), &accent);
                        } else if !word(&now).is_empty() {
                            let (blue, hot) = (matches!(*now, State::Found(_)), hot(Zone::Row(i)));
                            rt.FillRoundedRectangle(&round(b, 7.0), if blue { &accent } else if hot { &off } else { &warm });
                            if blue && hot {
                                rt.FillRoundedRectangle(&round(b, 7.0), &dark(0.12)?);
                            }
                            text(rt, &font(12.0, 500)?, word(&now), big(b), if blue { &on_accent } else { ink }, Align::Center);
                        }
                        continue;
                    }
                    Grid => {
                        let (all, now, from) = (self.walls.borrow(), self.wall.borrow(), self.first.get() * COLS);
                        for (n, p) in all.iter().enumerate().skip(from).take(LINES * COLS) {
                            let t = shot(r, n - from);
                            tile(p, t, 8.0)?;
                            let ring = |o: f32, b: &ID2D1SolidColorBrush, w: f32| rt.DrawRoundedRectangle(&round(rect(t.left - o, t.top - o, t.right + o, t.bottom + o), 8.0 + o), b, w * s, None);
                            if walls::same(p, &now) {
                                ring(2.6, &accent, 2.6);
                            } else if hot(Zone::Shot(n)) {
                                ring(2.0, &off, 1.6);
                            }
                        }
                        // How far down the list one is.
                        let lines = all.len().div_ceil(COLS);
                        if lines > LINES {
                            let (top, high) = (r.top + 10.0, r.bottom - r.top - 20.0);
                            let (a, b) = (self.first.get() as f32 / lines as f32, (self.first.get() + LINES) as f32 / lines as f32);
                            rt.FillRoundedRectangle(&round(rect(r.right - 7.0, top + high * a, r.right - 3.5, top + high * b), 1.75), &off);
                        }
                        continue;
                    }
                    Looks => {
                        let now = c.s(row.key, "auto");
                        for (n, (v, label)) in LOOKS.iter().enumerate() {
                            let t = look(r, n);
                            small_screen(rt, &t, s, n)?;
                            if *v == now {
                                rt.DrawRoundedRectangle(&round(rect(t.left - 2.6, t.top - 2.6, t.right + 2.6, t.bottom + 2.6), 10.0), &accent, 2.6 * s, None);
                            } else if hot(Zone::Look(n)) {
                                rt.DrawRoundedRectangle(&round(rect(t.left - 2.0, t.top - 2.0, t.right + 2.0, t.bottom + 2.0), 9.6), &off, 1.6 * s, None);
                            }
                            text(rt, &font(11.0, if *v == now { 600 } else { 400 })?, label, big(rect(t.left - 8.0, t.bottom + 5.0, t.right + 8.0, t.bottom + 25.0)), ink, Align::Center);
                        }
                    }
                    Switch(usual) => {
                        let (yes, t) = (c.b(row.key, *usual), rect(end - 38.0, y - 9.5, end, y + 9.5));
                        rt.FillRoundedRectangle(&round(t, 9.5), if yes && live { &switch } else { &off });
                        let k = if yes { t.right - 25.0 } else { t.left + 2.0 };
                        let knob = |o: f32, d: f32| round(rect(k - o, t.top + 2.0 - o + d, k + 23.0 + o, t.bottom - 2.0 + o + d), 7.5 + o);
                        rt.FillRoundedRectangle(&knob(0.6, 0.6), &dark(0.14)?);
                        rt.FillRoundedRectangle(&knob(0.0, 0.0), &white);
                    }
                    Slide(q) => {
                        let v = self.number(i, row, q);
                        under = (q.say)(v);
                        let (x0, ty) = (end - TRACK, r.top + 21.0);
                        let part = (v - q.from) / (q.to - q.from);
                        let x = x0 + KNOB / 2.0 + (TRACK - KNOB) * part;
                        rt.FillRoundedRectangle(&round(rect(x0, ty - 2.2, end, ty + 2.2), 2.2), &off);
                        rt.FillRoundedRectangle(&round(rect(x0, ty - 2.2, x, ty + 2.2), 2.2), if live { &accent } else { &off });
                        let knob = |o: f32, d: f32| round(rect(x - KNOB / 2.0 - o, ty - 7.0 - o + d, x + KNOB / 2.0 + o, ty + 7.0 + o + d), 7.0 + o);
                        rt.FillRoundedRectangle(&knob(1.0, 1.0), &dark(0.10)?);
                        rt.FillRoundedRectangle(&knob(0.4, 0.4), &dark(0.18)?);
                        rt.FillRoundedRectangle(&knob(0.0, 0.0), &white);
                        text(rt, &small, q.ends.0, big(rect(x0, ty + 10.0, end, ty + 28.0)), soft, Align::Left);
                        text(rt, &small, q.ends.1, big(rect(x0, ty + 10.0, end, ty + 28.0)), soft, Align::Right);
                    }
                    Pick(..) | Programs | Folders | Several(_) | Ready => {
                        let now = c.s(row.key, if let Pick(usual, _) = &row.kind { usual } else { "" });
                        let count = game::names(&now).len();
                        let folders: Vec<&str> = now.split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
                        let shown = match &row.kind {
                            Pick(_, all) => all.iter().find(|p| p.0 == now).map_or(now.clone(), |p| p.1.into()),
                            Ready => sets::now(&c).map_or("My own", |i| sets::LOOKS[i].0).into(),
                            Several(all) => {
                                let hidden = game::names(&now);
                                match all.iter().filter(|a| !hidden.iter().any(|h| h == a.0)).count() {
                                    0 => "Nothing".into(),
                                    n if n == all.len() => "Everything".into(),
                                    n => format!("{n} of {}", all.len()),
                                }
                            }
                            Folders if !folders.is_empty() => {
                                under = folders.join(", ");
                                format!("{} folder{}", folders.len(), if folders.len() == 1 { "" } else { "s" })
                            }
                            Programs if count > 0 => {
                                under = game::names(&now).iter().map(|n| n.trim_end_matches(".exe")).collect::<Vec<_>>().join(", ");
                                format!("{count} app{}", if count == 1 { "" } else { "s" })
                            }
                            _ => "Choose".into(),
                        };
                        let b = rect(end - 17.0, y - 8.5, end, y + 8.5);
                        rt.FillRoundedRectangle(&round(b, 5.5), if hot(Zone::Row(i)) { &off } else { &warm });
                        for d in [-1.0, 1.0] {
                            let p = |dx: f32, dy: f32| Vector2 { X: (end - 8.5 + dx) * s, Y: (y + d * dy) * s };
                            rt.DrawLine(p(-2.8, 2.0), p(0.0, 4.8), ink, 1.3 * s, None);
                            rt.DrawLine(p(0.0, 4.8), p(2.8, 2.0), ink, 1.3 * s, None);
                        }
                        text(rt, &name, &shown, big(rect(l + 150.0, r.top, end - 25.0, r.bottom)), soft, Align::Right);
                    }
                }
                let top = if matches!(row.kind, Looks) { r.top + 14.0 } else if under.is_empty() { y - 10.0 } else { y - 18.0 };
                text(rt, &name, row.label, big(rect(l, top, end - 44.0, top + 20.0)), ink, Align::Left);
                text(rt, &small, &under, big(rect(l, top + 19.0, end - 44.0, top + 35.0)), soft, Align::Left);
            }
            if let Some((_, f)) = self.focus.get().and_then(|f| zones.iter().find(|z| z.0 == f)) {
                rt.DrawRoundedRectangle(&round(rect(f.left + 1.0, f.top + 1.0, f.right - 1.0, f.bottom - 1.0), 9.0), &accent, 2.0 * s, None);
            }
            Ok(())
        })?;
        self.frame.present()
    }

    /// The page, the settings on it and where everything is on the screen, for the tests.
    fn describe(&self) -> String {
        let (s, c, p) = (app().scale, app().cfg(), self.frame.corner());
        let mut t = format!("page={} active={} focus={:?}\n", PAGES[self.page.get()].name, self.frame.active.get(), self.focus.get());
        let list = rows(self.page.get()).0;
        for (z, r) in self.zones() {
            let what = match z {
                Zone::Row(i) => match &list[i].0.kind {
                    Switch(u) => format!("{}={}", list[i].0.key, c.b(list[i].0.key, *u)),
                    Slide(q) => format!("{}={}", list[i].0.key, number(self.number(i, list[i].0, q))),
                    Pick(u, _) => format!("{}={}", list[i].0.key, c.s(list[i].0.key, u)),
                    Programs | Folders | Several(_) => format!("{}={}", list[i].0.key, c.s(list[i].0.key, "")),
                    Ready => format!("ready={}", sets::now(&c).map_or("", |i| sets::LOOKS[i].0)),
                    About => concat!("about=", env!("CARGO_PKG_VERSION")).into(),
                    Updates => format!("update={}", word(&self.news.borrow())),
                    Leave(_, all) => format!("leave={}", if *all { "all" } else { "keep" }),
                    _ => String::new(),
                },
                Zone::Shot(n) => {
                    let p = &self.walls.borrow()[n];
                    format!("shot={}{}", p.display(), if walls::same(p, &self.wall.borrow()) { " now" } else { "" })
                }
                Zone::Look(n) => format!("look={}", LOOKS[n].0),
                Zone::Page(n) => format!("page={}", PAGES[n].name),
                Zone::Found(n) => format!("found={:?}", find(&self.query.borrow().text()).get(n).map(|(p, i)| (PAGES[*p].name, i.map_or("", |i| rows(*p).0[i].0.label)))),
                z => format!("{z:?}"),
            };
            let at = |v: f32| (v * s) as i32;
            t += &format!("{what} | {} {} {} {}\n", p.0 + at(r.left), p.1 + at(r.top), p.0 + at(r.right), p.1 + at(r.bottom));
        }
        t += &format!("news={:?}\n", self.news.borrow());
        if let Some(q) = app().ask.get() {
            t += &q.describe().lines().map(|l| format!("ask {l}\n")).collect::<String>();
        }
        t
    }
}

/// The button beside the news about updates, or nothing while it is busy.
fn word(s: &State) -> &'static str {
    match s {
        State::Asking | State::Loading(_) | State::Ready(..) => "",
        State::Found(_) if update::possible() => "Update...",
        State::Found(_) => "Download...",
        State::Failed(_) => "Try Again",
        State::Idle | State::Newest => "Check Now",
    }
}

/// What the settings say about updates, in two lines.
fn tells(s: &State) -> (String, String) {
    match s {
        State::Idle => ("Software Update".into(), "Check Now asks GitHub for the newest version".into()),
        State::Asking => ("Looking for updates...".into(), "Asking GitHub".into()),
        State::Newest => ("Lumra is up to date".into(), format!("{} is the newest version", update::NOW)),
        State::Found(f) => (format!("Lumra {} is here", f.version), format!("You have {}", update::NOW)),
        State::Loading(n) => ("Downloading the update...".into(), format!("{n}%")),
        State::Ready(_, v) => (format!("Installing Lumra {v}..."), String::new()),
        State::Failed(e) => ("That did not work".into(), e.clone()),
    }
}

/// True when this switch is on, or there is none.
fn on(c: &Cfg, key: &str) -> bool {
    key.is_empty()
        || PAGES.iter().flat_map(|p| p.groups).flat_map(|g| g.iter()).any(|r| match r.kind {
            Switch(usual) => r.key == key && c.b(key, usual),
            _ => false,
        })
}

/// A desktop as small as a stamp: menu bar, a window and the dock. 0 is half light and half dark.
fn small_screen(rt: &ID2D1RenderTarget, t: &D2D_RECT_F, s: f32, which: usize) -> Result<()> {
    let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
    let half = (t.left + t.right) / 2.0;
    for (light, l, r) in [(true, t.left, if which == 0 { half } else { t.right }), (false, if which == 0 { half } else { t.left }, t.right)] {
        if which == 1 && !light || which == 2 && light {
            continue;
        }
        let part = |l: f32, u: f32, r: f32, b: f32, k: f32| D2D1_ROUNDED_RECT { rect: big(rect(t.left + l, t.top + u, t.left + r, t.top + b)), radiusX: k * s, radiusY: k * s };
        let stop = |p: f32, c: [f32; 3]| D2D1_GRADIENT_STOP { position: p, color: rgba(c[0], c[1], c[2], 1.0) };
        let (up, down) = if light { ([0.93, 0.80, 0.70], [0.62, 0.70, 0.92]) } else { ([0.36, 0.20, 0.24], [0.13, 0.16, 0.36]) };
        let (sheet, bar, dock) = if light { (1.0, 0.55, 0.62) } else { (0.17, 0.10, 0.22) };
        unsafe {
            rt.PushAxisAlignedClip(&big(rect(l, t.top, r, t.bottom)), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let ground = gradient(rt, &[stop(0.0, up), stop(1.0, down)], (t.left * s, t.top * s), (t.right * s, t.bottom * s))?;
            rt.FillRoundedRectangle(&part(0.0, 0.0, 82.0, 52.0, 8.0), &ground);
            rt.FillRoundedRectangle(&part(0.0, 0.0, 82.0, 5.0, 2.0), &brush(rt, rgba(1.0, 1.0, 1.0, bar))?);
            rt.FillRoundedRectangle(&part(13.0, 11.0, 69.0, 38.0, 4.0), &brush(rt, rgba(sheet, sheet, sheet + if light { 0.0 } else { 0.01 }, 1.0))?);
            rt.FillRoundedRectangle(&part(13.0, 11.0, 30.0, 38.0, 4.0), &brush(rt, rgba(0.5, 0.5, 0.55, 0.28))?);
            for (i, c) in [[1.0, 0.37, 0.34], [1.0, 0.74, 0.18], [0.16, 0.79, 0.26]].into_iter().enumerate() {
                let x = 17.0 + 4.0 * i as f32;
                rt.FillRoundedRectangle(&part(x - 1.2, 13.8, x + 1.2, 16.2, 1.2), &brush(rt, rgba(c[0], c[1], c[2], 1.0))?);
            }
            rt.FillRoundedRectangle(&part(22.0, 42.0, 60.0, 49.0, 3.0), &brush(rt, rgba(1.0, 1.0, 1.0, dock))?);
            rt.PopAxisAlignedClip();
        }
    }
    unsafe { rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: big(rect(t.left + 0.4, t.top + 0.4, t.right - 0.4, t.bottom - 0.4)), radiusX: 7.6 * s, radiusY: 7.6 * s }, &brush(rt, rgba(0.0, 0.0, 0.0, 0.18))?, 0.8 * s, None) };
    Ok(())
}

/// Handles the messages, with a handle on the window that its menu entries can keep.
impl Inside for Settings {
    fn frame(&self) -> &Frame {
        &self.frame
    }
    fn render(&self) -> Result<()> {
        Settings::render(self)
    }
    fn grip(&self, x: f32, y: f32) -> bool {
        self.zone_at(x, y).is_none() && (y < TOP - 6.0 || x < SIDE)
    }
    fn front(&self) {
        // The desktop may have found something meanwhile.
        if let (true, Some(f)) = (matches!(*self.news.borrow(), State::Idle | State::Newest), update::known()) {
            self.news.replace(State::Found(f));
        }
        self.read();
    }
}

struct Shell(Rc<Settings>);

impl Win for Shell {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let me = &self.0;
        if let Some(r) = own::msg(&**me, h, m, w, l) {
            return r;
        }
        let s = app().scale;
        let spot = |l: LPARAM| (lo(l) as f32 / s, hi(l) as f32 / s);
        unsafe {
            match m {
                // Windows also tells about a mouse that rests, after windows around it changed. That must not end the use of the keys.
                WM_MOUSEMOVE if w.0 & 1 == 0 && me.mouse.replace(l.0) == l.0 => {}
                WM_MOUSEMOVE => {
                    let (x, y) = spot(l);
                    if let (Some(Zone::Row(i)), Some(_)) = (me.pressed.get(), me.tried.get()) {
                        let (row, r) = me.row(i);
                        // Windows also sends moves when windows change below the mouse, as the dock does here. Those have no button.
                        if let (Slide(q), true) = (&row.kind, w.0 & 1 != 0) {
                            me.slide(i, value(q, x, &r));
                        }
                    } else if me.hover.replace(me.zone_at(x, y)) != me.hover.get() || me.focus.take().is_some() {
                        let _ = me.render();
                        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
                    }
                }
                WM_MOUSELEAVE => {
                    if me.hover.take().is_some() {
                        let _ = me.render();
                    }
                }
                WM_CHAR => {
                    if me.typing.get() || w.0 > 32 {
                        me.search(|f| if f.typed(w.0 as u16) { Did::Changed } else { Did::Nothing });
                        if !me.query.borrow().is_empty() && !me.typing.replace(true) {
                            let _ = me.render();
                        }
                    }
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    let (x, y) = spot(l);
                    let z = me.zone_at(x, y);
                    if z != Some(Zone::Find) && me.query.borrow().is_empty() && me.typing.replace(false) {
                        let _ = me.render();
                    }
                    me.pressed.set(z);
                    if let Some(Zone::Row(i)) = z {
                        let (row, r) = me.row(i);
                        if let Slide(q) = &row.kind {
                            SetCapture(h);
                            me.tried.set(Some((i, f32::NAN)));
                            me.slide(i, value(q, x, &r));
                        }
                    }
                }
                WM_LBUTTONUP => {
                    let (x, y) = spot(l);
                    let z = me.pressed.take();
                    if me.tried.get().is_some() {
                        let _ = ReleaseCapture();
                        me.rest();
                    } else if let Some(z) = z.filter(|z| me.zone_at(x, y) == Some(*z)) {
                        me.run(z);
                    }
                }
                WM_CAPTURECHANGED => me.rest(),
                WM_MOUSEWHEEL if me.page.get() == WALLPAPER => me.scroll(if (w.0 >> 16) as i16 > 0 { -1 } else { 1 }),
                walls::READY => {
                    if me.shots.ready(l) {
                        let _ = me.render();
                    }
                }
                WM_KEYDOWN => return me.key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0)),
                WM_SETTINGCHANGE | WM_THEMECHANGED => {
                    let _ = me.show(); // light or dark
                    return None;
                }
                WM_CLOSE => PostQuitMessage(0),
                NEWS => me.heard(*Box::from_raw(l.0 as *mut State)),
                crate::COMMAND if w.0 == 1 => me.turn(l.0 as usize),
                crate::COMMAND => {
                    let _ = std::fs::write(cfg::dir().join("settings.txt"), me.describe());
                }
                _ => return None,
            }
        }
        Some(LRESULT(0))
    }
}

/// The whole program behind "lumra settings".
pub fn run(page: usize) -> Result<()> {
    if SETTINGS.already(page) {
        return Ok(());
    }
    let frame = Frame::new(&SETTINGS, W, H, None)?;
    let me = Rc::new(Settings {
        shots: Shots::new(frame.hwnd),
        frame,
        page: Cell::new(page.min(PAGES.len() - 1)),
        hover: Default::default(),
        pressed: Default::default(),
        focus: Default::default(),
        tried: Default::default(),
        mouse: Cell::new(-1),
        walls: Default::default(),
        wall: Default::default(),
        first: Default::default(),
        query: Default::default(),
        typing: Default::default(),
        found: Default::default(),
        before: Default::default(),
        news: RefCell::new(update::known().map_or(State::Idle, State::Found)),
    });
    me.find_walls();
    me.show()?;
    attach(me.frame.hwnd, Rc::new(Shell(me.clone())));
    me.frame.run();
    me.rest();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> impl Iterator<Item = &'static Row> {
        PAGES.iter().flat_map(|p| p.groups).flat_map(|g| g.iter()).filter(|r| !matches!(r.kind, Wall | Grid | Ready | About | Updates | Leave(..)))
    }

    #[test]
    fn pages_are_where_others_look_for_them() {
        assert_eq!([WALLPAPER, DOCK, BAR, ISLAND, FILES, LUMRA].map(|p| PAGES[p].name), ["Wallpaper", "Dock", "Menu Bar", "Island", "Files", "Lumra"]);
        let r = rect(SIDE + M, 0.0, W - M, 400.0);
        assert!(shot(&r, COLS - 1).right <= r.right - 13.0 && shot(&r, COLS).left == r.left + 14.0);
    }

    #[test]
    fn every_setting_exists_with_the_same_usual_value() {
        let c = Cfg::parse(cfg::DEFAULT);
        for r in all() {
            assert_ne!(c.s(r.key, "missing"), "missing", "{}", r.key);
            match &r.kind {
                Switch(u) => assert_eq!(c.b(r.key, !u), *u, "{}", r.key),
                Slide(s) => {
                    assert_eq!(c.n(r.key, -1.0, -1.0, 1e6), s.usual, "{}", r.key);
                    assert!((snap(s, s.usual) - s.usual).abs() < 0.001 && s.usual >= s.from && s.usual <= s.to, "{}", r.key);
                }
                Pick(u, v) => {
                    assert_eq!(c.s(r.key, ""), *u, "{}", r.key);
                    assert!(v.iter().any(|p| p.0 == *u), "{}", r.key);
                }
                Looks => assert!(LOOKS.iter().any(|l| l.0 == c.s(r.key, ""))),
                Programs | Folders | Several(_) => assert_eq!(c.s(r.key, "missing"), "", "nothing is chosen before someone does it"),
                Wall | Grid | Ready | About | Updates | Leave(..) => {}
            }
        }
        let mut keys: Vec<_> = all().map(|r| r.key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), all().count(), "no setting is there twice");
        assert!(all().filter(|r| !r.needs.is_empty()).all(|r| all().any(|o| o.key == r.needs && matches!(o.kind, Switch(_)))));
    }

    #[test]
    fn search_finds_settings_by_any_of_their_words() {
        let names = |q: &str| find(q).into_iter().map(|(p, i)| i.map_or(PAGES[p].name, |i| rows(p).0[i].0.label)).collect::<Vec<_>>();
        assert!(find("").is_empty() && find("  ").is_empty() && find("xyzzy").is_empty());
        assert_eq!(names("duck")[..], ["With"]);
        assert_eq!(names("ADMIN prompt")[..], ["Show waiting admin prompts"]);
        assert_eq!(names("island")[0], "Island");
        assert!(names("taskbar").contains(&"Hide the Windows taskbar") && names("blur")[..] == ["Blur"]);
        assert!(find("e").len() <= MOST && LIST + 34.0 * MOST.max(PAGES.len()) as f32 <= H - 42.0);
    }

    #[test]
    fn a_page_goes_back_to_the_usual() {
        let mut c = Cfg::parse("[dock]\nsize = 40.0\n");
        assert!((0..PAGES.len()).all(|p| changed(p, &c).is_empty()), "nothing to reset in a new file");
        c.put("dock.size", "64");
        c.put("dock.autohide", "true");
        c.put("bar.height", "40");
        assert_eq!(changed(DOCK, &c), [("dock.size".to_string(), "40".to_string()), ("dock.autohide".to_string(), "false".to_string())]);
        changed(DOCK, &c).iter().for_each(|(k, v)| c.put(k, v));
        assert!(changed(DOCK, &c).is_empty() && !changed(BAR, &c).is_empty());
    }

    #[test]
    fn every_option_can_be_changed_here() {
        let elsewhere = ["widgets.cards", "files.tag_names"];
        let c = Cfg::parse(cfg::DEFAULT);
        let mut missing: Vec<_> = c.all().map(|(k, _)| k).filter(|k| !elsewhere.contains(k) && !all().any(|r| r.key == *k)).collect();
        missing.sort();
        assert!(missing.is_empty(), "no switch for {missing:?}");
    }

    #[test]
    fn every_page_fits_and_nothing_overlaps() {
        for p in 0..PAGES.len() {
            let (list, boxes) = rows(p);
            assert!(boxes.last().unwrap().bottom <= H - 12.0, "{} ends at {}", PAGES[p].name, boxes.last().unwrap().bottom);
            for (row, r) in &list {
                let c = control(row, r);
                assert!(matches!(row.kind, Looks) || c.left > r.left && c.right <= r.right && c.top >= r.top && c.bottom <= r.bottom, "{}", row.key);
            }
        }
        let r = rect(SIDE + M, 0.0, W - M, 106.0);
        assert!(look(&r, 0).left > r.left + 80.0 && look(&r, 0).right < look(&r, 1).left && look(&r, 2).right <= r.right);
    }

    #[test]
    fn texts_end_before_the_buttons() {
        let g = Gfx::new().unwrap();
        let (name, small, on) = (g.font_cut(13.0, 400).unwrap(), g.font_cut(11.0, 400).unwrap(), g.font_cut(12.0, 500).unwrap());
        for (row, r) in rows(PAGES.len() - 1).0 {
            let b = control(row, &r);
            let room = b.left - r.left - 14.0 - 8.0;
            assert!(text_width(&g, &name, row.label).unwrap() < room && text_width(&g, &small, row.note).unwrap() < room, "{}", row.label);
            if let Leave(word, _) = row.kind {
                assert!(text_width(&g, &on, word).unwrap() < b.right - b.left - 10.0, "{word}");
            }
        }
    }

    #[test]
    fn sliders_reach_both_ends_in_steps() {
        let r = rect(SIDE + M, 0.0, W - M, 57.0);
        for row in all() {
            if let Slide(s) = &row.kind {
                assert_eq!((value(s, 0.0, &r), value(s, W, &r)), (s.from, s.to), "{}", row.key);
                let mut last = s.from;
                for x in 0..(2.0 * W) as i32 {
                    let v = value(s, x as f32 / 2.0, &r);
                    assert!(v >= last && (((v - s.from) / s.step).round() * s.step + s.from - v).abs() < 0.001, "{} {v}", row.key);
                    last = v;
                }
            }
        }
    }

    #[test]
    fn values_are_written_as_the_file_has_them() {
        assert_eq!((number(40.0), number(1.5), number(0.35), number(0.0)), ("40".into(), "1.5".into(), "0.35".into(), "0".into()));
        let written = cfg::written;
        assert_eq!((written("true"), written("60"), written("alt+space"), written("")), ("true".into(), "60".into(), "\"alt+space\"".into(), "\"\"".into()));
        assert_eq!((share(0.0), share(0.35), growth(1.0), growth(1.5), wait(0.0), wait(100.0)), ("Clear".into(), "35%".into(), "Off".into(), "150%".into(), "At once".into(), "0.10 seconds".into()));
    }
}
