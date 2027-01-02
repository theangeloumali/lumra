# Lumra

A light, macOS style desktop for Windows 11: menu bar, Dock, Island, search, Overview and more, in one small program written in Rust.

**[Download](https://github.com/theangeloumali/lumra/releases/latest)** · [Guide](docs/GUIDE.md) · [Changes](CHANGELOG.md)

[![Lumra in 30 seconds: the Dock, the Island, search, Overview, Control Center and widgets, dark and light](docs/promo.webp)](https://github.com/nylla8444/lumra/releases/download/v0.2.0/lumra-video.mp4)

<sub>[The same with sound](https://github.com/nylla8444/lumra/releases/download/v0.2.0/lumra-video.mp4) (mp4, 9 MB)</sub>

- **Light.** About 30 MB of memory with frosted glass, and about 130 MB with liquid glass, which needs the graphics card. See [the numbers](#the-numbers).
- **Native.** No browser engine, and no graphics card needed.
- **Careful.** Nothing is injected into other programs or into Windows. No administrator rights are needed.
- **Yours.** A settings window, and one text file behind it.
- **Private.** It sends nothing about you or your PC, and only goes online to look for updates when you let it.
- **Easy to undo.** Quit it, and the Windows taskbar is back. Uninstall it, and Windows' settings are as before.

## What is in it

| | |
|---|---|
| **Menu bar** | clock, battery, sound, Wi-Fi, and the icons of other programs if you like |
| **Island** | music, volume, charging, and quick timers |
| **Dock** | at the bottom, left or right; drag to rearrange, folders that open on the spot, hiding, the genie effect |
| **Search** (Alt+Space) | apps, files on all drives, sums, settings, and what you copied |
| **All apps** (Alt+A or the Windows key) | the app grid |
| **Overview** (Windows+Tab) | all windows at once, still live, and virtual desktops |
| **App switcher** (Alt+Tab) | one icon per app, as on a Mac |
| **Control Center** | Wi-Fi, Bluetooth, dark mode, brightness, sound |
| **Notification Center** | notifications stacked by app, a calendar, and banners |
| **Widgets** | clocks, calendar, battery, processor and memory, notes |
| **Files, Preview, Activity Monitor** | light windows for files, for pictures and PDFs, and for what is running |
| **Game mode** | keeps quiet while you play, and slows down the programs you choose |
| **Sign-in page** | a second, separate program, see [below](#the-sign-in-page) |

## Coming from mac-shell

That was the name of this project until 0.1.0. Download the new version and run its `Install.cmd`: your settings, pins, notes and wallpaper come along.

## Pictures

They were taken on a real screen, with a copy that leaves out private things: the files, notifications, notes, songs and copied texts are made up, the drives have other names, and only ordinary Windows programs are listed. The dark wallpaper is drawn for these pictures and is not in the download.

**The desktop, dark and light**

![The desktop in dark: Files, widgets, the menu bar with the Island, and the Dock](docs/dark.jpg)

![The same desktop in light](docs/light.jpg)

**The menu, Control Center and Notification Center**

![The menu at the top left, Control Center, and Notification Center with a calendar](docs/panels.jpg)

**The Island**: the volume, the charger, the player, quick timers, a running timer, and both at once

![Six states of the Island](docs/island.jpg)

**Search**: an app, a sum, and what was copied

![The search box with an app, with a sum and with the clipboard history](docs/search.jpg)

**All apps, and a folder opened from the Dock**

<p>
<img src="docs/apps.jpg" width="49%" alt="The app grid with a search field">
<img src="docs/dock.jpg" width="49%" alt="A folder in the Dock that shows its files">
</p>

**Overview and the app switcher**

![Overview with five windows and two desktops](docs/overview.jpg)

![The app switcher with five apps](docs/switcher.jpg)

**Widgets**, while they are edited

![Six widgets on the desktop, and the gallery to choose more from](docs/widgets.jpg)

**Activity Monitor and Preview**

<p>
<img src="docs/activity.jpg" width="49%" alt="Activity Monitor with the processor use of each program">
<img src="docs/preview.jpg" width="49%" alt="Preview with a picture">
</p>

**Desktop Settings**: four of the nine pages

![The pages Appearance, Dock, Island and Game Mode](docs/settings.jpg)

## The numbers

Measured on 29 December 2026 on one laptop with Windows 11, an Intel Core i5-13500HX and 32 GB of memory. Yours will differ.

**Finding a file by its name**, the first nine results, with six different searches:

| | Lumra | Windows' own index |
|---|---|---|
| the word is anywhere in the name | **9 to 20 ms** | 140 to 860 ms |
| a word in the name starts with it | **9 to 20 ms** | 13 to 50 ms |
| files it knew about | 150,000 on both drives | 147,000, none of them on the second drive |

So it is about as fast as Windows' index at what that is best at, and many times faster at the rest. The first list of both drives takes about 3 seconds to make, and bringing it up to date less than a millisecond.

**What the glass costs.** Measured on 2 January 2027 on a PC with an AMD Ryzen 9 5950X, an NVIDIA graphics card and a 4K screen at 150%, with other programs running. One or two runs of each, so take small differences as chance.

| | Frosted glass | Liquid glass |
|---|---|---|
| Memory 75 seconds after starting | 29 MB | 130 to 133 MB |
| Processor while the mouse moves along the Dock | 7% of one core | 14 to 18% of one core |
| Processor while a window moves behind the Dock | nothing | 5 to 7% of one core |
| Processor at rest | under 1% of one core, mostly | under 1% of one core |

Desktop Settings > Glass switches between them. With an app in full screen, the liquid glass gives its memory back.

**Next to similar programs.** Only Lumra was measured here. The others are what their makers publish, on other PCs and with other features, so take it as a rough picture.

| | Memory | Download |
|---|---|---|
| **Lumra** (measured as 0.1.0, without liquid glass) | 24 MB after starting, 30 MB after six hours | 5.7 MB |
| [WacOS](https://github.com/smartworldarafath/WacOS) | 350 to 500 MB, and about 100 MB for its file window | not stated |
| [Muelle 0.1.55](https://github.com/crafter-station/Muelle) | not stated | 8.3 MB |
| [Seelen UI 2.9.0](https://github.com/eythaann/Seelen-UI) | not stated | 45.4 MB |
| [Everything](https://www.voidtools.com/faq/) (only file search) | about 35 MB for 250,000 files | not stated |

**Processor:** 0.1 to 0.2% of the whole processor (2 to 5% of one core) while the laptop was in use.

[How to measure it yourself](docs/TESTS.md#measuring)

## Install

You need Windows 11, 64-bit.

1. Download `lumra-<version>-x64.zip` from [Releases](https://github.com/theangeloumali/lumra/releases/latest) and extract it.
2. Double-click **Install.cmd**. It installs for you only and needs no administrator.

Windows will probably warn you: the program is new and not signed, because a certificate costs money every year. If you would rather not trust a download, [build it yourself](#build-it-yourself). `SHA256SUMS.txt` beside the downloads has their checksums.

**What the installer changes.** It copies Lumra to `%USERPROFILE%\.config\lumra`, starts it with Windows and adds it to the Start menu. It also does four things you can leave out, by running `Install.cmd` in a terminal with these words behind it:

| Also does this | Leave it out |
|---|---|
| sets the wallpaper | `-KeepWallpaper` |
| turns off Windows' suggestions, ads and silent app installs | `-KeepSuggestions` |
| stops Windows from holding back the programs that start with it | `-KeepDelay` |
| takes widgets and tips off the lock screen | `-KeepLockScreen` |

The old values are written down first.

**To update**, open **⌘, Software Update...** and click **Check Now**. When there is a newer version, **Update...** downloads and installs it. If the new one does not start, the earlier one comes back. Your settings and your wallpaper stay. Versions before 0.2.4 do not have this yet: download the new one and run its `Install.cmd`, which always works too.

**To remove it**, open **⌘, Desktop Settings, Lumra** and choose **Uninstall...**. It puts back everything above. Your settings stay in `%USERPROFILE%\.config\lumra`; **Delete All...** removes them too. `Uninstall.cmd` and `Uninstall.cmd -All` in the folder of the download do the same.

## First steps

- **⌘** at the top left has the settings, Lock Screen, and **Quit Lumra**. To start it again, press the Windows key, type `Lumra` and press Enter.
- Right-click an icon in the Dock to keep it there. Drag the icons to move them.
- **⌘, Edit Widgets...** puts widgets on the desktop.
- Hide the Dock, move it to a side, or change its size under **⌘, Desktop Settings, Dock**.

The [guide](docs/GUIDE.md) explains every part and every setting.

## If something goes wrong

If Lumra crashes, a tiny second process brings the Windows taskbar back and starts it again. It gives up after three crashes in a minute. To bring the taskbar back by hand:

```powershell
& "$env:USERPROFILE\.config\lumra\lumra.exe" restore
```

## Good to know

- **It is young.** It is in daily use on one laptop with Windows 11, and was tried in a virtual machine. Other PCs may show things nobody has seen yet. Please [open an issue](https://github.com/nylla8444/lumra/issues).
- Every screen has the menu bar and the Dock. Search, the island and widgets are on the main one.
- Windows keep their own buttons, and other programs' File and Edit menus stay where they are. Both would need code inside other programs.
- **Games:** it makes way for full-screen games and does not touch them. No maker of anti-cheat software has said whether they mind programs like this one, so decide for yourself.
- The texts are in English. Dates follow your Windows.

There is a [longer list](docs/GUIDE.md#limits).

## The sign-in page

![The sign-in page in a virtual machine, with test accounts](docs/sign-in.jpg)

A second program makes Windows' sign-in and unlock screen look like that of a Mac. It is **not** part of Lumra's installer: each works without the other.

> **Be careful with this one.** Windows loads it into its own sign-in screen. It has several ways back to Windows' own sign-in, but it was only used on one real PC and in a virtual machine. Read [its README](signin/README.md) first, above all [when you cannot get in](signin/README.md#when-you-cannot-get-in).

## Privacy

- Lumra sends nothing about you or your PC over the internet. A web search opens in your browser.
- **Updates:** Lumra asks GitHub for the newest version when you click Check Now or Update, or once a day when you switch that on (it is off at first). It only reads files of this project there. As with every visit, GitHub sees your IP address, and that the program is called Lumra. What is downloaded has to match the checksum beside it on GitHub, or nothing is installed.
- What you copied is only remembered when you switch that on, only in memory, and never written to the disk. It is gone after 8 hours, when Lumra ends, or when you switch it off. What programs mark as private, as password managers do, is left out. A password copied from a program that does not mark it is kept like any other text.
- The Island reads the title, artist and cover of the song from Windows. They are only kept in memory, and `island.music = false` stops it.
- Alt+Tab, Windows+Tab and the Windows key need a keyboard hook. It only reacts to those and to the keys used while switching, and never stores a key or passes it on. It also sends one unused key and one empty mouse movement, so that menus stay closed and Windows allows the switch.
- Notifications are read while Notification Center is open, and while the badges on the Dock (on at first) or our own banners are on. What they say is never saved. For the badges, Lumra keeps the names of apps and when you last looked at them, in `badges.txt` in the settings folder. `dock.badges = false` stops that and removes the file.
- The networks nearby are read only while the Wi-Fi list is open and are not saved. Windows only shows them while its Location setting is on, and may mark Lumra there as a program that asked.

## Build it yourself

You need [Rust](https://rustup.rs) with the MSVC tools.

```powershell
git clone https://github.com/theangeloumali/lumra
cd lumra
cargo build --release
.\Install.cmd
```

`cargo test` runs the unit tests, and [docs/TESTS.md](docs/TESTS.md) describes the others. `tools/release.ps1` builds the files for a release.

## License and credits

[MIT](LICENSE). The text is set in [Inter](https://github.com/rsms/inter) by The Inter Project Authors, under the SIL Open Font License (`assets/Inter-LICENSE.txt`). Inter is opened by Lumra alone and is not installed in Windows. The wallpapers and symbols are its own. What else is inside is in [THIRD-PARTY.txt](THIRD-PARTY.txt).

Lumra is not made by Apple or Microsoft and has nothing to do with them. macOS and Mac are trademarks of Apple Inc. Windows is a trademark of Microsoft.
