# Lumra Sign-in

A page for signing in to Windows 11 and unlocking it that looks like the lock screen of a Mac, with the wallpaper, a glass clock, your
picture, your name and a field for the PIN or the password.

It is a Windows "credential provider", which means it runs inside Windows' own sign-in screen. It is tested in a virtual
machine, and in use on one real PC since 26 December 2026. `signin.exe install` refuses to run outside of the virtual
machine without `--on-this-pc`.

**Before you put it on a real PC:** read [when you cannot get in](#when-you-cannot-get-in) and keep it open on your phone. Know
your password, not only your PIN. There is no warranty.

## Putting it in, switching it off, taking it out

Download `lumra-signin-<version>-x64.zip` from [Releases](https://github.com/theangeloumali/lumra/releases/latest) and extract it, or
build it with `bash pack.sh`, which puts everything into `target/pack`. In that folder, in a terminal:

    signin install [pin | password] [--straight]
    signin off
    signin on
    signin status
    signin remove

Windows asks for administrator rights before each change. `--straight` takes away Windows' clock picture, so Win+L goes
straight to the page. After installing there is also "Lumra Sign-in" in the Start menu, which switches the page on or off,
and in Settings > Apps, which removes it.

What it changes: the folder `C:\Program Files\lumra-signin`, the two registry keys of a credential provider, the Start menu
entry, the entry in Settings > Apps, `ShowStatus` in `HKEY_USERS\.DEFAULT\Software\Microsoft\CTF\LangBar`, and with
`--straight` the policy `NoLockScreen`. `off` takes back the registry keys, the policy and `ShowStatus`, `remove` takes
back everything. A file that is in use goes to `C:\Windows\Temp` and is deleted when the
PC restarts.

`ShowStatus` hides Windows' old language bar ("EN English ...") on the sign-in screen. Windows shows it there when there
is more than one keyboard layout and the old bar is chosen, whatever you have set for your own desktop. Changing the
layout with Windows+Space still works.

## When you cannot get in

1. **Esc**, or a click on the line at the bottom, brings Windows' own sign-in.
2. **Wait ten seconds.** If the page is frozen, it is closed by itself, and stays away from then on.
3. **Restart the PC**, with the power button if you have to. When nobody got in with the page, the next start shows
   Windows' own sign-in. Then switch it off in the Start menu. (If the page was only there for unlocking, the restart
   shows it once more, and a second restart does it.)
4. If even that does not work: hold Shift while you click Restart on the sign-in screen, then Troubleshoot, Advanced
   options, Command Prompt, and `ren "C:\Program Files\lumra-signin" off`. Without its folder the page does not exist for
   Windows. (The disk can have another letter there, and Windows may want the BitLocker key.)

## How it works

- It is there for unlocking, after a start of the PC and after signing out. While nobody is signed in, the one who was
  last stands in the middle.
- When it comes with nobody signed in, it first writes a note to the disk, and takes it away when somebody gets in or
  goes on with Windows' own screen. A note that is still there after a restart means that somebody was stuck. Then that
  whole start is for Windows' own sign-in.
- Else the account that is signed in stands in the middle, the others beside it. A click on one, or Left and Right, brings it
  to the middle, and then its PIN or password signs it in. The programs of the first account keep running, as always when
  you switch accounts in Windows. An account without a password only needs Enter.
- What was typed for one account is wiped when another one comes to the middle, and is never handed over for another.
- Accounts that Windows hides on its own sign-in screen are not there either.
- Right after a start, Windows' PIN part takes about a second to get ready. The page does not wait for it: it is there
  first, takes what is typed, and keeps Enter until that part is ready. When it says that it cannot be used, Windows' own
  screen goes on. What Windows shows before it asks us (the log has the time) cannot be covered.
- A password goes straight to Windows. A PIN goes to Windows' own PIN part, which checks it. What is typed is never
  written down, not even its length, and is wiped from memory right after.
- Windows' own ways to sign in stay. After Esc Windows shows the one that was used last.
- Windows' own screen also takes over after three wrong tries, when Windows gives no answer, when it says anything other
  than "right" or "wrong", and when this program makes a mistake.
- Two crashes, or a page that does not move for eight seconds, and it stays away until `signin on`.
- The sign-in screen has all rights, so only administrators can change the files that it loads.
- The drawing comes from [the desktop](..) (`src/page.rs`), so both look the same.

One part is not documented by Microsoft: the PIN part only works with a kind of listener that Windows does not describe
(`C4A56475-D6F5-43E3-80AE-1AA99833CC05`). We hand it the one of the sign-in screen. An update of Windows can change that.

## Testing

`vm/vm.sh` has the controls for the test VM. All tests press keys only inside the VM.

- `vm/all.sh`: right and wrong PIN and password, three wrong ones, Esc, clicks, and crashes on purpose.
- `vm/tool.sh`: installing, protection of the files, off, on, a frozen page, a missing folder, and removing.
- `vm/more.sh`: a long wait, another screen size.
- `vm/lockedout.sh`: the power button while the page is frozen, then off through the Start menu.
- `vm/accounts.sh`: two accounts, and the page is for the one that is signed in.
- `vm/others.sh`: going from account to account and back, with a PIN, a password, a wrong one and none at all.
- `vm/first.sh`: a start of the PC and signing out, and the ways out there: Esc, the power button, crashes, a frozen page.
- `vm/bar.sh`: the language bar goes and comes back. `vm/bar.ps1` makes the VM show one first.

Not tested: another screen plugged in while locked, face or fingerprint, going to another account that is a Microsoft
account, and an update of Windows.

## Measured on 26 December 2026

- On an i5-13500HX at 1920 x 1200, drawn without showing it: the whole page 84 to 124 ms, one key 2.8 ms.
- In the test VM with one core at 1024 x 768: the page is there 353 to 650 ms after Windows asks for it. The sign-in
  screen uses 100 MB with the page and 88 MB without it.
- A page that was frozen on purpose was gone after 11 seconds.
