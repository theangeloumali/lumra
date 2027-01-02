# Changes

The version is in `Cargo.toml` and `signin/Cargo.toml`, and a release has the tag `v` and that number. While it begins with 0, settings may still change between versions.

## Unreleased

- Every screen has a menu bar and a Dock, in the size that fits its scaling. Desktop Settings > Screens can put them on one screen only, let each Dock show just the windows on its screen, and make the Dock on the others smaller or larger. A full-screen app only hides what is on its own screen.
- Windows side by side: Ctrl+Windows+Alt and the arrows move a window to a half or a quarter of the screen, C to the middle, Enter fills the screen and Backspace goes back. Windows that you drag to an edge get the same space around them.
- Each corner of the screen can show all windows, show the desktop or lock the PC. Both are in Desktop Settings > Windows & Corners.
- Screenshots as on a Mac: Alt+Shift+3 for the screen, Alt+Shift+4 for a part and Alt+Shift+5 for a window. A small picture waits in the corner to be opened or dragged into a chat. Shortcuts, folder, format and the rest are in Desktop Settings > Screenshots.
- Folders can open with Files instead of File Explorer, also with Windows+E: Desktop Settings > Files > Open folders with. What was set before comes back when you switch it off or uninstall.
- Files has coloured tags with names of your own, listed in the sidebar. They stay with a file that is renamed or moved, and nothing is written into it. Ctrl+I shows a small window with its size, dates and tags.
- Files has columns and a gallery, tabs, and a preview of the chosen file at the side. Desktop Settings > Files has the view and the folder of new windows, the size of the icons, the path bar, hidden files and what the sidebar shows, and open windows follow at once.
- The names of chosen files in Files can be read with every accent colour. On the neutral one they were white on light grey.
- Every option has a switch in Desktop Settings now, also the menu bar, the Dock and search themselves. There is a search box at the top, and Reset This Page at the top right of a page that was changed.
- Ready-made looks under Appearance: Usual, Clear, Frosted, Dark and Compact. My Own, as Before brings your own look back while the window is open.
- Settings File... at the bottom saves a copy of all settings, or takes them from one, for example for another PC.
- A click on a Dock icon that wants attention opens the window that asks, also when the app has several.
- Menus, lists and buttons are neutral instead of blue. Desktop Settings > Appearance > Accent colour has blue and six more.
- The Dock, menus and panels are made of liquid glass: it bends what lies behind it at the edges, and light runs along the rim. Desktop Settings > Glass has Liquid, Frosted and Solid, and sliders for the bending, the blur, the light and the tint. On battery the glass is frosted, unless you switch that off.
- A right-click on the empty desktop, the top bar or any Dock icon leads to the settings.
- The bin in the Dock can be emptied with a right-click. The menu of an app has what the app offers on the Windows taskbar too, such as a new private window or recent folders.
- The Dock has the apps that are pinned to the Windows taskbar, in the same order, and follows when they change. Desktop Settings > Dock Apps switches this off.
- Apps that ask for attention hop in the Dock and keep an orange dot. An admin prompt that waits behind other windows shows as a shield.
- An open folder belongs to File Explorer in the Dock, also when another shortcut starts the same program. It appeared as "Windows Software Development Kit" when that was installed.
- A click beside an open menu closes it. In the shadow of the menu nothing happened, and sometimes nowhere.
- Preview shows PDFs at their right size when Windows makes everything larger. They were zoomed in, and the right and the bottom of each page were missing.
- A settings file that cannot be read for a moment, or that was saved in an older text encoding, no longer costs the other settings, and the desktop keeps the ones it has until then. The same goes for the apps and folders in the Dock, the sidebar of Files and the list of wallpapers.
- Uninstalling puts the earlier wallpaper back also when its path has letters that the PC's own code page does not know.
- Uninstalling brings a slideshow back, and the picture of each screen. Before, the wallpaper of Lumra stayed on all of them.
- The sign-in page no longer stays away after it was left quickly twice, with Esc or by signing in. Only crashes count.
- The sign-in page only shows pictures that the account itself may open, and does not follow links to other places.
- Search finds the files on drives in FAT32, such as the one of Google Drive. Before, it found none of them.
- Files dragged out of an archive arrive also on PCs where Windows shortens the name of the temp folder, such as `RUNNER~1`. Before, Files did not wait for them there, and the archive program could delete them too early.
- The release script writes its checksums in Windows PowerShell 5.1 too.

## 0.2.2, 31 December 2026

- Clicks beside and above the Dock reach the windows and the desktop below it.
- A hidden Dock stays while the mouse rests on it.
- Task Manager and other programs that run as administrator can be minimized and brought back from the Dock.

## 0.2.1, 31 December 2026

- The Dock and the Island appear when a full-screen window from before the start closes.
- The edges and letters of a window stay smooth while it bends into the Dock.

## 0.2.0, 30 December 2026

mac-shell is now **Lumra**, and Mac sign-in is **Lumra Sign-in**.

- Files, Overview and Island are the new names of the window for files, of all windows at once, and of the pill in the menu bar. Files has a new icon.
- `Install.cmd` brings your settings, pins, notes and wallpaper along from mac-shell, and `signin install` takes the page with the old name out. Nothing has to be uninstalled first.
- The folder is now `%USERPROFILE%\.config\lumra`, and commands start with `lumra` in place of `mac-shell`.

## 0.1.0, 29 December 2026

The first release, under the name mac-shell. Some parts have other names here than they had then.

- The desktop: menu bar, Island, Dock with folders, search in files on all drives, app grid, Overview, app switcher, Control Center, Notification Center and banners, widgets, Files, Preview, Activity Monitor, lock screen, game mode and a settings window.
- The sign-in page, as a program of its own.
