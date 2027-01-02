# Tests

`cargo test` runs the unit tests, and in the folder `signin` those of the sign-in page. GitHub runs both for every push and pull request, together with `test-before.ps1`.

The scripts in `tools` test the running program. Quit Lumra before you run them. Many show windows on the screen for a while, and real clicks only happen while one of Lumra's own windows is under the pointer (`guard.ps1`).

- `test-taskbar`, `test-mouse`, `test-search`, `test-daily`, `test-full` (screen recording and full-screen apps), `test-center` (Notification Center, with made-up notifications), `test-drag` (moving dock icons), `test-stack` (folders in the dock and grey dots, with the real mouse; `-Folder` drags one of your own), `test-game` (game mode, with a made-up game that covers the screen for half a minute), `test-game-kinds` (how it finds out what is a game), `test-clips` (what was copied; it uses the real clipboard and puts back what was there) and `test-hide` (for both, `-Mouse` also uses the real mouse).
- `test-switch` presses the real Alt+Tab on small windows of its own, so leave the keyboard alone for 20 seconds.
- `test-keys.sh`, `test-lists.sh` and `test-activity.sh` use real keys and a real mouse, and only do that in a virtual machine: for the Windows key and Windows+Tab, for the lists in the menu bar, and for Activity Monitor.
- `test-vm.sh` runs one of the other scripts on the desktop of that virtual machine.
- `test-dock-side` moves the dock to all sides of the screen.
- `test-screens` splits the screen into two with different scaling (`LUMRA_SCREENS`), and looks at the bars, the docks and what happens when one of the copies ends.
- `test-tiles` moves windows of its own with the keys and the mouse, and touches the corners of the screen.
- `test-twice` clicks the titles of the running menu bar twice with the real mouse.
- `test-widgets` adds, moves and removes widgets.
- `test-files` works with files that it makes itself, and sends one of them through the Recycle Bin and back.
- `test-preview` opens pictures and PDFs that it makes itself.
- `test-tray` tries the icons of other programs and only runs in a virtual machine.
- `test-welcome` checks that the welcome window comes once after installing and after an update. A copy under test only shows it when `welcome.txt` is in its settings folder.
- `test-update` looks for updates and downloads one from a folder instead of GitHub, and only writes down that it would install (`-Daily` also waits for the look that comes by itself). `cargo test github -- --ignored --nocapture` downloads the newest release from GitHub and checks it.
- `test-leave` presses the buttons on the Lumra page of the settings. A copy under test only writes down that it would uninstall.
- `test-badges` counts made-up notifications on dock icons (`-Side left` or `right` for a dock at the side) and checks that reading the real list does not bring the next look, and `test-windows` clicks on an app with three windows.
- `test-banners` shows banners for made-up notifications, and its copy only writes down when it would hide Windows' own.
- `test-hush` does that for real, next to real notifications, and `test-sound.sh` takes the sound card away and brings it back; both only run in a virtual machine.
- `test-control` switches everything in Control Center and puts it back (run it in a normal terminal).
- `test-settings` uses every kind of control in Desktop Settings.
- `test-island` tries the Island with a silent player of its own (`player.ps1`) and changes the volume by one step for a moment. It also runs timers, and mutes only its own copy when the alarm plays (`sound.ps1`).
- `test-click` clicks the island with the real mouse, after everything that brings another part to the front.
- `test-motion` films a window that is minimised and an app that starts.
- `test-apps` does that with six real programs, started with empty profiles and closed again.
- `test-glass` checks that the dock shows the colours that are behind it now.
- `test-rest` covers the screen with a full-screen window and checks that Lumra gives the memory of the liquid glass back, and that the dock comes back with glass and with the same colours.
- `test-ask` answers the question before a restart or shutdown, and the PC never really restarts: a copy with its own settings folder (`LUMRA_CONFIG`) only writes down what it would have done.
- `test-curtain` checks our lock screen without locking the PC. With `-Live` Windows starts it as a screen saver, without a password (run that in a normal terminal).
- `test-lock` checks that Windows' lock screen follows the wallpaper, without changing either of them.
- `lock-screen.ps1` turns the widgets and tips on the lock screen off or back on (`-Undo`), and as an administrator also the blur behind the password box (`-ClearSignIn`).
- `startup.ps1` shows how long after signing in Lumra was ready.
- `test-smooth` measures how evenly the dock follows the mouse, and `test-memory` what stays in memory after using the app grid.
- `test-start-menu.ps1` checks the Start menu entry (run it in a normal terminal), `test-install.ps1` checks that uninstalling restores every setting (with `-Own`, by the copy that the installer leaves on the PC), `test-wallpaper.ps1` checks that a slideshow, a picture for each screen and a picture whose file is gone all come back, `test-before.ps1` checks that the file it restores them from keeps every path, and `measure.ps1` measures memory and CPU.

The scripts that need a virtual machine use the one of the [sign-in page](../signin/README.md#testing), with the folders and names it had on the PC where this was written.

## Staying in sync with the original project

`tools/sync.ps1` shows what the [original project](https://github.com/nylla8444/lumra) has that this one does not, tries the merge without changing a file, and names the files that both sides changed. With `-Merge` it brings everything in on a new branch `sync/original-...`. When both sides changed the same lines, it stops there and tells how to go on or give up. It never pushes and never touches another branch. `test-sync` tries all of that on two small projects in the temp folder.

## Measuring

- `cargo test --release how_fast -- --ignored --nocapture` times Lumra's file search on your drives.
- `tools/compare-search.ps1` times Windows' own search with the same words. Both print only numbers, no names of files.
- `tools/measure.ps1` measures memory and processor time of a fresh copy. Quit Lumra first.
