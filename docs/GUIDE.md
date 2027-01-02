# Guide

Everything Lumra does, and how to change it. The short version is in the [README](../README.md).

## Use

- **Alt+Space** opens search: apps, sums, Windows settings pages, files and the web. Files and folders are found by name on all built-in drives, not only where Windows' own index looks. Every word has to be in the name, or in the name of a folder around it (`school report`), in any order. Lumra keeps its own list of names (one small file per drive in the `files` folder of the settings folder) and brings it up to date from the change journal of the drive when you open the box, so nothing runs in between and no administrator rights are needed. A drive without such a journal, for example one in FAT32 or exFAT, is read again from the start, at most every ten minutes, so a new file there can take that long to appear. Left out are hidden files, folders that belong to programs (Windows, Program Files, AppData, node_modules, folders that start with a dot and so on) and those in `search.skip`. What is written inside files is not searched.
- **What you copied**: switch on "Remember what I copied" in Desktop Settings > Search. Then the round button beside the empty search box, Ctrl+4, the right arrow or **Alt+Shift+V** shows the texts and files you copied in the last 8 hours, up to 50. Type to find one. Enter or a click pastes it into the window you came from, Ctrl+Enter only copies it, Delete forgets it, and the last line forgets all. Pictures are not kept.
- **Alt+A**, or the colourful first dock icon, shows all apps.
- Click a dock icon to open an app or bring all its windows to the front. When it is in front already, a click minimises its only window, or lists its windows if it has several. Right-click for its windows, for what the app itself offers there, such as a new private window, to quit it, and for the settings of the dock. Right-click the bin and choose **Empty Recycle Bin...** to empty it; Windows asks first.
- **The dock has the apps of your taskbar**, in the same order. Pin, unpin or move an app in Windows and the dock follows. Apps you keep only in the dock stay, and what you arrange in the dock stays too. Lumra only reads the taskbar and never changes it. To keep the two apart, choose **My own** in Desktop Settings > Dock Apps.
- **Right-click the empty desktop or the top bar** for the settings, the wallpaper and the widgets. On the desktop there are also New Folder, Get Info and Sort By. Hold Shift for Windows' own menu, or choose **Show More Options**. Icons on the desktop keep their own menu.
- **An app that wants your attention** hops in the dock, and keeps an orange dot until you look at it. When an admin prompt waits behind other windows, a **shield** hops there. Click it to open the prompt. Lumra only brings it to the front and cannot answer it. An admin prompt that Windows opens at once, with a dark screen, needs no shield.
- An icon hops until its app is open. A minimised window bends into its icon and comes back out of it, like the genie on a Mac. Click the icon again on the way to turn it round. `minimize = "scale"` or Settings > Dock gives the simpler way back.
- A **red badge** on an icon counts the notifications of that app that came since you last had it in front. It goes when you open the app or clear them in Notification Center. It counts what Windows shows as notifications, not unread mail or chats, and works once Lumra may read notifications: Windows asks when you open Notification Center for the first time. With several screens it shows on the Dock of each. Settings > Dock switches it off.
- A **grey dot** under an icon: the app has no window any more, but still runs, as chat programs do. Right-click it and choose **Stop Running in Background** to end it. It is asked in the way Windows asks when you sign out, and ended after two seconds if it is still there.
- **Folders in the dock** stand beside the bin. At first there is Downloads. Click one to see what is in it: files open, folders open on the same sheet, and a second click or Escape closes it. The arrows, Enter and Backspace work too. Right-click it to sort it or to take it out of the dock. Drag a folder into the dock to add it, or right-click the space between the icons and choose **Add Folder...**. There is room for 8. They are listed in `folders.txt` in the settings folder.
- Drag a dock icon to move it. Drag an open app to the left of the divider to keep it in the dock, and drag an icon high above the dock to remove it. Escape cancels.
- **Alt+Tab** switches between apps as on a Mac: tap it for the previous app, or hold Alt to see all of them. Tab, Shift+Tab, the arrows or the mouse choose, Escape cancels, Q quits and H hides the selected app.
- **Windows+Tab** shows all open windows at once, still live. Click one, or choose with the arrows and Enter. Escape, a click between them or Windows+Tab again goes back. The row at the top has Windows' virtual desktops: click one to go there, or the plus for a new one. Minimised windows stay in the dock.
- The **Windows key** on its own opens all apps, and closes them again. All other shortcuts with it, such as Windows+L, work as before, and so does Windows+E until you let Files open your folders. For this, Windows+Tab and Alt+Tab Lumra sees which keys are pressed while it runs. It only acts on these shortcuts, and no key is ever stored, logged or sent anywhere.
- To hide the dock when it is not used: right-click the space between its icons, or open the ⌘ menu, and choose **Turn Dock Hiding On**. Rest the mouse at the edge where the dock stands to bring it back. Windows then get the whole screen.
- To move the dock, right-click the space between its icons and choose Left, Bottom or Right under **Position on Screen**, or use Desktop Settings > Dock. At the sides, names and menus open beside the icons, and the icons get smaller earlier because the edge is shorter.
- The black pill in the middle of the menu bar is the **Island**. It grows to show a new song, the volume while it changes, the charger and a low battery. While music plays it keeps the cover and moving bars; click it for the player with pause, back and next, and click the song there to go to the program that plays it. It works with every player and browser that shows up in Windows' own media controls.
- Click the empty pill for the battery and **quick timers**. A running timer counts down in the pill; click it to pause or cancel. When it ends the pill grows and Windows' alarm sound plays for up to 30 seconds. Right-click the island to start a timer while music plays. `Lumra timer 90` starts one of 90 seconds, `timer 0` cancels it.
- After installing, a **welcome window** shows the main parts, and after an update it lists what is new. Each comes once. Open it again with **⌘ menu, What's New in Lumra...**. It needs no internet; only its button All Changes opens the page on GitHub in your browser.
- **Updates:** ⌘ menu, **Software Update...** opens Desktop Settings > Lumra. **Check Now** asks GitHub for the newest version, and **Update...** tells what is new, then downloads and installs it. Lumra closes for a moment and comes back. With **Look for updates once a day** (off at first) it asks by itself, and a blue dot beside ⌘ tells when there is a newer version. Nothing is installed until you say so. An update changes no settings of Windows. If the new version does not start, the earlier one comes back.
- **Desktop Settings > Lumra** shows your version and uninstalls Lumra. **Uninstall...** keeps your settings for next time, **Delete All...** removes them too, with your Dock icons, widgets and notes. Both ask first.
- **Activity Monitor** in the ⌘ menu (or in search) lists the programs that run, with their processor time and memory. Click a column to sort by it, type to search, and Delete or the cross asks before it stops the chosen one. Programs that Windows needs cannot be stopped there. It looks every two seconds, and not at all while it is minimised.
- The two-switch icon next to the clock opens **Control Center**: Wi-Fi, Bluetooth, dark mode, dock hiding, settings, and sliders for brightness, sound and the glass. Click the round button of Wi-Fi or Bluetooth to switch it. The rest of the Wi-Fi capsule opens the list of networks nearby: click one that this PC knows to join it. A new one opens Windows' own list, which asks for the password. The rest of the Bluetooth capsule opens Windows' list of devices.
- **Ctrl+Alt+Q**, or Lock Screen in the ⌘ menu, locks the PC. With the [sign-in page](../signin) (a program of its own) switched on, that page comes at once. Otherwise it is a screen as on a Mac: the wallpaper, a large glass clock, and your picture and name. Any key or click leads to Windows' own password box, so Lumra never sees your password. It is a screen saver that Windows starts and protects, and it never starts by itself. If it does not appear, the PC is locked in the normal way. **Win+L** cannot be changed and opens Windows' own lock screen.
- **Files** (`lumra files [folder]`): a light window for files. Folders open with File Explorer until you choose Files in Desktop Settings > Files. Then folders from the Dock, the desktop and Windows+E open here, and one you double-click inside File Explorer may do so too. This needs no administrator rights. Lumra keeps what was set before in `folders.before` and puts it back when you switch it off or uninstall. Programs that start `explorer.exe` themselves still get File Explorer, and the windows for opening and saving inside other programs stay those of Windows. Right-click a file and choose Tags... to give it colours, which the sidebar then lists; right-click one there to give it a name. Tags are kept in `files-tags.txt` in the settings folder, never in your files, and they stay with a file that gets another name or place on the same drive. On another drive it has none. Ctrl+I is Get Info, with the size of a whole folder. The sidebar has your folders, drives with free space and the Trash; drag a folder there to keep it. View as icons (Ctrl+1), list (Ctrl+2), columns (Ctrl+3) or gallery (Ctrl+4). In columns a folder opens beside the one it is in, and the left and right arrows go back and on. Ctrl+T opens a tab, Ctrl+Tab goes to the next one and Ctrl+W closes it; a click with the middle button opens a folder in a tab. Ctrl+Shift+P shows a preview of the chosen file at the side. Type in the search to find names in this folder and below. Space shows Quick Look, Enter opens, F2 renames, Ctrl+Shift+N makes a folder, Ctrl+D duplicates, Ctrl+Z undoes, Ctrl+H shows hidden files, Ctrl+N opens another window. Copy, cut, paste and dragging work with File Explorer. Delete always goes to the Recycle Bin, never further; where there is none, it refuses. "More..." in the right-click menu shows Windows' own menu. The look is kept in `files-view.txt` and your sidebar folders in `files-sidebar.txt`, both in the settings folder. Desktop Settings > Files has the view and the folder of new windows, the size of the icons, and what the sidebar shows. While a window shows a folder, the folders above it cannot be renamed.
- **Windows side by side**: Ctrl+Windows+Alt with an arrow moves the window in front to that half of the screen. A second arrow makes it a quarter, and the same arrow twice makes it a half again. With C it goes to the middle, with Enter it fills the screen, and with Backspace it goes back to where it was. Dragging a window to an edge is still done by Windows, and Lumra adds the same space around it. Windows of programs that run as administrator cannot be moved by Lumra.
- **Corners of the screen**: each one can show all windows, show the desktop or lock the PC when the mouse gets there. They are off until you choose something in Desktop Settings > Windows & Corners, and always off while a game or video has the whole screen.
- **More than one screen**: each has a menu bar and a Dock, in the size that fits its scaling. Desktop Settings > Screens chooses one screen for either, lets each Dock show only the windows on its own screen, and gives the others a Dock of another size. Screens are counted from the main one, then from left to right.
- **Screenshots**: Alt+Shift+3 takes the whole screen that the mouse is on, Alt+Shift+4 a part that you drag open, and Alt+Shift+5 a window that you click, without what lies in front of it. While you choose, Space changes between a part and a window, and Esc or the right button stops. The picture is saved in Pictures\Screenshots and copied, and a small one waits in the corner for five seconds: click it to open it, drag it into a chat or to another folder, where it then stays, or right-click it for more. Shortcuts, folder, PNG or JPEG, sound and time are in Desktop Settings > Screenshots. Nothing is sent anywhere. Windows' own Snipping Tool keeps Windows+Shift+S, and Print Screen too unless you give it to Lumra there.
- **Preview** shows pictures and PDFs in a light window: `lumra preview <file>`, or without a file to choose one. It reads PNG, JPEG, GIF, BMP, TIFF, ICO and PDF, and WebP, HEIC and AVIF when Windows has the codec. Zoom with Ctrl and the wheel, Ctrl +, -, 0 (fit) and 1 (real size), or a double-click. The left and right arrows go through the pictures of the folder, R turns the view, Ctrl+C copies, Esc closes. PDFs have a list of small pages at the side. To have it in Explorer's "Open with" list, run `tools/preview-open-with.ps1`; `-Undo` takes it out again. Your default programs stay as they are. Files are only read, never changed, and nothing is sent anywhere or remembered. Limits: only the first picture of a GIF, no text selection or search in PDFs, no PDFs with a password.
- **Widgets**: choose Edit Widgets... in the ⌘ menu to put glass cards on the desktop: a clock, a calendar, the date, the battery, processor and memory, and notes you can type in. Each comes in small and medium. Drag them anywhere, they snap to a grid and never overlap. They lie behind all windows. Right-click one to change its size or remove it. Nothing needs the internet, and without widgets this part costs nothing. Notes are plain text files in the settings folder.
- **Icons of other programs**: chat apps, VPNs, Steam and others put small icons into the Windows taskbar. With `tray = true` under `[bar]`, or the switch in Desktop Settings > Menu Bar, they appear in the menu bar, left of the other symbols. Click, double-click and right-click go to the program as in Windows. When there are many, a chevron shows and hides the rest; right-click it to choose which programs stay behind it. This is off by default because it is new: while it is on, programs find a window of Lumra before the Windows taskbar, and it passes everything on. When Lumra ends, they find the taskbar again. Small windows that programs open from their icon may still appear at the bottom, and tools that change the Windows taskbar may not work together with it.
- **Notification banners** (Settings > Menu Bar, off at first): a new notification slides in at the top right and leaves after five seconds, or stays while the mouse is on it. Click it to open the app, use the cross to clear it, or push it to the right to send it away; it then stays in Notification Center. There are none in full screen, while a recording covers the screen, in Do not disturb, or while the PC is locked. Meanwhile the window of Windows' own banners is fully transparent and lets the mouse through; their sounds stay, and no setting of Windows changes. It can be seen again as soon as you switch this off, quit, or Lumra crashes, and always after signing in again. Alarms, calls from Phone Link and questions of Windows keep Windows' banner, because they have buttons. Apps whose banners you switched off in Windows get none here either. This finds that window on an English Windows; in other languages both banners show. What a notification says is never saved or sent anywhere.
- Click the clock for **Notification Center**: your notifications, stacked by app, and a calendar. Click a stack to open it, the cross to clear it. It reads the same list as Windows, so what you clear is gone there too.
- Scroll on the menu bar to change the volume.
- Tray icons of other programs: **⌘ menu, Show Windows Taskbar**.

## Game mode

While a game has the whole screen, the desktop stops what nobody can see then: the menu bar, the dock and the widgets are not updated, and no banners appear. When you leave the game, also for a moment, everything goes on at once.

The programs you choose in Desktop Settings > Game Mode run slower meanwhile. They get a lower priority and what Windows calls efficiency mode, stay open, and have what they had before as soon as you leave the game. How they were stands in `slowed.txt` until then, so that a crash does not leave them slow (`lumra restore` undoes it too). Programs that run as an administrator cannot be changed. Windows, the sound, and programs of Riot and of known anti-cheat makers are never slowed, also when they are on the list.

The game itself is not opened or changed. Lumra asks Windows which program has the screen, and looks for it in the list of games that Windows keeps (`HKCU\System\GameConfigStore`, only read) or in the folders of Steam, Riot, Epic, GOG and Xbox. For any other program it reads the names of the files beside it, once, because most games come with some that nothing else has, such as `UnityPlayer.dll` or `steam_api64.dll`. Browsers, players and the like are never games.

When it still does not know, it asks, for example, "Was Chess a game?" at the top right after you leave a program that had the whole screen for a minute. It asks once for each program until the desktop starts again, and an answer is kept in the settings file. Both lists can be changed in Desktop Settings > Game Mode.

It cannot make the graphics faster. It helps when something else needs the processor at the same time.

## Settings

Choose **Desktop Settings** in the ⌘ menu, the gear in Control Center, or **Dock Settings** after a right-click on the space between dock icons. Every option is there. Type a few letters to find one, and **Reset This Page** at the top right sets a page back. **Ready-made look** under Appearance changes the glass, the sizes and the corners in one go. Sliders show their effect while you drag them. The **Wallpaper** page has the pictures of Lumra and of Windows and the last ones you used, and takes your own with **Add Photo...**. With several virtual desktops, Windows keeps a picture for each, and this changes the one you are on.

Everything is kept in one text file, `%USERPROFILE%\.config\lumra\config.toml`. Edit it by hand if you like (**Settings File...** in the window opens it, saves a copy, or takes the settings from a copy); saved changes apply within about two seconds.

| Setting | What it does |
|---|---|
| `look.theme` | `auto`, `light` or `dark` |
| `bar.enabled`, `dock.enabled`, `search.enabled` | the menu bar, the Dock and search themselves. Lumra starts again when one changes, and without the Dock there is the Windows taskbar |
| `search.web_address` | where the web search goes, up to the words. It has to begin with `https://` or `http://` |
| `look.accent` | the colour of chosen lines, buttons and sliders: `neutral`, `blue`, `purple`, `pink`, `red`, `orange`, `yellow` or `green` |
| `look.style` | `liquid`, `frosted` or `solid`. Liquid needs a graphics card with Direct3D 11 and about 90 MB more memory, most of which is given back while an app is in full screen. Where it does not work, the glass is frosted. Files, Preview, the settings and the widgets are always frosted |
| `look.bend`, `look.blur`, `look.shine` | liquid glass: how much the edge bends, how soft the picture behind is, and how bright the edge |
| `look.battery` | `true` keeps the glass liquid on battery |
| `look.glass` | 0 is clear, 1 is strongly tinted, as the Glass slider in Control Center |
| `look.corner` | corner roundness |
| `look.font` | `Inter`, which comes with Lumra, or the name of any installed font |
| `bar.height`, `bar.text`, `bar.clock_date`, `bar.clock_time` | size, text colour and clock format |
| `bar.show_cpu`, `bar.show_ram`, `bar.show_battery_percent` | extra readouts |
| `widgets.cards`, `widgets.seconds` | the widgets on the desktop, and the second hand of the clock |
| `bar.tray`, `bar.tray_hide` | the icons of other programs in the menu bar, and which of them stay behind the chevron |
| `notifications.banners` | our own banners for new notifications in place of Windows' |
| `island.enabled`, `island.idle` | the Island, and whether the small pill also shows when nothing happens |
| `island.music`, `island.volume`, `island.power` | what it shows |
| `island.player` | only listen to one program, for example `"spotify"` |
| `island.timers` | the quick timers in minutes, up to four, for example `"3 5 20 60"` |
| `island.sound` | ring when a timer ends |
| `dock.side` | the edge of the screen where the dock stands: `bottom`, `left` or `right` |
| `dock.size`, `dock.magnify`, `dock.gap` | icon size, growth under the mouse, space to the edge of the screen |
| `dock.autohide`, `dock.autohide_delay` | slide away when not used, and how long the mouse rests at the dock's edge to bring it back |
| `dock.icon_plates`, `dock.hide_windows_taskbar` | behaviour |
| `dock.badges` | a red badge with the number of new notifications on dock icons |
| `dock.apps` | the apps in the dock: `taskbar` (those pinned in Windows, and yours after them) or `own` |
| `dock.attention` | apps that ask for attention hop, and keep an orange dot |
| `dock.questions` | a shield for an admin prompt that waits behind other windows |
| `dock.app_actions` | what an app offers on the Windows taskbar, in its menu in the dock |
| `desktop.menu` | a right-click on the empty desktop opens Lumra's menu |
| `dock.background` | a grey dot under apps that go on running after their last window closed |
| `tiles.keys` | the keys that go with the arrows, for example `ctrl+win+alt` or `ctrl+alt`, `""` for none |
| `tiles.centre`, `tiles.fill`, `tiles.back` | the shortcuts for the middle, the whole screen and back, `""` for none |
| `tiles.gap` | the space around windows, 0 for none |
| `corners.top_left`, `corners.top_right`, `corners.bottom_left`, `corners.bottom_right` | `windows`, `desktop`, `lock`, or `""` for nothing |
| `shots.screen_hotkey`, `shots.area_hotkey`, `shots.window_hotkey` | the shortcuts for screenshots, for example `alt+shift+4` or `printscreen`, `""` for none |
| `shots.folder` | `pictures` (the folder Screenshots in it), `desktop`, `documents`, `downloads`, or the full path of a folder |
| `shots.format` | `png` or `jpg` |
| `shots.clipboard`, `shots.sound` | copies each one too, and the sound |
| `shots.stays` | how many seconds the small picture waits, 0 for none |
| `files.folders` | `explorer`, or `files` to open folders with Files |
| `files.view` | how a new window of Files opens: `last`, `icons`, `list`, `columns` or `gallery` |
| `files.start` | what it shows: `home`, `desktop`, `documents` or `downloads` |
| `files.tabs` | `false` opens folders in windows instead of tabs |
| `files.path_bar` | the way to the folder at the bottom |
| `files.preview` | a preview of the chosen file at the side |
| `files.hidden` | shows hidden files |
| `files.icon_size` | 32 to 160 |
| `files.sidebar_hide` | what the sidebar leaves out, for example `music / videos` |
| `files.tags_hide` | the colours you do not use, for example `purple / grey` |
| `files.tag_names` | names for the colours, for example `red=Urgent / blue=Clients` |
| `switcher.enabled` | `false` gives Windows' own Alt+Tab back |
| `overview.enabled` | `false` gives Windows' own Windows+Tab back |
| `search.windows_key` | what the Windows key opens on its own: `apps`, `search`, or `start` for Windows' Start menu |
| `screens.bar`, `screens.dock` | `all` for every screen, `main`, or a number from 2 |
| `screens.windows` | `own` lets a dock show only the windows on its screen |
| `screens.dock_size` | `same`, or the size of the dock on the other screens, 24 to 96 |
| `lock.mac_style` | **Lock Screen** in the ⌘ menu shows a large clock and your name, `false` gives Windows' own lock screen |
| `lock.hotkey` | shortcut for it, normally Ctrl+Alt+Q, `""` for none |
| `lock.display_off` | seconds until the display goes off on it, 60 as on Windows' own, `0` for never |
| `lock.wallpaper` | Windows' own lock screen shows the wallpaper and follows when it changes, `false` leaves it alone |
| `search.hotkey`, `search.apps_hotkey`, `search.files`, `search.web` | shortcuts and what is searched |
| `search.clipboard`, `search.clipboard_hotkey` | remember what was copied (off at first), and the shortcut that shows it |
| `game.enabled`, `game.when`, `game.games` | game mode: on at first, for games or for any full-screen app, and the file names of games it does not know |
| `game.ask`, `game.ask_after`, `game.not_games` | ask once after an app that could be a game, when it had the whole screen this many seconds, and the file names of those that are none |
| `game.slow` | programs that run slower during a game, with a slash between them (none at first) |
| `update.check` | ask GitHub once a day whether there is a newer version (off at first) |
| `search.skip` | names of folders that the file search leaves out, such as `"Games, Backup"` |

Dock icons are listed in `pins.txt` in the same folder, one per line, in order. Drag the icons to change the order, or right-click one to keep or remove it. What the taskbar had when the dock last followed it is in `taskbar-pins.txt`.

## Limits

- Other programs' File and Edit menus cannot be shown in the bar, and windows keep Windows' own buttons. Both would need code injected into other programs, which can upset game anti-cheat software.
- Each further screen runs a small copy of Lumra of its own, which takes memory. Search, the island, widgets, banners, the grid of apps and the icons of other programs are on the main screen only, and game mode only looks at that one.
- A window bends into its icon only on the main screen. On the others it is minimised the way Windows does it.
- More than one screen was tried with one monitor that was split in two, not yet with two real ones.
- Windows running as administrator cannot be minimised or closed from the dock.
- The password box and the lock screen of Win+L are still Windows' own. Clicking a notification in Notification Center opens the app, not the exact message. Quick replies and Focus are only in Windows' own panel.
- Windows also shows its own volume bar at the bottom when the volume changes.
- In a full-screen app a timer rings for 10 seconds, and the island shows it once you leave the full screen. With Lumra closed nothing rings; it tells you at the next start, up to 10 minutes later.
- The dock and the menu bar make way for full-screen apps. Recording the screen, for example with Snipping Tool, does not count as one, so they stay.
- Windows can only be moved to another virtual desktop in Windows' own view, because there is no documented way for other programs to do that.
- While a program running as administrator is in front, Windows' own Alt+Tab, Windows+Tab and Start menu appear. In full-screen apps and games they do too, unless `fullscreen = true` is set under `[switcher]`. That keeps the keyboard hook running during games, and no maker of anti-cheat software has said whether that is fine.
- Control Center changes the brightness of the built-in screen only. Passwords of new Wi-Fi networks stay in Windows' own list.
