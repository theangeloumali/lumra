param([string]$Shots = '', [string]$Theme = 'light')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace SC -Name W -MemberDefinition @"
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr after, string c, string t);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
"@
Real-Pixels
$wide = Screen-Width; $high = Screen-Height; $half = [int]($wide / 2); $dpi = Scaled 96
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-screens-$(Get-Date -Format yyyyMMddHHmmss)"; New-Item -ItemType Directory $dir | Out-Null
$env:LUMRA_CONFIG = $dir; $env:LUMRA_SCREENS = "0,0,$half,$high,$dpi;$half,0,$($wide - $half),$high,96"
$bad = 0; $front = [GD.W]::GetForegroundWindow(); $forms = @(); $was = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$was)
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Until([scriptblock]$s, $n = 60) { for ($i = 0; $i -lt $n; $i++) { if (& $s) { return $true }; Start-Sleep -Milliseconds 100 }; [bool](& $s) }
function Settings($more) {
    $t = (Get-Content "$root\config.default.toml" -Raw).Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('theme = "auto"', "theme = `"$Theme`"")
    foreach ($k in $more.Keys) { $t = [regex]::Replace($t, "(?m)(?<=\[screens\][^\[]*^)$k = `"[^`"]*`"", "$k = `"$($more[$k])`"") }
    [IO.File]::WriteAllText("$dir\config.toml", $t)
}
function Told($screen, $cmd, $file) {
    Remove-Item "$dir\$file" -ErrorAction SilentlyContinue; $env:LUMRA_SCREEN = $screen; & $exe $cmd; Remove-Item Env:\LUMRA_SCREEN
    [void](Until { Test-Path "$dir\$file" } 30); Start-Sleep -Milliseconds 40; "$(Get-Content "$dir\$file" -Raw -ErrorAction SilentlyContinue)".Trim()
}
function Shown($title) {
    $h = [IntPtr]::Zero
    while (($h = [SC.W]::FindWindowEx([IntPtr]::Zero, $h, 'LumraWindow', $title)) -ne [IntPtr]::Zero) {
        if ([GD.W]::IsWindowVisible($h)) { $r = New-Object GD.W+R; [void][GD.W]::GetWindowRect($h, [ref]$r); [pscustomobject]@{ L = $r.L; T = $r.T; R = $r.Ri; B = $r.B; Left = $r.L -lt $half } }
    }
}
function Copies { @(Get-CimInstance Win32_Process -Filter "Name='lumra.exe'" | Where-Object CommandLine -match '\sscreen\s') }
function Ready { Until { (Test-Path "$dir\started.txt") -and (Get-Process lumra -ErrorAction SilentlyContinue) } 100 | Out-Null; Start-Sleep 5 }
function Form($title, $x) {
    $code = "Add-Type -AssemblyName System.Windows.Forms; [Windows.Forms.Application]::Run((New-Object Windows.Forms.Form -Property @{ Text = '$title'; StartPosition = 'Manual'; Left = $x; Top = 300; Width = 420; Height = 260 }))"
    $i = New-Object Diagnostics.ProcessStartInfo (Get-Process -Id $PID).Path, "-NoProfile -EncodedCommand $([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code)))"; $i.UseShellExecute = $false; $i.CreateNoWindow = $true
    $script:forms += [Diagnostics.Process]::Start($i).Id; if (-not (Until { [SC.W]::FindWindowEx([IntPtr]::Zero, [IntPtr]::Zero, [NullString]::Value, $title) -ne [IntPtr]::Zero } 100)) { throw "no window $title" }; Start-Sleep 1
    [SC.W]::FindWindowEx([IntPtr]::Zero, [IntPtr]::Zero, [NullString]::Value, $title)
}
function Count($screen) { $t = Told $screen 'dock-list' 'dock.txt'; $n = 0; foreach ($m in [regex]::Matches($t, 'windows=(\d+)')) { $n += [int]$m.Groups[1].Value }; $n }
try {
    Settings @{}; & $exe; Ready
    $t = Told 1 'screens-list' 'screens.txt'; Check 'two screens, and a copy for the second' ($t -match 'screens=2' -and $t -match 'copy 2=' -and @(Copies).Count -eq 1) ($t -replace '\s+', ' ')
    $bars = @(Shown 'lumra bar'); $one = $bars | Where-Object Left; $two = $bars | Where-Object { -not $_.Left }
    Check 'each screen has its own bar from edge to edge' ($bars.Count -eq 2 -and $one.L -eq 0 -and $one.R -eq $half -and $two.L -eq $half -and $two.R -eq $wide) "$one / $two"
    Check 'the bar follows the scaling of its screen' ($two.B - $two.T -eq 28 -and $one.B - $one.T -eq (Scaled 28)) "$($one.B - $one.T) and $($two.B - $two.T)"
    $docks = @(Shown 'lumra dock'); $a = $docks | Where-Object Left; $b = $docks | Where-Object { -not $_.Left }
    Check 'each screen has its own Dock, which stays on it' ($docks.Count -eq 2 -and $a.R -le $half -and $b.L -ge $half -and $b.R -le $wide -and $b.B -ge $high - 40) "$a / $b"
    $l1 = @((Told 1 'dock-list' 'dock.txt') -split "`n"); $l2 = @((Told 2 'dock-list' 'dock.txt') -split "`n")
    Check 'both Docks have the same apps' ($l1.Count -gt 2 -and (($l1 | ForEach-Object { ($_ -split ' \| ')[1] }) -join ',') -eq (($l2 | ForEach-Object { ($_ -split ' \| ')[1] }) -join ',')) "$($l1.Count) and $($l2.Count)"
    if ($Shots) { Add-Type -AssemblyName System.Drawing; $p = New-Object Drawing.Bitmap $wide, 300; $g = [Drawing.Graphics]::FromImage($p); $g.CopyFromScreen(0, $high - 300, 0, 0, $p.Size); $p.Save("$Shots\screens-dock.png"); $g.Dispose(); $p.Dispose() }

    $at = [regex]::Match($l2[-1], 'x=(\d+) y=(\d+)'); $x = $half + [int]$at.Groups[1].Value; $y = [int]$at.Groups[2].Value
    [void][GD.W]::SetCursorPos($x, $y - 60); Start-Sleep -Milliseconds 200; [void][GD.W]::SetCursorPos($x, $y); [GD.W]::mouse_event(1, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 700; Assert-Ours
    [GD.W]::mouse_event(8, 0, 0, 0, [UIntPtr]::Zero); [GD.W]::mouse_event(16, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 900
    $m = @(Shown 'lumra menu'); Check 'a real right-click on the bin of the second Dock opens its menu there' ($m.Count -eq 1 -and $m[0].L -ge $half -and $m[0].R -le $wide -and $m[0].L -le $x -and $m[0].R -ge $x) "$m, mouse at $x $y"
    $env:LUMRA_SCREEN = 2; & $exe close; Remove-Item Env:\LUMRA_SCREEN; Start-Sleep -Milliseconds 400

    $c = [regex]::Match((Told 2 'bar-list' 'bar.txt'), 'Control (\d+) (\d+) (\d+) (\d+)'); [void][GD.W]::SetCursorPos($half + [int]$c.Groups[1].Value + 8, [int]$c.Groups[2].Value + 12); Start-Sleep -Milliseconds 300; Assert-Ours
    foreach ($k in 2, 4) { [GD.W]::mouse_event($k, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60 }; Start-Sleep 1
    $p = @(Shown 'lumra control'); Check 'Control Center opens on the screen where it was clicked' ($p.Count -eq 1 -and $p[0].L -ge $half -and $p[0].R -le $wide) $p
    $env:LUMRA_SCREEN = 2; & $exe control; Remove-Item Env:\LUMRA_SCREEN; Start-Sleep -Milliseconds 600

    $c = [regex]::Match((Told 2 'bar-list' 'bar.txt'), 'Search (\d+) (\d+) (\d+) (\d+)'); [void][GD.W]::SetCursorPos($half + [int]$c.Groups[1].Value + 8, [int]$c.Groups[2].Value + 12); Start-Sleep -Milliseconds 300; Assert-Ours
    foreach ($k in 2, 4) { [GD.W]::mouse_event($k, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60 }; Start-Sleep 1
    $p = @(Shown 'lumra search'); Check 'the search symbol there opens the one search there is' ($p.Count -eq 1) $p; & $exe close; if ($p) { & $exe search; Start-Sleep -Milliseconds 500 }

    Settings @{ windows = 'own'; dock_size = '80' }; Start-Sleep 5
    $big = @(Shown 'lumra dock') | Where-Object { -not $_.Left }; Check 'the other Dock can have a size of its own' (($big.B - $big.T) -gt ($b.B - $b.T) + 20) "$($b.B - $b.T), then $($big.B - $big.T)"
    $n1 = Count 1; $n2 = Count 2; $h = Form 'lumra screen test' 200; Start-Sleep 3; $m1 = Count 1; $m2 = Count 2
    Check 'a window on the first screen is only in the first Dock' ($m1 -eq $n1 + 1 -and $m2 -eq $n2) "$n1 $n2, then $m1 $m2"
    [void][GD.W]::SetWindowPos($h, [IntPtr]::Zero, $half + 200, 300, 0, 0, 0x15); Start-Sleep 5; $m1 = Count 1; $m2 = Count 2
    Check 'moved to the second one it is in the second Dock' ($m1 -eq $n1 -and $m2 -eq $n2 + 1) "$m1 $m2"
    $p = @(Get-Content "$dir\pins.txt" | Where-Object { $_ -and $_ -notmatch '^#' }); [IO.File]::WriteAllLines("$dir\pins.txt", [string[]]$p[0..($p.Count - 2)]); Start-Sleep 3
    $k1 = [regex]::Matches((Told 1 'dock-list' 'dock.txt'), 'pinned=true').Count; $k2 = [regex]::Matches((Told 2 'dock-list' 'dock.txt'), 'pinned=true').Count
    Check 'an app taken out of one Dock leaves the other one too' ($k1 -eq $k2 -and $k1 -eq $p.Count + 1) "$($p.Count) in the file before, now $k1 and $k2 with Apps and the bin"
    Stop-Process $forms[0]; Start-Sleep 1

    Settings @{ dock = '2'; bar = 'main' }; Start-Sleep 9
    $bars = @(Shown 'lumra bar'); $docks = @(Shown 'lumra dock'); Check 'the Dock can be on the second screen only, and the bar on the first' ($bars.Count -eq 1 -and $bars[0].Left -and $docks.Count -eq 1 -and -not $docks[0].Left) "$bars / $docks"
    Settings @{ dock = 'main'; bar = 'main' }; Start-Sleep 9; Check 'without anything on the second screen no copy runs' (@(Copies).Count -eq 0 -and @(Shown 'lumra bar').Count -eq 1 -and @(Shown 'lumra dock').Count -eq 1)
    Settings @{}; Start-Sleep 7; Check 'and it comes back' (@(Copies).Count -eq 1)

    Stop-Process (Copies)[0].ProcessId; $back = Until { @(Copies).Count -eq 1 } 80; Check 'a copy that ended is started again' $back; Start-Sleep 3
    $main = Get-CimInstance Win32_Process -Filter "Name='lumra.exe'" | Where-Object { $_.CommandLine -notmatch '\s(screen|icons)\b' } | Sort-Object CreationDate | Select-Object -Last 1; $old = (Copies)[0].ProcessId
    Stop-Process $main.ProcessId; $gone = Until { -not (Get-Process -Id $old -ErrorAction SilentlyContinue) } 50; Ready; Check 'when the main copy crashes, the other one goes and both start again' ($gone -and @(Copies).Count -eq 1 -and @(Shown 'lumra bar').Count -eq 2)
    Start-Sleep 2; $old = (Copies)[0].ProcessId; $env:LUMRA_SCREEN = 2; & $exe restart; Remove-Item Env:\LUMRA_SCREEN; Start-Sleep 8; Check 'a restart from the second screen starts both again' (@(Copies).Count -eq 1 -and (Copies)[0].ProcessId -ne $old -and @(Shown 'lumra bar').Count -eq 2)
    & $exe quit; Check 'after Quit nothing is left' (Until { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 50)
} catch { Check "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)" $false } finally {
    Remove-Item Env:\LUMRA_SCREEN -ErrorAction SilentlyContinue; [void][GD.W]::SetCursorPos($was.X, $was.Y)
    foreach ($p in $forms) { Stop-Process $p -ErrorAction SilentlyContinue }
    if (Get-Process lumra -ErrorAction SilentlyContinue) { & $exe quit; Start-Sleep 3 }
    Remove-Item Env:\LUMRA_SCREENS
    if ($dir -like '*\lumra-screens-*') { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
    [void][SC.W]::SetForegroundWindow($front)
}
if ($bad) { "$bad failed"; exit 1 }
'all checks passed'
