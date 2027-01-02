# Installs Lumra for this user: copies it, starts it with Windows, adds it to the Start menu, sets the wallpaper,
# quiets Windows' ads and stops Windows from holding back the programs that start with it.
# Everything it changes is written to before.json first. uninstall.ps1 puts it all back.
param([switch]$KeepWallpaper, [switch]$KeepSuggestions, [switch]$KeepDelay, [switch]$KeepLockScreen)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\tools\common.ps1"
$new = "$PSScriptRoot\lumra.exe", "$PSScriptRoot\target\release\lumra.exe" | Where-Object { Test-Path $_ } | Select-Object -First 1   # in a download, or built here
if (-not $new) { throw 'Build it first: cargo build --release' }
Move-Old
New-Item -ItemType Directory -Force $Home2 | Out-Null
$first = -not (Test-Path $Before)   # later it is an update, and the wallpaper may be another one by now
if ($first) {
    $walls = Read-Walls
    Save-LostPictures $walls
    Save-Before ([ordered]@{
        saved     = (Get-Date).ToString('s')
        wallpaper = Read-Value 'HKCU:\Control Panel\Desktop' 'WallPaper'
        walls     = $walls
        values    = @()
    })
}
Stop-Shell
Copy-Item $new $Exe -Force
foreach ($f in 'folds-dark.png', 'folds-light.png', 'Inter.ttf', 'Inter-LICENSE.txt') { Copy-Item "$PSScriptRoot\assets\$f" $Home2 -Force }
# Desktop Settings > Lumra uninstalls with this copy, so nobody has to keep the download.
New-Item -ItemType Directory -Force "$Home2\uninstall\tools" | Out-Null
Copy-Item "$PSScriptRoot\uninstall.ps1" "$Home2\uninstall" -Force
foreach ($f in 'common.ps1', 'start-menu.ps1') { Copy-Item "$PSScriptRoot\tools\$f" "$Home2\uninstall\tools" -Force }   # uninstall.ps1 needs them
Set-ItemProperty $RunKey 'Lumra' "`"$Exe`""
[void](& "$PSScriptRoot\tools\start-menu.ps1")
if (-not $KeepSuggestions) { Set-Off $Quiet }
if (-not $KeepDelay) { Set-Off $Early }
if (-not $KeepLockScreen) { Set-Off $Lock }
if ($first -and -not $KeepWallpaper) {
    $light = (Read-Value 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize' 'AppsUseLightTheme') -eq 1
    Set-Wallpaper (Join-Path $Home2 $(if ($light) { 'folds-light.png' } else { 'folds-dark.png' }))
}
explorer.exe $Exe   # started by Windows itself, so closing this window does not close the desktop
'Installed. Settings: ' + (Join-Path $Home2 'config.toml')
