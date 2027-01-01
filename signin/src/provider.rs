//! What Windows talks to: one way to sign in for each account, while somebody is signed in.
use crate::{log, may_try, mode, names::{CLSID, PIN}, overlay, short_log, someone_is_signed_in, user::{Account, User}, who_is_signed_in};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    rc::Rc,
    sync::{OnceLock, atomic::Ordering::SeqCst},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        Security::Authentication::Identity::*,
        System::Com::*,
        UI::Shell::*,
    },
    core::*,
};

const NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xda520e51_f4e9_4739_ac82_02e0a95c9030), pid: 100 }; // PKEY_Identity_QualifiedUserName
const SHOWN: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x7d683fc9_d155_45a8_bb1f_89d19bcb792f), pid: 100 }; // PKEY_Identity_DisplayName
const FIELDS: [(CREDENTIAL_PROVIDER_FIELD_TYPE, &str); 2] = [(CPFT_TILE_IMAGE, "Picture"), (CPFT_LARGE_TEXT, "Lumra Sign-in")];

/// A string that Windows frees.
fn give(s: &str) -> Result<PWSTR> {
    unsafe { SHStrDupW(&HSTRING::from(s)) }
}

unsafe fn take(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}

/// Whether this is a Microsoft account or one of a company, from its full name.
fn online(name: &str) -> bool {
    let place = name.split('\\').next().unwrap_or_default();
    ["MicrosoftAccount", "AzureAD"].iter().any(|p| p.eq_ignore_ascii_case(place))
}

/// Windows' own PIN provider, which does the real work for a PIN.
#[derive(Clone)]
struct Inner {
    provider: ICredentialProvider,
    field: u32,
}

#[derive(Default)]
struct State {
    unlock: bool, // Windows says so itself
    accounts: Vec<Account>,
    mine: String, // the id of who is signed in, or was last
    first: bool,  // nobody is signed in yet
    inner: Option<Inner>,
    cards: Vec<ICredentialProviderCredential>, // in the same order as on the page
}

#[implement(ICredentialProvider, ICredentialProviderSetUserArray)]
#[derive(Default)]
pub struct Provider {
    s: RefCell<State>,
}

struct Pointer(ICredentialProviderEvents);
unsafe impl Send for Pointer {} // Microsoft's own sample calls this from another thread too

impl Provider {
    /// Every call is written down, so the log shows where it goes wrong.
    fn did<T>(&self, what: &str, r: Result<T>) -> Result<T> {
        log(format!("{what}: {}", r.as_ref().err().map_or("ok".into(), |e| format!("{:08x}", e.code().0))));
        r
    }
}

impl ICredentialProvider_Impl for Provider_Impl {
    fn SetUsageScenario(&self, why: CREDENTIAL_PROVIDER_USAGE_SCENARIO, flags: u32) -> Result<()> {
        let signed_in = someone_is_signed_in();
        short_log();
        log(format!("--- asked for {}, someone is signed in: {signed_in}, mode {}, {} ms after the start", why.0, mode(), crate::age()));
        if signed_in {
            crate::not_stuck();
        }
        if !(why == CPUS_UNLOCK_WORKSTATION || why == CPUS_LOGON) || mode().is_empty() || overlay::AWAY.load(SeqCst) || !may_try() {
            return Err(E_NOTIMPL.into()); // Windows goes on without us
        }
        if !signed_in && !crate::may_come_first() {
            crate::lived(); // that was no crash
            return Err(E_NOTIMPL.into());
        }
        if mode() == "crash" {
            log("crashing on purpose");
            std::process::abort();
        }
        let mut s = self.s.borrow_mut();
        s.unlock = why == CPUS_UNLOCK_WORKSTATION;
        if mode() == "pin" {
            let p: Result<ICredentialProvider> = unsafe { CoCreateInstance(&PIN, None, CLSCTX_INPROC_SERVER) };
            let p = self.did("Windows' PIN part", p).inspect_err(|_| crate::lived())?;
            self.did("  its scenario", unsafe { p.SetUsageScenario(why, flags) }).inspect_err(|_| crate::lived())?;
            s.inner = Some(Inner { provider: p, field: u32::MAX });
        }
        Ok(())
    }

    fn SetSerialization(&self, _: *const CREDENTIAL_PROVIDER_CREDENTIAL_SERIALIZATION) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Advise(&self, events: Ref<ICredentialProviderEvents>, context: usize) -> Result<()> {
        let e = Pointer(events.ok()?.clone());
        if let Some(i) = &self.s.borrow().inner {
            let _ = self.did("  its events", unsafe { i.provider.Advise(&e.0, context) });
        }
        overlay::on_enter(Box::new(move || {
            let e = &e;
            log(format!("enter, asking Windows to look again: {:?}", unsafe { e.0.CredentialsChanged(context) }.map_err(|e| e.code())));
        }));
        log("our provider is listened to");
        Ok(())
    }

    fn UnAdvise(&self) -> Result<()> {
        log("our provider is let go");
        overlay::gone_well();
        crate::answered(); // no crash. For another account there may have been no other answer
        overlay::on_enter(Box::new(|| {}));
        if let Some(i) = &self.s.borrow().inner {
            let _ = unsafe { i.provider.UnAdvise() };
        }
        if !overlay::SEND.load(SeqCst) {
            overlay::hide();
        }
        Ok(())
    }

    fn GetFieldDescriptorCount(&self) -> Result<u32> {
        Ok(FIELDS.len() as u32)
    }

    fn GetFieldDescriptorAt(&self, i: u32) -> Result<*mut CREDENTIAL_PROVIDER_FIELD_DESCRIPTOR> {
        let (kind, label) = FIELDS.get(i as usize).ok_or(E_INVALIDARG)?;
        unsafe {
            let p = CoTaskMemAlloc(size_of::<CREDENTIAL_PROVIDER_FIELD_DESCRIPTOR>()) as *mut CREDENTIAL_PROVIDER_FIELD_DESCRIPTOR;
            if p.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            let what = if i == 0 { CPFG_CREDENTIAL_PROVIDER_LOGO } else { CPFG_CREDENTIAL_PROVIDER_LABEL };
            p.write(CREDENTIAL_PROVIDER_FIELD_DESCRIPTOR { dwFieldID: i, cpft: *kind, pszLabel: give(label)?, guidFieldType: what });
            Ok(p)
        }
    }

    fn GetCredentialCount(&self, count: *mut u32, first: *mut u32, now: *mut BOOL) -> Result<()> {
        let send = overlay::SEND.load(SeqCst);
        unsafe {
            // After Esc our entry has to go too: it has no box to type in, and Windows may choose it.
            *count = if overlay::AWAY.load(SeqCst) { 0 } else { self.cards() };
            *first = if send { overlay::WHO.load(SeqCst) as u32 } else { u32::MAX };
            *now = send.into();
            log(format!("how many: {}, sign in now: {send}, number {}", *count, *first as i32));
        }
        Ok(())
    }

    fn GetCredentialAt(&self, i: u32) -> Result<ICredentialProviderCredential> {
        self.s.borrow().cards.get(i as usize).cloned().ok_or(E_INVALIDARG.into())
    }
}

impl Provider {
    /// How many ways to sign in there are. The first call makes them.
    fn cards(&self) -> u32 {
        if self.s.borrow().cards.is_empty() {
            if self.did("our ways to sign in", self.make()).is_err() {
                overlay::found(HWND::default(), None); // the page may be there already
            }
        }
        self.s.borrow().cards.len() as u32
    }

    /// One for each account: with its PIN, or else with its password.
    fn make(&self) -> Result<()> {
        let mut s = self.s.borrow_mut();
        let mut pins = vec![]; // whose, and Windows' own way to sign in with it
        if let Some(i) = s.inner.as_mut() {
            unsafe {
                let (mut n, mut first, mut now) = (0, 0, BOOL(0));
                let r = i.provider.GetCredentialCount(&mut n, &mut first, &mut now);
                self.did(&format!("  it has {n}"), r)?;
                for c in (0..n).filter_map(|k| i.provider.GetCredentialAt(k).ok()) {
                    pins.push((take(c.cast::<ICredentialProviderCredential2>()?.GetUserSid()?), c));
                }
                for f in 0..i.provider.GetFieldDescriptorCount()? {
                    let d = i.provider.GetFieldDescriptorAt(f)?;
                    let (kind, label) = ((*d).cpft, take((*d).pszLabel));
                    log(format!("  field {f}: kind {} \"{label}\"", kind.0));
                    // The first one is the PIN. The later ones are for a new PIN and a new password.
                    if kind == CPFT_PASSWORD_TEXT && i.field == u32::MAX {
                        i.field = (*d).dwFieldID;
                    }
                    CoTaskMemFree(Some(d.cast()));
                }
            }
        }
        let field = s.inner.as_ref().map(|i| i.field);
        let mut all = s.accounts.clone();
        all.iter_mut().for_each(|a| a.pin = pins.iter().any(|(sid, _)| *sid == a.sid));
        let start = all.iter().position(|a| a.sid == s.mine).ok_or(E_UNEXPECTED)?;
        log(format!("  with a PIN: {} of {}, in the middle: number {start}", all.iter().filter(|a| a.pin).count(), all.len()));
        // Without a PIN, a password does for an account of this PC. An online account may have none, so that is for Windows.
        if field.is_some() && !all[start].pin && online(&all[start].name) {
            return Err(E_UNEXPECTED.into());
        }
        let all: Rc<[Account]> = all.into();
        let one = |i: usize| -> ICredentialProviderCredential {
            let theirs = pins.iter().find(|(sid, _)| *sid == all[i].sid).map(|(_, c)| c.clone()).zip(field);
            let c: ICredentialProviderCredential2 = Card { all: all.clone(), i, start, first: s.first, unlock: s.unlock, inner: theirs, listener: Default::default(), ear: Cell::new(0) }.into();
            c.into()
        };
        let cards = (0..all.len()).map(one).collect();
        s.cards = cards;
        Ok(())
    }
}

impl ICredentialProviderSetUserArray_Impl for Provider_Impl {
    fn SetUserArray(&self, users: Ref<ICredentialProviderUserArray>) -> Result<()> {
        let users = users.ok()?;
        let mut s = self.s.borrow_mut();
        if let Some(i) = &s.inner {
            let r = i.provider.cast::<ICredentialProviderSetUserArray>().and_then(|a| unsafe { a.SetUserArray(users) });
            let _ = self.did("  its users", r);
        }
        unsafe {
            // When nobody is signed in, the one who was last, as Windows does it.
            s.first = who_is_signed_in().is_none();
            s.mine = who_is_signed_in().or_else(crate::user::last).unwrap_or_default();
            for i in 0..users.GetCount()? {
                let u = users.GetAt(i)?;
                let (sid, name) = (take(u.GetSid()?), take(u.GetStringValue(&NAME)?));
                let shown = u.GetStringValue(&SHOWN).map(|p| take(p)).ok().filter(|n| !n.trim().is_empty());
                let shown = shown.unwrap_or_else(|| name.rsplit('\\').next().unwrap_or_default().into());
                if !s.unlock || sid == s.mine {
                    s.accounts.push(Account { sid, name, shown, pin: false }); // nobody else can unlock
                }
            }
            if s.first && !s.accounts.iter().any(|a| a.sid == s.mine) {
                s.mine = s.accounts.first().map(|a| a.sid.clone()).unwrap_or_default();
            }
            log(format!("accounts: {}, the one in the middle: {:?}, signed in: {}", users.GetCount()?, s.accounts.iter().position(|a| a.sid == s.mine), !s.first));
            // Right after a start, Windows' PIN part takes a whole second to say who has a PIN. Our page does not wait for that,
            // or Windows' own screen would be there so long.
            if s.first && s.inner.is_some() && let Some(start) = s.accounts.iter().position(|a| a.sid == s.mine) {
                overlay::show(HWND::default(), || User { known: false, ..User::read(&s.accounts, start, true) });
            }
        }
        Ok(())
    }
}

/// Listens to Windows' PIN part. What it wants to show does not matter to us, except its messages.
#[implement(ICredentialProviderCredentialEvents2)]
struct Quiet(Option<ICredentialProviderCredentialEvents>);

impl ICredentialProviderCredentialEvents_Impl for Quiet_Impl {
    fn SetFieldState(&self, _: Ref<ICredentialProviderCredential>, f: u32, s: CREDENTIAL_PROVIDER_FIELD_STATE) -> Result<()> {
        log(format!("  it sets field {f} to {}", s.0));
        Ok(())
    }
    fn SetFieldInteractiveState(&self, _: Ref<ICredentialProviderCredential>, _: u32, _: CREDENTIAL_PROVIDER_FIELD_INTERACTIVE_STATE) -> Result<()> {
        Ok(())
    }
    fn SetFieldString(&self, _: Ref<ICredentialProviderCredential>, f: u32, _: &PCWSTR) -> Result<()> {
        log(format!("  it changes the text of field {f}"));
        Ok(())
    }
    fn SetFieldCheckbox(&self, _: Ref<ICredentialProviderCredential>, _: u32, _: BOOL, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn SetFieldBitmap(&self, _: Ref<ICredentialProviderCredential>, _: u32, _: HBITMAP) -> Result<()> {
        Ok(())
    }
    fn SetFieldComboBoxSelectedItem(&self, _: Ref<ICredentialProviderCredential>, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn DeleteFieldComboBoxItem(&self, _: Ref<ICredentialProviderCredential>, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn AppendFieldComboBoxItem(&self, _: Ref<ICredentialProviderCredential>, _: u32, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn SetFieldSubmitButton(&self, _: Ref<ICredentialProviderCredential>, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn OnCreatingWindow(&self) -> Result<HWND> {
        unsafe { self.0.as_ref().ok_or(E_UNEXPECTED)?.OnCreatingWindow() }
    }
}

/// A kind of listener that Microsoft does not describe. Windows' PIN part asks for it, and does not work without.
const INSIDE: GUID = GUID::from_u128(0xc4a56475_d6f5_43e3_80ae_1aa99833cc05);
thread_local! {
    /// The sign-in screen's own listeners, which are of that kind, and for which of ours each is.
    static WINDOWS: RefCell<Vec<(usize, ICredentialProviderCredentialEvents)>> = const { RefCell::new(vec![]) };
}

/// Lets our listener answer "yes" for that kind, with the one of the sign-in screen. The windows crate has no way to add
/// a kind that it does not know, so our own object gets a copy of its table of functions with one of them changed.
unsafe fn know_inside(q: &ICredentialProviderCredentialEvents2) {
    type Ask = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    static PLAIN: OnceLock<Ask> = OnceLock::new();
    static TABLE: OnceLock<[usize; N]> = OnceLock::new();
    const N: usize = size_of::<ICredentialProviderCredentialEvents2_Vtbl>() / size_of::<usize>();
    unsafe extern "system" fn ask(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        unsafe {
            if *iid == INSIDE && let Some(r) = WINDOWS.with_borrow(|w| w.iter().find(|w| w.0 == this as usize).map(|w| w.1.query(iid, out))) {
                return r;
            }
            PLAIN.get().map_or(E_NOINTERFACE, |f| f(this, iid, out))
        }
    }
    unsafe {
        let at = q.as_raw() as *mut *const [usize; N];
        let table = TABLE.get_or_init(|| {
            let mut t = **at;
            let _ = PLAIN.set(std::mem::transmute::<usize, Ask>(t[0])); // the first one is always "are you of this kind?"
            t[0] = ask as *const () as usize;
            t
        });
        *at = table;
    }
}

impl ICredentialProviderCredentialEvents2_Impl for Quiet_Impl {
    fn BeginFieldUpdates(&self) -> Result<()> {
        Ok(())
    }
    fn EndFieldUpdates(&self) -> Result<()> {
        Ok(())
    }
    fn SetFieldOptions(&self, _: Ref<ICredentialProviderCredential>, _: u32, _: CREDENTIAL_PROVIDER_CREDENTIAL_FIELD_OPTIONS) -> Result<()> {
        Ok(())
    }
}

#[implement(ICredentialProviderCredential2)]
struct Card {
    all: Rc<[Account]>,
    i: usize,     // whose it is
    start: usize, // who is signed in, or was last
    first: bool,  // nobody is signed in yet
    unlock: bool,
    inner: Option<(ICredentialProviderCredential, u32)>, // with a PIN
    listener: RefCell<Option<ICredentialProviderCredentialEvents>>,
    ear: Cell<usize>, // our own listener, for WINDOWS
}

impl ICredentialProviderCredential2_Impl for Card_Impl {
    fn GetUserSid(&self) -> Result<PWSTR> {
        give(&self.all[self.i].sid)
    }
}

impl ICredentialProviderCredential_Impl for Card_Impl {
    fn Advise(&self, e: Ref<ICredentialProviderCredentialEvents>) -> Result<()> {
        let e = e.cloned();
        let owner = e.as_ref().map(|e| unsafe { e.OnCreatingWindow() });
        log(format!("way to sign in {} is listened to, its window: {:?}", self.i, owner.as_ref().map(|o| o.as_ref().map(|h| !h.is_invalid()).map_err(|e| e.code()))));
        if let Some((c, _)) = &self.inner {
            let q: ICredentialProviderCredentialEvents2 = Quiet(e.clone()).into(); // it wants the newer kind
            self.ear.set(q.as_raw() as usize);
            WINDOWS.with_borrow_mut(|w| {
                w.retain(|w| w.0 != self.ear.get());
                w.extend(e.clone().map(|e| (self.ear.get(), e)));
            });
            unsafe { know_inside(&q) };
            log(format!("  its own: {:?}", unsafe { c.Advise(&q) }.map_err(|e| e.code())));
        }
        *self.listener.borrow_mut() = e;
        if !overlay::SEND.load(SeqCst) {
            let owner = owner.and_then(|o| o.ok()).unwrap_or_default();
            overlay::show(owner, || User::read(&self.all, self.start, self.first));
            overlay::found(owner, Some(self.all.iter().map(|a| a.pin).collect()));
        }
        Ok(())
    }
    fn UnAdvise(&self) -> Result<()> {
        log(format!("way to sign in {} is let go", self.i));
        self.listener.borrow_mut().take();
        WINDOWS.with_borrow_mut(|w| w.retain(|w| w.0 != self.ear.get()));
        if let Some((c, _)) = &self.inner {
            let _ = unsafe { c.UnAdvise() };
        }
        Ok(())
    }
    fn SetSelected(&self) -> Result<BOOL> {
        log(format!("chosen: {}", self.i));
        if let Some((c, _)) = &self.inner {
            log(format!("  its own: {:?}", unsafe { c.SetSelected() }.map_err(|e| e.code())));
        }
        Ok(false.into())
    }
    fn SetDeselected(&self) -> Result<()> {
        log(format!("not chosen any more: {}", self.i));
        Ok(())
    }
    fn GetFieldState(&self, i: u32, s: *mut CREDENTIAL_PROVIDER_FIELD_STATE, a: *mut CREDENTIAL_PROVIDER_FIELD_INTERACTIVE_STATE) -> Result<()> {
        if i as usize >= FIELDS.len() {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            *s = CPFS_DISPLAY_IN_BOTH;
            *a = CPFIS_NONE;
        }
        Ok(())
    }
    fn GetStringValue(&self, _: u32) -> Result<PWSTR> {
        give("Lumra Sign-in")
    }
    fn GetBitmapValue(&self, _: u32) -> Result<HBITMAP> {
        // One plain colour is enough for the small sign under "Sign-in options".
        let px = vec![0xff4b2a6bu32; 128 * 128];
        let b = unsafe { CreateBitmap(128, 128, 1, 32, Some(px.as_ptr().cast())) };
        if b.is_invalid() { Err(E_FAIL.into()) } else { Ok(b) }
    }
    fn GetCheckboxValue(&self, _: u32, _: *mut BOOL, _: *mut PWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetSubmitButtonValue(&self, _: u32) -> Result<u32> {
        Err(E_NOTIMPL.into())
    }
    fn GetComboBoxValueCount(&self, _: u32, _: *mut u32, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetComboBoxValueAt(&self, _: u32, _: u32) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn SetStringValue(&self, _: u32, _: &PCWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetCheckboxValue(&self, _: u32, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetComboBoxSelectedValue(&self, _: u32, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CommandLinkClicked(&self, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetSerialization(&self, answer: *mut CREDENTIAL_PROVIDER_GET_SERIALIZATION_RESPONSE, out: *mut CREDENTIAL_PROVIDER_CREDENTIAL_SERIALIZATION, text: *mut PWSTR, icon: *mut CREDENTIAL_PROVIDER_STATUS_ICON) -> Result<()> {
        unsafe {
            *answer = CPGSR_NO_CREDENTIAL_NOT_FINISHED;
            *text = PWSTR::null();
            *icon = CPSI_NONE;
        }
        if !overlay::SEND.swap(false, SeqCst) {
            log(format!("asked to sign in with {}, but nothing was typed", self.i));
            return Ok(());
        }
        // What was typed for one account must never go to another.
        if overlay::WHO.load(SeqCst) != self.i {
            log(format!("asked for {}, but it was typed for {}", self.i, overlay::WHO.load(SeqCst)));
            overlay::result(STATUS_UNSUCCESSFUL, "");
            return Ok(());
        }
        if mode() == "crash late" {
            log("crashing on purpose while signing in");
            std::process::abort();
        }
        let mut typed = overlay::take();
        typed.push(0);
        let r = unsafe {
            match &self.inner {
                Some((c, field)) => {
                    log(format!("  its own is chosen: {:?}", c.SetSelected().map_err(|e| e.code())));
                    let a = c.SetStringValue(*field, PCWSTR(typed.as_ptr()));
                    log(format!("  the PIN part takes it: {:?}", a.as_ref().map_err(|e| e.code())));
                    let r = a.and_then(|_| c.GetSerialization(answer, out, text, icon));
                    log(format!("  and answers {}, for {:?}", (*answer).0, (*out).clsidCredentialProvider)); // its size would tell how long the PIN is
                    r
                }
                None => pack(&self.all[self.i].name, &mut typed, self.unlock).map(|(bytes, n, package)| {
                    *out = CREDENTIAL_PROVIDER_CREDENTIAL_SERIALIZATION { ulAuthenticationPackage: package, clsidCredentialProvider: CLSID, cbSerialization: n, rgbSerialization: bytes };
                    *answer = CPGSR_RETURN_CREDENTIAL_FINISHED;
                }),
            }
        };
        overlay::wipe(&mut typed);
        if r.is_err() || unsafe { *answer } != CPGSR_RETURN_CREDENTIAL_FINISHED {
            overlay::result(NTSTATUS(0xc000006d_u32 as i32), "Try again");
        }
        overlay::SENT.store(r.is_ok(), SeqCst);
        log(format!("handed over: {:?}", r.as_ref().map_err(|e| e.code())));
        r
    }

    fn ReportResult(&self, status: NTSTATUS, sub: NTSTATUS, text: *mut PWSTR, icon: *mut CREDENTIAL_PROVIDER_STATUS_ICON) -> Result<()> {
        log(format!("Windows says {:08x} {:08x}", status.0, sub.0));
        crate::answered();
        // Windows shows its message behind our page, with an OK button. The words go on our page instead.
        let (mut words, mut sign) = (PWSTR::null(), CPSI_NONE);
        if let Some((c, _)) = &self.inner {
            let _ = unsafe { c.ReportResult(status, sub, &mut words, &mut sign) };
        }
        let words = if words.is_null() { String::new() } else { unsafe { take(words) } };
        unsafe {
            *text = if words.is_empty() { PWSTR::null() } else { give(&words)? };
            *icon = sign;
        }
        overlay::result(status, if words.is_empty() { "Try again" } else { &words });
        Ok(())
    }
}

/// The form in which Windows takes a name and a password: one block, with the places of the texts counted from its start.
unsafe fn pack(name: &str, password: &mut [u16], unlock: bool) -> Result<(*mut u8, u32, u32)> {
    unsafe {
        let mut lsa = HANDLE::default();
        LsaConnectUntrusted(&mut lsa).ok()?;
        let kind = b"Negotiate";
        let (mut package, s) = (0, LSA_STRING { Length: kind.len() as u16, MaximumLength: kind.len() as u16, Buffer: PSTR(kind.as_ptr() as *mut u8) });
        let r = LsaLookupAuthenticationPackage(lsa, &s, &mut package);
        let _ = LsaDeregisterLogonProcess(lsa);
        r.ok()?;
        let (domain, user) = name.split_once('\\').unwrap_or(("", name));
        let texts: [Vec<u16>; 2] = [domain.encode_utf16().collect(), user.encode_utf16().collect()];
        let all: [&[u16]; 3] = [&texts[0], &texts[1], &password[..password.len() - 1]];
        let head = size_of::<KERB_INTERACTIVE_UNLOCK_LOGON>();
        let size = head + all.iter().map(|t| t.len() * 2).sum::<usize>();
        let p = CoTaskMemAlloc(size) as *mut u8;
        if p.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        std::ptr::write_bytes(p, 0, size);
        let mut at = head;
        let mut places = all.iter().map(|t| {
            std::ptr::copy_nonoverlapping(t.as_ptr().cast::<u8>(), p.add(at), t.len() * 2);
            let s = LSA_UNICODE_STRING { Length: t.len() as u16 * 2, MaximumLength: t.len() as u16 * 2, Buffer: PWSTR(at as *mut u16) };
            at += t.len() * 2;
            s
        });
        let (d, u, w) = (places.next().unwrap(), places.next().unwrap(), places.next().unwrap());
        (*(p as *mut KERB_INTERACTIVE_UNLOCK_LOGON)).Logon = KERB_INTERACTIVE_LOGON {
            MessageType: if unlock { KerbWorkstationUnlockLogon } else { KerbInteractiveLogon },
            LogonDomainName: d,
            UserName: u,
            Password: w,
        };
        Ok((p, size as u32, package))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn online_accounts() {
        assert!(online("MicrosoftAccount\\somebody@example.com") && online("AzureAD\\Somebody"));
        assert!(!online("MY-PC\\Public") && !online("Public") && !online(""));
    }
}
