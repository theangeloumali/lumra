# Removes Lumra and puts back everything install.ps1 changed. Your settings and pins stay unless you add -All, which also removes the notes of the widgets.
param([switch]$All)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\tools\common.ps1"
Stop-Shell
if (Test-Path $Exe) { Start-Process $Exe restore -Wait; Start-Process $Exe lock-restore -Wait; Start-Process $Exe folders-restore -Wait }   # makes sure the Windows taskbar, Windows' own banners and the lock screen picture are back
Remove-ItemProperty $RunKey 'Lumra' -ErrorAction SilentlyContinue
[void](& "$PSScriptRoot\tools\start-menu.ps1" -Remove)
if (Test-Path $Before) {
    $b = Get-Content $Before -Raw | ConvertFrom-Json
    foreach ($v in $b.values) { Set-Old $v }
    if ($b.walls) { Restore-Walls $b.walls } elseif ((Read-Value 'HKCU:\Control Panel\Desktop' 'WallPaper') -like "$Home2*") { Set-Wallpaper $b.wallpaper }
    Remove-Item $Before
}
foreach ($f in 'lumra.exe', 'folds-dark.png', 'folds-light.png', 'dunes-dark.png', 'dunes-light.png', 'Inter.ttf', 'Inter-LICENSE.txt', 'hotkey.txt', 'started.txt', 'timer.txt', 'lock.txt', 'lock.before') { Remove-Item (Join-Path $Home2 $f) -ErrorAction SilentlyContinue }
if (Test-Path "$Home2\files") { Remove-Item "$Home2\files" -Recurse -ErrorAction SilentlyContinue }   # the names of your files, for the search
if ($All) { foreach ($f in 'config.toml', 'pins.txt', 'folders.txt', 'wallpapers.txt', 'files-view.txt', 'files-sidebar.txt', 'files-tags.txt', 'note.txt', 'note-?.txt') { Remove-Item (Join-Path $Home2 $f) -ErrorAction SilentlyContinue } }
'Removed. Windows is back to how it was.'
