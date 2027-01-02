# Removes Lumra and puts back everything install.ps1 changed. Your settings and pins stay unless you add -All, which also removes the notes of the widgets.
# With -Window it says in a window how it went: the settings window starts the copy that install.ps1 left on this PC like that.
param([switch]$All, [switch]$Window)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\tools\common.ps1"
try {
    if (-not (Stop-All)) {
        if (Test-Path $Exe) { explorer.exe $Exe }
        throw 'Lumra is still busy, maybe with copying files. Nothing was removed. Try again when it is done.'
    }
    if (Test-Path $Exe) { Start-Process $Exe restore -Wait; Start-Process $Exe lock-restore -Wait; Start-Process $Exe folders-restore -Wait }   # makes sure the Windows taskbar, Windows' own banners and the lock screen picture are back
    Remove-ItemProperty $RunKey 'Lumra' -ErrorAction SilentlyContinue
    [void](& "$PSScriptRoot\tools\start-menu.ps1" -Remove)
    if (Test-Path $Before) {
        $b = Get-Content $Before -Raw | ConvertFrom-Json
        foreach ($v in $b.values) { Set-Old $v }
        if ($b.walls) { Restore-Walls $b.walls } elseif ((Read-Value 'HKCU:\Control Panel\Desktop' 'WallPaper') -like "$Home2*") { Set-Wallpaper $b.wallpaper }
        Remove-Item $Before
    }
    # Something may hold the program for a moment after it has ended, such as a virus scanner.
    for ($i = 0; $i -lt 20 -and (Test-Path $Exe); $i++) { Remove-Item $Exe -ErrorAction SilentlyContinue; if (Test-Path $Exe) { Start-Sleep -Milliseconds 300 } }
    foreach ($f in 'folds-dark.png', 'folds-light.png', 'dunes-dark.png', 'dunes-light.png', 'Inter.ttf', 'Inter-LICENSE.txt', 'hotkey.txt', 'started.txt', 'timer.txt', 'lock.txt', 'lock.before', 'badges.txt', 'welcome.txt', 'update.txt', 'lumra.old') { Remove-Item (Join-Path $Home2 $f) -ErrorAction SilentlyContinue }
    foreach ($d in "$Home2\files", "$Home2\update", "$Home2\uninstall") { if (Test-Path $d) { Remove-Item $d -Recurse -Force -ErrorAction SilentlyContinue } }   # the names of your files, for the search, and the copy of this script
    if ($All) { foreach ($f in 'config.toml', 'pins.txt', 'folders.txt', 'wallpapers.txt', 'files-view.txt', 'files-sidebar.txt', 'files-tags.txt', 'note.txt', 'note-?.txt') { Remove-Item (Join-Path $Home2 $f) -ErrorAction SilentlyContinue } }
    if ((Test-Path $Home2) -and -not (Get-ChildItem $Home2 -Force)) { Remove-Item $Home2 }
    $text = if (Test-Path $Exe) { "Removed, and Windows is back to how it was. Only this file is in use: $Exe" } else { 'Removed. Windows is back to how it was.' }
    if (-not $All) { $text += "`n`nYour settings are still in $Home2, in case you come back." }
    if (Test-Path "$env:ProgramFiles\lumra-signin") { $text += "`n`nLumra Sign-in is a program of its own and is still there. Settings > Apps removes it." }
    Say $text 64
} catch {
    if (-not $Window) { throw }
    Say "$($_.Exception.Message)" 48; exit 1
}
