# Tries every kind of control in the settings window. Clicks and keys are messages to our own windows, and the settings
# are those of a test folder. With -Shots a picture of every page is saved there, over a cover with our own wallpaper.
param([string]$Shots = '', [string]$Theme = 'light')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace ST -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
[DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h, int i);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
public struct R { public int L, T, R2, B; }
"@
Real-Pixels
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-settings-$(Get-Date -Format yyyyMMddHHmmss)"
New-Item -ItemType Directory $dir | Out-Null
$default = (Get-Content "$root\config.default.toml" -Raw).Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('theme = "auto"', "theme = `"$Theme`"")
$default | Set-Content "$dir\config.toml" -NoNewline
$env:LUMRA_CONFIG = $dir
$bad = 0
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Win { [GD.W]::FindWindow('LumraWindow', 'Desktop Settings') }
function Told($cmd, $file) { Remove-Item "$dir\$file" -ErrorAction SilentlyContinue; & $exe $cmd; for ($i = 0; $i -lt 40 -and -not (Test-Path "$dir\$file"); $i++) { Start-Sleep -Milliseconds 25 }; Start-Sleep -Milliseconds 25; @(Get-Content "$dir\$file" -ErrorAction SilentlyContinue) }
function List { Told 'settings-list' 'settings.txt' }
function Shown($key) { if ((@(List) -match "^$([regex]::Escape($key))=")[0] -match '=([^|]*) \|') { $Matches[1] } }
function Saved($key) {
    $s, $k = $key.Split('.'); $here = $false
    foreach ($l in Get-Content "$dir\config.toml") { if ($l -match '^\[(.+)\]') { $here = $Matches[1] -eq $s } elseif ($here -and $l -match "^$k = `"?([^`"#]*?)`"?\s*(#.*)?$") { return $Matches[1] } }
}
function Spot($what, $fx = 0.5) { $r = ((@(List) -match "^$([regex]::Escape($what))")[0] -split '\| ')[1].Split(' '); , @([int]([int]$r[0] + ([int]$r[2] - [int]$r[0]) * $fx), [int](([int]$r[1] + [int]$r[3]) / 2)) }
function Send($m, $p, $h = (Win), $held = 0) { $r = New-Object ST.W+R; [void][ST.W]::GetWindowRect($h, [ref]$r); [void][ST.W]::PostMessage($h, $m, [IntPtr]$held, [IntPtr]((($p[1] - $r.T) -shl 16) -bor (($p[0] - $r.L) -band 0xffff))); Start-Sleep -Milliseconds 60 }
function Click($p, $h = (Win)) { foreach ($m in 0x200, 0x201, 0x202) { Send $m $p $h }; Start-Sleep -Milliseconds 150 }
function Key($k) { [void][ST.W]::PostMessage((Win), 0x100, [IntPtr]$k, [IntPtr]0); Start-Sleep -Milliseconds 120 }
function Wide { $x = @(Told 'dock-list' 'dock.txt') | ForEach-Object { if ($_ -match 'x=(\d+)') { [int]$Matches[1] } }; $x[-1] - $x[0] }
$front = [GD.W]::GetForegroundWindow(); $cover = $null
try {
    if ($Shots) { $cover = Start-Cover "$root\assets\folds-$Theme.png" 40 }
    Start-Process $exe; Start-Sleep 3
    $t = [Diagnostics.Stopwatch]::StartNew(); & $exe settings 4
    for ($i = 0; $i -lt 60 -and -not ([GD.W]::IsWindowVisible((Win))); $i++) { Start-Sleep -Milliseconds 25 }; $ms = $t.ElapsedMilliseconds; Start-Sleep -Milliseconds 400
    Check 'it opens at the Dock page' ((List)[0] -match 'page=Dock') "after $ms ms"
    $me = Get-CimInstance Win32_Process -Filter "Name='lumra.exe'" | Where-Object CommandLine -match 'settings'
    Check 'the dock shows it as an app' ((Told 'dock-list' 'dock.txt') -match '^Desktop Settings \| .*windows=1')
    & $exe settings 4; Start-Sleep -Milliseconds 300
    Check 'opening it again brings no second one' (@(Get-CimInstance Win32_Process -Filter "Name='lumra.exe'" | Where-Object CommandLine -match 'settings').Count -eq 1)
    # a slider: the dock changes while it moves, the file only when it is let go
    $a = Wide; Send 0x200 (Spot 'dock.size'); Send 0x201 (Spot 'dock.size' 0.3); Send 0x200 (Spot 'dock.size' 0.6) (Win) 1; $b = Wide; $file = Saved 'dock.size'; $now = Shown 'dock.size'
    Check 'the dock grows while the slider moves' ($b -gt $a + 40 -and $file -eq '40') "$a to $b pixels wide, file still $file"
    Send 0x202 (Spot 'dock.size' 0.6); Start-Sleep -Milliseconds 400
    Check 'and the size is saved when it is let go' ((Saved 'dock.size') -eq $now -and [int]$now -gt 50) (Saved 'dock.size')
    Check 'comments and all other lines stay' (@(Compare-Object ($default.TrimEnd() -split '\r?\n') ((Get-Content "$dir\config.toml" -Raw).TrimEnd() -split '\r?\n')).Count -eq 2 -and ((Get-Content "$dir\config.toml") -match '^size = .*# icon size').Count -eq 1) ((Compare-Object ($default.TrimEnd() -split '\r?\n') ((Get-Content "$dir\config.toml" -Raw).TrimEnd() -split '\r?\n') | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)" }) -join ' | ')
    Send 0x201 (Spot 'dock.magnify' 0.5); Send 0x200 (Spot 'dock.magnify' -3) (Win) 1; Send 0x202 (Spot 'dock.magnify' -3); Start-Sleep -Milliseconds 300; Check 'magnification goes down to off' ((Saved 'dock.magnify') -eq '1') (Saved 'dock.magnify')
    Check 'the waiting time only counts with hiding on' (-not (Shown 'dock.autohide_delay'))
    Click (Spot 'dock.autohide'); $on = Saved 'dock.autohide'; $d = Shown 'dock.autohide_delay'; Click (Spot 'dock.autohide')
    Check 'hiding switches on and off' ($on -eq 'true' -and $d -eq '100' -and (Saved 'dock.autohide') -eq 'false')
    # keyboard
    foreach ($i in 1..4) { if ((List)[0] -notmatch 'focus=Some\(Row\(1\)\)') { Key 0x09 } }; Key 0x27; Start-Sleep -Milliseconds 300; Check 'Tab and the arrow keys move a slider' ([int](Saved 'dock.size') -eq [int]$now + 5) "$(Saved 'dock.size'), $((List)[0])"
    # look and a list of choices
    Click (Spot 'page=Appearance'); $to = if ($Theme -eq 'light') { 'dark' } else { 'light' }; Click (Spot "look=$to"); $c = Saved 'look.theme'; Click (Spot "look=$Theme"); Check 'light and dark' ($c -eq $to -and (Saved 'look.theme') -eq $Theme)
    To-Front (Win); Click (Spot 'page=Search'); Click (Spot 'search.hotkey' 0.9); Start-Sleep -Milliseconds 300
    $menu = Get-Process -Id $me.ProcessId | ForEach-Object { [GD.W]::GetForegroundWindow() }
    $r = New-Object ST.W+R; [void][ST.W]::GetWindowRect($menu, [ref]$r)
    if ($menu -ne (Win) -and (Test-Ours $menu)) { Click @(($r.L + 60), ($r.T + [int](($r.B - $r.T) * 0.5))) $menu }
    Start-Sleep -Milliseconds 400; Check 'a shortcut is chosen from a list' ((Saved 'search.hotkey') -eq 'ctrl+space') (Saved 'search.hotkey')
    Check 'and works at once' ((Get-Content "$dir\hotkey.txt" -Raw) -match 'ctrl\+space: ready') ((Get-Content "$dir\hotkey.txt") -join ', ')
    # what the Windows key opens
    To-Front (Win); Click (Spot 'page=Keyboard'); Click (Spot 'search.windows_key' 0.9); Start-Sleep -Milliseconds 300
    $menu = [GD.W]::GetForegroundWindow(); [void][ST.W]::GetWindowRect($menu, [ref]$r)
    if ($menu -ne (Win) -and (Test-Ours $menu)) { Click @(($r.L + 60), ($r.T + [int](($r.B - $r.T) * 0.5))) $menu }
    Start-Sleep -Milliseconds 400; Check 'the Windows key can open the search' ((Saved 'search.windows_key') -eq 'search') (Saved 'search.windows_key')
    # programs for game mode. The list has the names of the user's own programs, so nothing of it is shown here.
    To-Front (Win); Click (Spot 'page=Game Mode'); $sw = [Diagnostics.Stopwatch]::StartNew(); Click (Spot 'game.slow' 0.9)
    for ($i = 0; $i -lt 60 -and [GD.W]::GetForegroundWindow() -eq (Win); $i++) { Start-Sleep -Milliseconds 50 }; $ms = $sw.ElapsedMilliseconds; Start-Sleep -Milliseconds 200
    $menu = [GD.W]::GetForegroundWindow(); [void][ST.W]::GetWindowRect($menu, [ref]$r); $ours = $menu -ne (Win) -and (Test-Ours $menu)
    if ($ours) { Click @(($r.L + 60), ($r.T + 24)) $menu }; Start-Sleep -Milliseconds 400; Check 'a program for game mode is chosen from a list' ((Saved 'game.slow') -match '^[^/]+\.exe$') "after $ms ms"
    $menu = [GD.W]::GetForegroundWindow(); $ours = $menu -ne (Win) -and (Test-Ours $menu); Check 'and the list is there again for the next one' $ours
    [void][ST.W]::GetWindowRect($menu, [ref]$r); if ($ours) { Click @(($r.L + 60), ($r.T + 24)) $menu }; Start-Sleep -Milliseconds 400; Check 'a second click takes it off' (-not (Saved 'game.slow'))
    $menu = [GD.W]::GetForegroundWindow(); if (Test-Ours $menu) { [void][ST.W]::PostMessage($menu, 0x100, [IntPtr]0x1B, [IntPtr]0) }; Start-Sleep -Milliseconds 300
    # pictures for the desktop: a copy under test only writes down which one it would set
    $was = (Get-ItemProperty 'HKCU:\Control Panel\Desktop').WallPaper
    Click (Spot 'page=Wallpaper'); Start-Sleep -Milliseconds 1500; $found = @(List) -match '^shot='
    Check 'there are pictures to choose from' ($found.Count -eq 16 -and @($found -match ' now \|').Count -le 1) "$($found.Count) can be seen"
    $pick = @($found -notmatch ' now \|')[5]; $path = $pick -replace '^shot=(.+?) \| .*$', '$1'; Click (Spot "shot=$path"); Start-Sleep -Milliseconds 400
    Check 'a click chooses one' ((Get-Content "$dir\wallpaper.txt" -Raw -ErrorAction SilentlyContinue) -eq $path -and @(@(List) -match '^shot=.* now \|').Count -eq 1) (Split-Path $path -Leaf)
    $top = @(@(List) -match '^shot=')[0]; $c = Spot "shot=$path"
    foreach ($i in 1..2) { [void][ST.W]::PostMessage((Win), 0x20A, [IntPtr](-120 * 65536), [IntPtr](($c[1] -shl 16) -bor $c[0])); Start-Sleep -Milliseconds 150 }
    $down = @(@(List) -match '^shot=')[0]; foreach ($i in 1..9) { [void][ST.W]::PostMessage((Win), 0x20A, [IntPtr](120 * 65536), [IntPtr](($c[1] -shl 16) -bor $c[0])) }; Start-Sleep -Milliseconds 400
    Check 'the wheel goes down and back up' ($down -ne $top -and @(@(List) -match '^shot=')[0] -eq $top)
    Check 'the real picture of the desktop was not touched' ((Get-ItemProperty 'HKCU:\Control Panel\Desktop').WallPaper -eq $was)
    if ($Shots) {
        New-Item -ItemType Directory -Force $Shots | Out-Null
        $r = New-Object ST.W+R; [void][ST.W]::GetWindowRect((Win), [ref]$r); $x = $r.L - 40; $y = $r.T - 40; $w = $r.R2 - $r.L + 80; $h = $r.B - $r.T + 80
        foreach ($p in 'Appearance', 'Wallpaper', 'Dock', 'Menu Bar', 'Island', 'Search', 'Files', 'Keyboard', 'Windows & Corners', 'Screenshots', 'Lock Screen', 'Game Mode', 'Screens') { Click (Spot "page=$p"); Send 0x200 @(($r.L + 400), ($r.T + 20)); Assert-Covered $x $y $w $h $cover; & "$PSScriptRoot\shot.ps1" -X $x -Y $y -W $w -H $h -Out "$Shots\$Theme-$($p.Replace(' ', '').ToLower()).png" }
    }
    $m = Get-Process -Id $me.ProcessId; "      memory while it is open: private {0:n1} MB, working set {1:n1} MB" -f ($m.PrivateMemorySize64 / 1MB), ($m.WorkingSet64 / 1MB)
    Click (Spot 'Mini'); Start-Sleep -Milliseconds 400; $i = [ST.W]::IsIconic((Win)); Check 'the yellow button puts it away' $i
    & $exe settings 13; Start-Sleep -Milliseconds 900; Check 'and it comes back, at another page' (-not [ST.W]::IsIconic((Win)) -and (List)[0] -match 'page=Lock Screen active=true') (List)[0]
    Click (Spot 'Close'); Start-Sleep -Milliseconds 500; Check 'the red button closes it and its process' (-not (Get-Process -Id $me.ProcessId -ErrorAction SilentlyContinue))
    & $exe settings; Start-Sleep -Milliseconds 900; $o = [GD.W]::IsWindowVisible((Win)); & $exe quit; Start-Sleep 2; Check 'it closes with the desktop' ($o -and -not (Get-Process lumra -ErrorAction SilentlyContinue))
} catch { Check "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)" $false } finally {
    if (Get-Process lumra -ErrorAction SilentlyContinue) { & $exe quit; Start-Sleep 2 }
    if ($cover) { Stop-Process $cover -ErrorAction SilentlyContinue }
    [void][ST.W]::SetForegroundWindow($front)
}
if ($bad) { exit 1 }
'all checks passed'
