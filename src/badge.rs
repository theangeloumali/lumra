//! Counts the notifications that wait for each app, for the badges on the dock: those that came since the app was in front
//! the last time. Only the names of apps and times are kept, never what a notification says.
use crate::{app::app, cfg, lock, notes, screens};
use std::{cell::RefCell, collections::HashMap, fs, path::PathBuf};
use windows::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::GetForegroundWindow,
};

pub const ASKED: usize = 71;

/// An app by the name Windows gives it, and when its notification came, see `notes::now`.
pub type Waiting = Vec<(String, i64)>;

#[derive(Default)]
struct Book {
    since: i64, // older ones do not count: badges were off then
    seen: HashMap<String, i64>,
    count: HashMap<String, usize>,
    all: Waiting,
}

const KEEP: i64 = 30 * 24 * 3600; // Windows forgets notifications long before that

impl Book {
    fn read(text: &str, now: i64) -> Self {
        let mut lines = text.lines();
        let since = lines.next().and_then(|l| l.trim().parse().ok()).unwrap_or(now);
        let seen = lines.filter_map(|l| l.split_once(' ')).filter_map(|(t, app)| Some((app.to_lowercase(), t.parse().ok()?)));
        Self { since, seen: seen.collect(), ..Default::default() }
    }

    fn write(&self, now: i64) -> String {
        let mut v: Vec<String> = self.seen.iter().filter(|s| now - s.1 < KEEP).map(|(app, t)| format!("{t} {app}\n")).collect();
        v.sort();
        format!("{}\n{}", self.since, v.concat())
    }

    /// Counts again. Returns whether a badge changes.
    fn sum(&mut self) -> bool {
        let mut count = HashMap::new();
        for (app, time) in &self.all {
            let app = app.to_lowercase();
            if *time > self.since.max(self.seen.get(&app).copied().unwrap_or(0)) {
                *count.entry(app).or_insert(0) += 1;
            }
        }
        let new = count != self.count;
        self.count = count;
        new
    }

    fn tell(&self) -> String {
        self.count.iter().map(|(app, n)| format!("{n} {app}\n")).collect()
    }

    fn told(text: &str) -> Self {
        let count = text.lines().filter_map(|l| l.split_once(' ')).filter_map(|(n, app)| Some((app.to_string(), n.parse().ok()?)));
        Self { count: count.collect(), ..Default::default() }
    }

    fn of(&self, app: &str) -> usize {
        if self.count.is_empty() { 0 } else { self.count.get(&app.to_lowercase()).copied().unwrap_or(0) }
    }
}

thread_local!(static BOOK: RefCell<Option<Book>> = const { RefCell::new(None) });

fn paper() -> PathBuf {
    cfg::dir().join("badges.txt")
}

fn save(b: &Book) {
    let _ = fs::write(paper(), b.write(notes::now()));
}

/// Switches the badges on or off, as the settings say. Returns whether they are on.
pub fn apply() -> bool {
    let on = app().cfg().b("dock.badges", true);
    if on != BOOK.with_borrow(|b| b.is_some()) {
        BOOK.set(on.then(|| {
            let old = fs::read_to_string(paper());
            let b = Book::read(old.as_deref().unwrap_or_default(), notes::now());
            if old.is_err() {
                save(&b);
            }
            b
        }));
        show();
    }
    if !on && paper().exists() {
        let _ = fs::remove_file(paper()); // so nothing old waits when they are switched on again
    }
    on
}

/// Everything on Windows' list. Nothing, when it does not let us read it.
pub fn heard(all: Waiting) {
    let new = BOOK.with_borrow_mut(|b| b.as_mut().is_some_and(|b| {
        b.all = all;
        b.sum()
    }));
    if new && !front(unsafe { GetForegroundWindow() }) {
        show();
    }
}

/// This window is in front, so what its app had to say has been seen. Returns whether that changed a badge.
pub fn front(h: HWND) -> bool {
    if !screens::first() || BOOK.with_borrow(|b| b.as_ref().is_none_or(|b| b.count.is_empty())) {
        return false; // nearly always
    }
    let Some(id) = app().entry(h).map(|e| e.id.to_lowercase()) else { return false };
    if of(&id) == 0 || lock::locked() {
        return false;
    }
    BOOK.with_borrow_mut(|b| {
        let Some(b) = b else { return };
        b.seen.insert(id, notes::now());
        b.sum();
        save(b);
    });
    show();
    true
}

/// How many wait for the app with this icon.
pub fn of(id: &str) -> usize {
    BOOK.with_borrow(|b| b.as_ref().map_or(0, |b| b.of(id)))
}

fn show() {
    if let Some(d) = app().dock.get() {
        d.badged();
    }
    tell();
}

pub fn tell() {
    let text = BOOK.with_borrow(|b| b.as_ref().map_or(String::new(), Book::tell));
    screens::others().into_iter().for_each(|h| screens::send_text(h, &text));
}

pub fn told(l: LPARAM) {
    BOOK.set(Some(Book::told(&unsafe { screens::sent_text(l) })));
    show();
}

/// What the badge says.
pub fn text(n: usize) -> String {
    if n > 99 { "99+".into() } else { n.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(text: &str, all: &[(&str, i64)]) -> Book {
        let mut b = Book::read(text, 500);
        b.all = all.iter().map(|a| (a.0.to_string(), a.1)).collect();
        b.sum();
        b
    }

    #[test]
    fn each_app_has_its_own_number() {
        let b = book("100\n", &[("Mail", 101), ("mail", 150), ("Chat", 120), ("Old", 100)]);
        assert_eq!([b.of("MAIL"), b.of("Chat"), b.of("Old"), b.of("None")], [2, 1, 0, 0]);
    }

    #[test]
    fn an_app_that_was_in_front_starts_again() {
        let all = [("Mail", 101), ("Mail", 150), ("Chat", 120)];
        let b = book("100\n150 Mail\n", &all);
        assert_eq!([b.of("Mail"), b.of("Chat")], [0, 1]);
        assert_eq!(book("100\n149 Mail\n", &all).of("Mail"), 1, "one came after that");
    }

    #[test]
    fn at_first_nothing_old_waits() {
        let b = book("", &[("Mail", 499), ("Mail", 501)]);
        assert_eq!((b.since, b.of("Mail")), (500, 1));
    }

    #[test]
    fn what_was_seen_is_kept_for_the_next_start() {
        let mut b = book("100\n120 two words!App\n", &[]);
        b.seen.insert("later".into(), 130);
        assert_eq!(Book::read(&b.write(200), 9).seen, b.seen);
        let again = Book::read(&b.write(125 + KEEP), 9);
        assert_eq!((again.since, again.seen.into_keys().collect::<Vec<_>>()), (100, vec!["later".to_string()]), "the other one is too old");
    }

    #[test]
    fn only_a_change_needs_a_new_picture() {
        let mut b = book("100\n", &[("Mail", 101)]);
        assert!(!b.sum());
        b.all.clear();
        assert!(b.sum());
    }

    #[test]
    fn the_docks_on_other_screens_hear_the_same_numbers() {
        let b = book("100\n", &[("two words!App", 101), ("two words!App", 102), ("Chat", 120)]);
        let other = Book::told(&b.tell());
        assert_eq!((other.of("Two Words!App"), other.of("chat"), other.of("none")), (2, 1, 0));
        assert!(Book::told(&Book::default().tell()).count.is_empty(), "badges are off");
    }

    #[test]
    fn large_numbers_stay_short() {
        assert_eq!([text(1), text(99), text(100)], ["1", "99", "99+"]);
    }
}
