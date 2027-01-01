# Checks the widgets on the desktop: adding, places, dragging, the order of windows, a note, taking them away, and what they cost.
# It uses mouse messages sent only to our own windows. With -Desktop it also uses Windows' "show desktop" and takes it back.
# With -Shots it saves pictures, in front of a wallpaper of its own.
param([string]$Shots = '', [switch]$Desktop)
$ErrorActionPreference = 'Stop'
$exe = "$(Split-Path $PSScriptRoot)\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
. "$PSScriptRoot\guard.ps1"
Add-Type -Namespace WG -Name W -MemberDefinition @"
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr after, string c, string t);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, IntPtr l, uint f, uint ms, out IntPtr r);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll", EntryPoint="GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
[DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint c);
[DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
public struct R { public int L, T, Rr, B; }
"@
[void][WG.W]::SetProcessDpiAwarenessContext([IntPtr]::new(-4))
$script:bad = 0; $clock = [Diagnostics.Stopwatch]::StartNew(); $cfg0 = $env:LUMRA_CONFIG
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Wait($what, $most = 2500) { $t = [Diagnostics.Stopwatch]::StartNew(); while (-not (& $what) -and $t.ElapsedMilliseconds -lt $most) { Start-Sleep -Milliseconds 30 }; $t.ElapsedMilliseconds }
function Wins($n) { $h = [IntPtr]::Zero; while (($h = [WG.W]::FindWindowEx([IntPtr]::Zero, $h, 'LumraWindow', "Lumra $n")) -ne [IntPtr]::Zero) { $h } }
function Rect($h) { $r = New-Object WG.W+R; [void][WG.W]::GetWindowRect($h, [ref]$r); $r }
function List { Remove-Item "$dir\widgets.txt" -ErrorAction SilentlyContinue; & $exe widgets-list; [void](Wait { (Test-Path "$dir\widgets.txt") -and (Get-Item "$dir\widgets.txt").Length }); Start-Sleep -Milliseconds 30; @(Get-Content "$dir\widgets.txt") }
function Fact($n, $l = (List)) { if (@($l)[0] -match "\b$n=(\S+)") { $Matches[1] } }
# One for each widget: what it is, its place and its edges on the screen.
function Cards($l = (List)) { foreach ($x in @($l -match '^card ')) { $f = $x -split ' \| '; $a = $f[0].Split(' '); $r = [int[]]$f[1].Split(' '); [pscustomobject]@{ Name = "$($a[1]) $($a[2])"; At = $a[3].Substring(3); Seen = $x -match 'seen=true'; Beats = $x -match 'beats=true'; L = $r[0]; T = $r[1]; R = $r[2]; B = $r[3] } } }
function Card($name) { @(Cards | Where-Object Name -eq $name)[0] }
function Hwnd($c) { @(Wins 'widget' | Where-Object { $r = Rect $_; [WG.W]::IsWindowVisible($_) -and $r.L -eq $c.L -and $r.T -eq $c.T })[0] }
# A mouse message for a place on the screen, handled before this goes on. 0x201 is down, 0x200 a move, 0x202 up.
function Send($h, $m, $x, $y) { $r = Rect $h; $o = [IntPtr]0; [void][WG.W]::SendMessageTimeout($h, $m, [IntPtr]$(if ($m -eq 0x202) { 0 } else { 1 }), [IntPtr]((([int64](($y - $r.T) -band 0xffff)) -shl 16) -bor (($x - $r.L) -band 0xffff)), 2, 2000, [ref]$o) }
function Key($h, $m, $k) { [void][WG.W]::PostMessage($h, $m, [IntPtr]$k, [IntPtr]0); Start-Sleep -Milliseconds 30 }
# A click in the gallery, on "Add Clock Small" or "Drop Clock Small" or "Done".
function Pick($name) {
    $l = @((List) -match "^$name \| "); if (-not $l.Count) { throw "$name is not in the gallery" }
    $r = [int[]]($l[0] -split ' \| ')[1].Split(' '); $x = [int](($r[0] + $r[2]) / 2); $y = [int](($r[1] + $r[3]) / 2); $h = @(Wins 'widgets')[0]
    foreach ($m in 0x200, 0x201, 0x202) { Send $h $m $x $y }; Start-Sleep -Milliseconds 120 }
function Drag($h, [int]$dx, [int]$dy, $end = 0x202) {
    $r = Rect $h; $x = $r.L + 60; $y = $r.T + 15; Send $h 0x201 $x $y
    foreach ($i in 1..15) { Send $h 0x200 ($x + [int]($dx * $i / 15)) ($y + [int]($dy * $i / 15)); Start-Sleep -Milliseconds 8 }
    if ($end -eq 0x202) { Send $h $end ($x + $dx) ($y + $dy) } else { [void][WG.W]::PostMessage($h, $end, [IntPtr]0, [IntPtr]0) }
    [void](Wait { (Fact 'gliding') -eq '0' -and (Fact 'drag') -eq 'false' }) }
function Apart($v) { foreach ($i in 0..($v.Count - 1)) { foreach ($j in 0..($v.Count - 1)) { if ($i -lt $j -and $v[$i].L -lt $v[$j].R -and $v[$j].L -lt $v[$i].R -and $v[$i].T -lt $v[$j].B -and $v[$j].T -lt $v[$i].B) { return $false } } }; $true }
function Saved { if ((Get-Content "$dir\config.toml" -Raw) -match '(?m)^cards = "([^"]*)"') { $Matches[1] } }
function Work($s) { $p.Refresh(); $a = $p.TotalProcessorTime; Start-Sleep $s; $p.Refresh(); ($p.TotalProcessorTime - $a).TotalMilliseconds }
function Mem { $p.Refresh(); $p.PrivateMemorySize64 / 1MB }
# Whether our cards lie behind this window, seen by Windows itself.
function Behind($h) { $mine = @(Wins 'widget' | Where-Object { [WG.W]::IsWindowVisible($_) }); $n = 0; while (($h = [WG.W]::GetWindow($h, 2)) -ne [IntPtr]::Zero) { if ($mine -contains $h) { $n++ } }; $n -eq $mine.Count }

$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-widgets-$(Get-Date -Format yyyyMMddHHmmss)"
New-Item -ItemType Directory $dir | Out-Null; $env:LUMRA_CONFIG = $dir
(Get-Content "$PSScriptRoot\..\config.default.toml" -Raw).Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('files = true', 'files = false') | Set-Content "$dir\config.toml"
$front = [WG.W]::GetForegroundWindow(); $map = $null; $cover = $null; $shell = $null
try {
    $map = Start-Process "$env:WINDIR\System32\charmap.exe" -PassThru; [void](Wait { $map.Refresh(); $map.MainWindowHandle -ne 0 } 30000); $other = $map.MainWindowHandle; if ($other -eq 0) { throw 'Character Map did not open' }
    Start-Process $exe; [void](Wait { @(Wins 'main').Count -and @(Get-Process lumra).Count -ge 2 } 30000); Start-Sleep 3; $owner = [uint32]0; [void][GD.W]::GetWindowThreadProcessId((Wins 'main')[0], [ref]$owner); $p = Get-Process -Id $owner
    [void](Wait { (Fact 'cards') -eq '0' } 10000)
    Check 'without widgets there is nothing' ((Fact 'cards') -eq '0' -and -not @(Wins 'widget').Count -and -not @(Wins 'widgets').Count) "$(@(List)[0]), $(@(Wins 'widget').Count) and $(@(Wins 'widgets').Count) windows"
    $m0 = Mem

    & $exe widgets; [void](Wait { (Fact 'editing') -eq 'true' }); $l = List
    Check 'Edit Widgets shows six widgets in two sizes' (@($l -match '^Add ').Count -eq 12 -and @($l -match '^Drop ').Count -eq 0)
    $six = 'Clock Small', 'Calendar Medium', 'Notes Small', 'System Medium', 'Batteries Small', 'Date Small'
    foreach ($n in $six) { Pick "Add $n" }; $l = List; $v = @(Cards $l); $area = [int[]](Fact 'area' $l).Split(',')
    Check 'a click adds each of them' (($v.Name -join ',') -eq ($six -join ',')) "$($v.At)"
    Check 'the first one is at the right, below the bar' ($v[0].At -eq '0,0')
    Check 'none lies on another or outside' ((Apart $v) -and -not @($v | Where-Object { $_.L -lt $area[0] -or $_.T -lt $area[1] -or $_.R -gt $area[2] -or $_.B -gt $area[3] }).Count)
    Check 'they are in front while they are edited' ((Fact 'raised' $l) -eq 'true' -and (Fact 'order' $l) -eq 'Right' -and -not (Behind $other))
    if ($Shots) {
        $cover = Start-Cover "$PSScriptRoot\..\assets\folds-dark.png" 60; Start-Sleep -Milliseconds 500
        if ((Fact 'editing') -ne 'true') { & $exe widgets; [void](Wait { (Fact 'editing') -eq 'true' }) }; Start-Sleep -Milliseconds 500
        $w = $area[2] - $area[0]; $h = $area[3] - $area[1]; Assert-Covered $area[0] $area[1] $w $h $cover; & "$PSScriptRoot\shot.ps1" -X $area[0] -Y $area[1] -W $w -H $h -Out "$Shots\widgets-edit.png"
        Stop-Process $cover; $cover = $null; Start-Sleep -Milliseconds 500
        if ((Fact 'editing') -ne 'true') { & $exe widgets; [void](Wait { (Fact 'editing') -eq 'true' }) }
    }
    Pick 'Done'; [void](Wait { (Fact 'raised') -eq 'false' }); $l = List
    Check 'afterwards they lie behind the windows' ((Fact 'editing' $l) -eq 'false' -and (Fact 'order' $l) -eq 'Right' -and (Behind $other))
    Check 'the places are saved' ((Saved).Split(';').Count -eq 6 -and (Saved) -match '^clock small 0 0;') (Saved)
    $x = [int64][WG.W]::GetWindowLongPtr((Hwnd $v[0]), -20); Check 'they are not in Alt+Tab and never take the keyboard' (($x -band 0x80) -and ($x -band 0x08000000) -and -not ($x -band 8))
    '      memory: {0:n1} MB more for six widgets, after the gallery was open' -f ((Mem) - $m0)

    $c = Card 'Clock Small'; $h = Hwnd $c; $f = [WG.W]::GetForegroundWindow(); Drag $h (-3 * ($c.R - $c.L) - 40) 30; $d = Card 'Clock Small'; $v2 = @(Cards)
    Check 'a widget can be dragged to another place' ($d.At -ne '0,0' -and $d.At -ne 'none' -and (Saved) -match "clock small $($d.At.Replace(',', ' '))") $d.At
    Check 'the others stay, and none lies on another' ((Apart $v2) -and ((@($v2 | Where-Object Name -ne 'Clock Small').At -join ' ') -eq (@($v | Where-Object Name -ne 'Clock Small').At -join ' ')))
    Drag (Hwnd $d) 300 300 0x215; Check 'losing the mouse puts it back' ((Card 'Clock Small').At -eq $d.At -and (Card 'Clock Small').L -eq $d.L)
    Drag (Hwnd $d) -5000 5000; $e = Card 'Clock Small'; Check 'it cannot leave the screen' ($e.L -ge $area[0] -and $e.B -le $area[3] -and (Apart @(Cards))) $e.At
    Check 'the front window has kept the keyboard, and they are still behind it' ([WG.W]::GetForegroundWindow() -eq $f -and (Behind $other))

    $c = Card 'Notes Small'; $h = Hwnd $c; $y = $c.T + 75; foreach ($m in 0x201, 0x202) { Send $h $m ($c.L + 60) $y }; [void](Wait { (Fact 'writing') -ne 'no' } 1000)
    if ((Fact 'writing') -ne 'no') {
        foreach ($k in 'Milk and bread'.ToCharArray()) { Key $h 0x102 ([int]$k) }; Key $h 0x102 13; Key $h 0x102 98
        Check 'a note is saved by itself' ((Wait { (Test-Path "$dir\note.txt") -and (Get-Content "$dir\note.txt" -Raw) -match '^Milk and bread\r?\nb\s*$' } 3000) -lt 3000)
        Check 'also while one writes it stays behind the windows' (Behind $other)
        Key $h 0x100 0x1B; Check 'Esc ends the writing' ((Fact 'writing') -eq 'no')
    } else { 'SKIP  writing: Windows did not give the keyboard to the note' }

    Start-Sleep 3; $ms = Work 10; Check 'they cost next to nothing while nothing changes' ($ms -lt 160) "$ms ms of processor time in ten seconds"
    if ($Desktop) {
        $shell = New-Object -ComObject Shell.Application; $shell.ToggleDesktop(); $ms = Wait { (Fact 'raised') -eq 'true' } 4000; $l = List
        Check 'they stay in sight on the shown desktop' ((Fact 'order' $l) -eq 'Right' -and @(Cards $l | Where-Object Seen).Count -eq 6) "after $ms ms"
        $shell.ToggleDesktop(); $shell = $null; $ms = Wait { (Fact 'raised') -eq 'false' } 4000
        Check 'and go behind the windows again' ((Fact 'order') -eq 'Right' -and (Behind $other)) "after $ms ms"
    }

    & $exe widgets; [void](Wait { (Fact 'editing') -eq 'true' }); foreach ($n in $six) { Pick "Drop $n" }; $l = List
    Check 'the crosses take all of them away' ((Fact 'cards' $l) -eq '0' -and (Saved) -eq '' -and -not @(Wins 'widget').Count)
    Check 'the text of the note is kept' (-not (Test-Path "$dir\note.txt") -or (Get-Item "$dir\note.txt").Length)
    Pick 'Done'; Check 'the gallery closes' ((Fact 'editing') -eq 'false')
    Check 'no crash happened' (-not $p.HasExited)
} catch { $script:bad++; "FAIL  stopped: $_" } finally {
    try { if ($shell) { $shell.ToggleDesktop() } } catch { "could not take back the shown desktop: $_" }
    try { if ($cover) { Stop-Process $cover -ErrorAction SilentlyContinue } } catch { }
    try { if ($map -and -not $map.HasExited) { $map.Kill() } } catch { "could not close Character Map: $_" }
    try { & $exe quit; [void](Wait { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 4000) } catch { "could not quit: $_" }
    try { Get-Process lumra -ErrorAction SilentlyContinue | Sort-Object StartTime | Stop-Process -Force; & $exe restore } catch { "could not stop it: $_" }
    try { [void][WG.W]::SetForegroundWindow($front) } catch { }
    try { $env:LUMRA_CONFIG = $cfg0; Remove-Item $dir -Recurse -Force } catch { "could not delete $dir" }
}
[void](Wait { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 5000)
Check 'no process left behind' (-not (Get-Process lumra -ErrorAction SilentlyContinue)) ("after {0:n0} seconds" -f $clock.Elapsed.TotalSeconds)
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
