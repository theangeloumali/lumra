# Checks the dock at the left, the right and the bottom of the screen: its place, the space it keeps free, magnification,
# menus, dragging, hiding and the way of a window into its icon. It moves through its own menu, as a person would do it.
# It uses messages sent only to our own windows and a test window of its own, never the real mouse or keyboard.
# With -Shots it also takes pictures, over a cover with our own wallpaper.
param([string]$Shots = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
. "$PSScriptRoot\guard.ps1"
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -Namespace DS -Name W -MemberDefinition @"
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint a, uint b, out R r, uint d);
[DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
[DllImport("user32.dll")] public static extern uint GetDpiForSystem();
public struct R { public int L, T, Rr, B; }
"@
Real-Pixels
$script:bad = 0; $clock = [Diagnostics.Stopwatch]::StartNew(); $sw = [DS.W]::GetSystemMetrics(0); $sh = [DS.W]::GetSystemMetrics(1); $k = [DS.W]::GetDpiForSystem() / 96
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Win($n) { [DS.W]::FindWindow('LumraWindow', "Lumra $n") }
function Desk { $p = [uint32]0; [void][DS.W]::GetWindowThreadProcessId((Win main), [ref]$p); $p }
function Seen($n) { [DS.W]::IsWindowVisible((Win $n)) }
function Place($n) { $r = New-Object DS.W+R; [void][DS.W]::GetWindowRect((Win $n), [ref]$r); $r }
function Room { $r = New-Object DS.W+R; [void][DS.W]::SystemParametersInfo(0x30, 0, [ref]$r, 0); $r }
function Say($r) { "$($r.L),$($r.T) to $($r.Rr),$($r.B)" }
function Pause-Ms($t) { $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt $t) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 10 } }
function Wait($what, $most = 2500) { $w = [Diagnostics.Stopwatch]::StartNew(); while (-not (& $what) -and $w.ElapsedMilliseconds -lt $most) { Pause-Ms 20 }; $w.ElapsedMilliseconds }
function Ask($of) { $f = "$dir\$of.txt"; Remove-Item $f -ErrorAction SilentlyContinue; & $exe "$of-list"; [void](Wait { (Test-Path $f) -and (Get-Item $f).Length } 5000); @(Get-Content $f -Encoding utf8 -ErrorAction SilentlyContinue) }
# One line for every icon. Other open apps are in there too, so their names are never printed.
function Tiles { foreach ($l in Ask dock) { if ($l -match '^(.*?) \| (.*?) \| pinned=(\w+) \| x=(-?\d+) y=(-?\d+)') { [pscustomobject]@{ Name = $Matches[1]; Pinned = $Matches[3] -eq 'true'; X = [int]$Matches[4]; Y = [int]$Matches[5]; To = $(if ($l -match 'lands at ([^|]+?) \|') { $Matches[1] }) } } } }
function Saved($key) { (Get-Content "$dir\config.toml" | Where-Object { $_ -match "^$key\s*=" }) -replace '^[^=]*=\s*' -replace '\s*#.*' }
function Pins { @(Get-Content "$dir\pins.txt" | Where-Object { $_ -and $_ -notlike '#*' } | ForEach-Object { [IO.Path]::GetFileNameWithoutExtension($_) }) -join ' ' }
# A mouse message to one of our windows for this place on the screen. 0x201 is down, 0x200 a move, 0x202 up, 0x205 the right button up.
function Send($n, $m, $x, $y, $down = 0) { $r = Place $n; [void][DS.W]::PostMessage((Win $n), $m, [IntPtr]$down, [IntPtr]((([int64](($y - $r.T) -band 0xffff)) -shl 16) -bor (($x - $r.L) -band 0xffff))) }
function Drag($x1, $y1, $x2, $y2) {
    Send dock 0x201 $x1 $y1 1; Pause-Ms 60
    foreach ($i in 1..20) { $p = (1 - [math]::Cos([math]::PI * $i / 20)) / 2; Send dock 0x200 ([int]($x1 + ($x2 - $x1) * $p)) ([int]($y1 + ($y2 - $y1) * $p)) 1; Pause-Ms 10 }
    Pause-Ms 250 }
function Drop($x, $y) { Send dock 0x202 $x $y; [void](Wait { -not (Seen 'lifted icon') } 1500); [void][DS.W]::PostMessage((Win dock), 0x2A3, [IntPtr]0, [IntPtr]0); Pause-Ms 350 }
# The menu of the dock itself, opened by a right click on the line: it stands in the last wide gap, before the folders and the bin.
function Own-Menu { $t = @(Tiles); $gap = { param($i) [math]::Abs($t[$i].X - $t[$i - 1].X) + [math]::Abs($t[$i].Y - $t[$i - 1].Y) }; $n = 1..($t.Count - 1) | Sort-Object { & $gap $_ } | Select-Object -Last 1; $a, $b = $t[$n - 1], $t[$n]; Send dock 0x205 ([int](($a.X + $b.X) / 2)) ([int](($a.Y + $b.Y) / 2)); [void](Wait { Seen menu } 1500); Pause-Ms 100 }
# Its rows: hiding, a line, the title, then Left, Bottom and Right.
function Move-To($side) { Own-Menu; $r = Place menu; $y = @{ left = 79.5; bottom = 104.5; right = 129.5 }[$side]; Send menu 0x202 ($r.L + 60) ([int]($r.T + $y * $k)); Pause-Ms 700 }
function Shot($name, $x, $y, $w, $h) {
    if (-not $Shots) { return }
    Assert-Covered $x $y $w $h @{ Id = @($cover.Id, $PID) }
    $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($x, $y, 0, 0, $b.Size); $b.Save("$Shots\side-$name.png"); $g.Dispose(); $b.Dispose() }

$cover = $null; $form = $null; $cfg0 = $env:LUMRA_CONFIG
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-side-$(Get-Date -Format yyyyMMddHHmmss)"
New-Item -ItemType Directory $dir | Out-Null; $env:LUMRA_CONFIG = $dir; if ($Shots) { New-Item -ItemType Directory -Force $Shots | Out-Null }
(Get-Content "$root\config.default.toml" -Raw).Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false') | Set-Content "$dir\config.toml" -NoNewline
Set-Content "$dir\pins.txt" ('winver', 'msinfo32', 'dxdiag', 'mstsc' | ForEach-Object { "C:\Windows\System32\$_.exe" })
try {
    if ($Shots) { $cover = Start-Cover "$root\assets\folds-dark.png" 90 }
    Start-Process $exe; [void](Wait { (Win main) -ne 0 } 5000); [void](Wait { @(Tiles | Where-Object Pinned).Count -ge 6 } 7000); Pause-Ms 1000; $first = Desk
    $old = @((Tiles).Name)
    $form = New-Object Windows.Forms.Form; $form.Text = 'test window'; $form.StartPosition = 'Manual'; $form.AutoScaleMode = 'None'; $form.BackColor = [Drawing.Color]::FromArgb(255, 220, 40); $form.SetBounds(620, 220, 700, 500); $form.Show(); $form.Activate(); Pause-Ms 700
    $bar = (Place bar).B; $start = @(Tiles); $free = Room; $own = @($start | Where-Object { $_.Name -notin $old })[0].Name
    if (-not $own) { throw 'another PowerShell window is open, so the test window has no icon of its own: close it, or run this with a copy of powershell.exe' }
    Check 'it starts at the bottom' (@($start.Y | Sort-Object -Unique).Count -eq 1 -and $start[0].Y -gt $sh - 80 -and (Saved side) -eq '"bottom"') "windows have $(Say $free)"
    foreach ($side in 'left', 'right') {
        $left = $side -eq 'left'; Move-To $side; $t = @(Tiles); $d = Place dock; $r = Room; $x = $t[0].X
        Check "${side}: the menu moves it at once and saves that" ((Saved side) -eq "`"$side`"" -and -not (Seen menu)) (Saved side)
        Check "${side}: the icons stand in one line at that edge" (@($t.X | Sort-Object -Unique).Count -eq 1 -and $(if ($left) { $x -lt 80 } else { $x -gt $sw - 80 }) -and $t.Count -eq $start.Count) "$($t.Count) icons at x=$x"
        $steps = @(1..($t.Count - 1) | ForEach-Object { $t[$_].Y - $t[$_ - 1].Y })
        Check "${side}: from top to bottom, between the bar and the end of the screen" (@($steps | Where-Object { $_ -lt 20 }).Count -eq 0 -and $d.T -ge $bar -and $d.B -le $sh -and [math]::Abs(($t[0].Y + $t[-1].Y) - ($bar + $sh)) -lt 6) "y from $($t[0].Y) to $($t[-1].Y), its window $(Say $d)"
        Check "${side}: windows have the rest of the screen" ($r.T -eq $free.T -and $r.B -gt $free.B -and $(if ($left) { $r.L -gt 60 -and $r.Rr -eq $sw } else { $r.L -eq 0 -and $r.Rr -lt $sw - 60 })) (Say $r)
        $sx = $(if ($left) { 0 } else { $sw - 520 }); Shot "$side-rest" $sx 0 520 $sh
        & $exe dock-hover 3; Pause-Ms 500; $m = @(Tiles); $in = $(if ($left) { $m[3].X - $x } else { $x - $m[3].X })
        Check "${side}: the icon at the mouse grows towards the middle" ($in -ge 8 -and [math]::Abs($m[0].X - $x) -lt 8 -and $m[0].Y -lt $t[0].Y -and $m[-1].Y -gt $t[-1].Y -and $m[0].Y -gt $bar) "by $in pixels"; Shot "$side-large" $sx 0 520 $sh
        & $exe dock-menu 3; [void](Wait { Seen menu }); Pause-Ms 150; $q = Place menu
        Check "${side}: its menu opens beside it" ($(if ($left) { $q.L -gt $m[3].X + 30 -and $q.L -lt $m[3].X + 90 } else { $q.Rr -lt $m[3].X - 30 -and $q.Rr -gt $m[3].X - 90 }) -and $q.T -lt $m[3].Y -and $q.B -gt $m[3].Y -and $q.T -ge $bar) (Say $q); Shot "$side-menu" $sx 0 520 $sh
        & $exe close; & $exe dock-hover -1; Pause-Ms 500

        [void](Wait { $q = @(Tiles); $q[1].Y -eq $t[1].Y -and $q[3].Y -eq $t[3].Y } 4000) # at rest again
        $was = Pins; Drag $x $t[1].Y $x $t[3].Y; $to = @(Tiles)[1].To; $g = Seen 'lifted icon'; Drop $x $t[3].Y; $now = Pins
        Check "${side}: an icon can be dragged to another place" ($g -and $to -eq 'Pin(2)' -and $now -eq ((@(1, 2, 0) + 3..(($was -split ' ').Count - 1) | ForEach-Object { ($was -split ' ')[$_] }) -join ' ')) "$was, then $now"
        $far = $(if ($left) { $x + 260 } else { $x - 260 }); Drag $x $t[2].Y $far $t[2].Y; $to = @(Tiles)[2].To; Shot "$side-remove" $sx 0 520 $sh
        [void][DS.W]::PostMessage((Win dock), 0x312, [IntPtr]1, [IntPtr]0); [void](Wait { -not (Seen 'lifted icon') }); Drop $far $t[2].Y
        Check "${side}: far from the edge it says that it will be removed, and Escape puts it back" ($to -eq 'Gone' -and (Pins) -eq $now) $to

        $place = $form.Bounds; $form.WindowState = 'Minimized'; Pause-Ms 260; Shot "$side-genie" 0 0 $sw $sh; [void](Wait { $script:l = Ask genie; $l -contains 'last=in' -and $l -contains 'moving=false' } 5000)
        Check "${side}: a window goes into its icon like a genie" ($l -contains 'last=in' -and $l -contains 'moving=false') "$(($l -match '^(pictures|ms|longest)=') -join ' ')"
        # a click on its icon, because a program that brings its own window back does it without us
        [void](Wait { $q = @(Tiles); $q[1].Y -eq $t[1].Y } 4000); $icon = @(Tiles | Where-Object Name -eq $own)[0]; foreach ($m in 0x200, 0x201, 0x202) { Send dock $m $icon.X $icon.Y }
        [void](Wait { $script:l = Ask genie; $l -contains 'last=back' -and $form.Bounds -eq $place } 6000); [void][DS.W]::PostMessage((Win dock), 0x2A3, [IntPtr]0, [IntPtr]0)
        Check "${side}: a click on the icon brings it back to where it was" ($l -contains 'last=back' -and $form.Bounds -eq $place) "$($form.Bounds)"

        & $exe dock-hiding; [void](Wait { -not (Seen dock) }); Pause-Ms 400; $e = Place edge; $r = Room
        Check "${side}: it hides and gives its space back" (-not (Seen dock) -and $r.L -eq 0 -and $r.Rr -eq $sw) (Say $r)
        Check "${side}: one line at that edge waits for the mouse" ((Seen edge) -and $e.Rr - $e.L -eq 1 -and $e.L -eq $(if ($left) { 0 } else { $sw - 1 }) -and $e.T -eq $bar -and $e.B -eq $sh) (Say $e)
        & $exe dock-edge 1; $ms = Wait { Seen dock }; Pause-Ms 400; $on = Seen dock; & $exe dock-edge 0; [void](Wait { -not (Seen dock) }); Check "${side}: the line brings it back, and it leaves again" ($on -and -not (Seen dock)) "after $ms ms"
        & $exe dock-hiding; [void](Wait { Seen dock }); Pause-Ms 500
    }
    & $exe control; Pause-Ms 500; $c = Place control; Check 'Control Center opens beside a dock at the right' ($c.Rr -gt 0 -and $c.Rr -le (Room).Rr) (Say $c); Shot 'control' ($sw - 700) 0 700 $sh; & $exe control; Pause-Ms 300
    # The settings file is looked at every two seconds, and a word that means nothing is the bottom.
    (Get-Content "$dir\config.toml" -Raw).Replace('side = "right"', 'side = "nowhere"') | Set-Content "$dir\config.toml" -NoNewline; [void](Wait { @(Tiles)[0].Y -gt $sh - 80 } 4000); Pause-Ms 600
    $t = @(Tiles); $r = Room; $same = -not (Compare-Object @($start | ForEach-Object { "$($_.X) $($_.Y)" }) @($t | ForEach-Object { "$($_.X) $($_.Y)" }))
    Check 'back at the bottom everything is where it was' ($same -and (Say $r) -eq (Say $free)) (Say $r); Shot 'bottom' 0 ($sh - 220) $sw 220
    Check 'no crash happened' ($first -and (Desk) -eq $first) "process $first"
} catch { $script:bad++; "FAIL  stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)" } finally {
    # Every step stands on its own, so one that fails does not keep the others from cleaning up.
    try { [void][DS.W]::PostMessage((Win dock), 0x312, [IntPtr]1, [IntPtr]0) } catch { "could not end the drag: $_" }
    try { if ($form) { $form.Close() } } catch { "could not close the test window: $_" }
    try { & $exe quit; [void](Wait { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 4000) } catch { "could not quit: $_" }
    try { Get-Process lumra -ErrorAction SilentlyContinue | Sort-Object StartTime | Stop-Process -Force; & $exe restore } catch { "could not stop it: $_" }
    try { if ($cover) { Stop-Process $cover -ErrorAction SilentlyContinue } } catch { }
    try { $env:LUMRA_CONFIG = $cfg0; Remove-Item $dir -Recurse -Force } catch { "could not delete $dir" }
}
[void](Wait { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 5000)
Check 'no process left behind' (-not (Get-Process lumra -ErrorAction SilentlyContinue)) ("after {0:n0} seconds" -f $clock.Elapsed.TotalSeconds)
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
