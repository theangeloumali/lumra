param([string]$Shots = '', [string]$Theme = 'light')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace TL -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
[DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint="FindWindowW")] public static extern IntPtr Titled(IntPtr c, string t);
[DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr h, uint f);
[DllImport("user32.dll")] public static extern bool GetMonitorInfo(IntPtr m, ref M i);
[DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out R r, int n);
public struct R { public int L, T, R2, B; public override string ToString() { return L + " " + T + " " + R2 + " " + B; } }
public struct M { public int Size; public R All, Work; public uint Flags; }
"@
Real-Pixels
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-tiles-$(Get-Date -Format yyyyMMddHHmmss)"; New-Item -ItemType Directory $dir, "$dir\files" | Out-Null
(Get-Content "$root\config.default.toml" -Raw).Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('theme = "auto"', "theme = `"$Theme`"").Replace('top_left = ""', 'top_left = "windows"').Replace('top_right = ""', 'top_right = "lock"').Replace('bottom_right = ""', 'bottom_right = "desktop"') | Set-Content "$dir\config.toml" -NoNewline
$env:LUMRA_CONFIG = $dir; $bad = 0; $front = [GD.W]::GetForegroundWindow(); $forms = @(); $was = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$was)
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Until([scriptblock]$s, $n = 40) { for ($i = 0; $i -lt $n; $i++) { if (& $s) { return $true }; Start-Sleep -Milliseconds 100 }; [bool](& $s) }
function Seen($h) { $r = New-Object TL.W+R; [void][TL.W]::DwmGetWindowAttribute($h, 9, [ref]$r, 16); $r }
function Room($h) { $m = New-Object TL.W+M; $m.Size = 40; [void][TL.W]::GetMonitorInfo([TL.W]::MonitorFromWindow($h, 2), [ref]$m); $m.Work }
function Told($cmd, $file) { Remove-Item "$dir\$file" -ErrorAction SilentlyContinue; & $exe $cmd; [void](Until { Test-Path "$dir\$file" }); Start-Sleep -Milliseconds 40; "$(Get-Content "$dir\$file" -Raw -ErrorAction SilentlyContinue)".Trim() }
function Form($title, $more) {
    $code = "Add-Type -AssemblyName System.Windows.Forms; [Windows.Forms.Application]::Run((New-Object Windows.Forms.Form -Property @{ Text = '$title'; StartPosition = 'Manual'; Left = 700; Top = 400; Width = 900; Height = 600; TopMost = `$true; $more }))"
    $i = New-Object Diagnostics.ProcessStartInfo (Get-Process -Id $PID).Path, "-NoProfile -EncodedCommand $([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code)))"; $i.UseShellExecute = $false; $i.CreateNoWindow = $true; $p = [Diagnostics.Process]::Start($i)
    $script:forms += $p.Id; if (-not (Until { [TL.W]::Titled([IntPtr]::Zero, $title) -ne [IntPtr]::Zero } 100)) { throw "no window $title" }; Start-Sleep -Milliseconds 700
    $h = [TL.W]::Titled([IntPtr]::Zero, $title); [GD.W]::mouse_event(1, 0, 0, 0, [UIntPtr]::Zero); [void][TL.W]::SetForegroundWindow($h); [void][GD.W]::SetWindowPos($h, [IntPtr](-1), 0, 0, 0, 0, 0x13); Start-Sleep -Milliseconds 200; $h
}
function Press($n, $h) { To-Front $h $forms; if ([GD.W]::GetForegroundWindow() -ne $h) { throw 'the window of this test is not in front, so nothing was moved' }; [void][TL.W]::PostMessage([GD.W]::FindWindow('LumraWindow', 'lumra main'), 0x312, [IntPtr]$n, [IntPtr]0); Start-Sleep -Milliseconds 350 }
function Near($r, $l, $t, $r2, $b, $by = 2) { [math]::Abs($r.L - $l) -le $by -and [math]::Abs($r.T - $t) -le $by -and [math]::Abs($r.R2 - $r2) -le $by -and [math]::Abs($r.B - $b) -le $by }
function Chord([byte[]]$keys, $h) { To-Front $h $forms; Assert-OurKeys $forms; foreach ($k in $keys) { [TL.W]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }; [array]::Reverse($keys); foreach ($k in $keys) { [TL.W]::keybd_event($k, 0, 2, [UIntPtr]::Zero) }; Start-Sleep -Milliseconds 900 }
function Drag($h, $x, $y) {
    To-Front $h $forms; $r = Seen $h; $a = [int]($r.L + ($r.R2 - $r.L) / 2), ($r.T + (Scaled 14)); [void][GD.W]::SetCursorPos($a[0], $a[1]); Start-Sleep -Milliseconds 150; Assert-Ours $forms
    [GD.W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); foreach ($i in 1..25) { [void][GD.W]::SetCursorPos([int]($a[0] + ($x - $a[0]) * $i / 25), [int]($a[1] + ($y - $a[1]) * $i / 25)); Start-Sleep -Milliseconds 20 }
    Start-Sleep -Milliseconds 300; [GD.W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 900
}
function Touch($x, $y) { [void][GD.W]::SetCursorPos([int]((Screen-Width) / 2), [int]((Screen-Height) / 2)); Start-Sleep -Milliseconds 400; [void][GD.W]::SetCursorPos($x, $y); [GD.W]::mouse_event(1, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 500 }
try {
    & $exe; if (-not (Until { Test-Path "$dir\started.txt" } 100)) { throw 'Lumra did not start' }; Start-Sleep 2
    $keys = @((Get-Content "$dir\hotkey.txt") -match 'ctrl\+win\+alt'); Check 'the shortcuts are ready' ($keys.Count -eq 7 -and @($keys -match ': ready').Count -eq 7) ($keys -join ', ')
    $h = Form 'lumra tile test' ''; $w = Room $h; $g = Scaled 8; $half = [math]::Floor(($w.L + $w.R2) / 2); $mid = [math]::Floor(($w.T + $w.B) / 2); $s = $g / 2; $first = Seen $h
    $l, $t, $r, $b = ($w.L + $g), ($w.T + $g), ($w.R2 - $g), ($w.B - $g)
    Press 8 $h; $n = Seen $h; Check 'left half' (Near $n $l $t ($half - $s) $b) "$n in $w"
    Press 10 $h; $n = Seen $h; Check 'then up gives the quarter at the top left' (Near $n $l $t ($half - $s) ($mid - $s)) $n
    Press 9 $h; $n = Seen $h; Check 'then right the one at the top right' (Near $n ($half + $s) $t $r ($mid - $s)) $n
    Press 11 $h; $n = Seen $h; Check 'then down the one at the bottom right' (Near $n ($half + $s) ($mid + $s) $r $b) $n
    Press 11 $h; $n = Seen $h; Check 'down again the whole lower half' (Near $n $l ($mid + $s) $r $b) $n
    Press 13 $h; $n = Seen $h; Check 'it fills the screen' (Near $n $l $t $r $b) $n
    Press 14 $h; $n = Seen $h; Check 'and goes back to where it was' (Near $n $first.L $first.T $first.R2 $first.B) "$n, was $first"
    Press 12 $h; $n = Seen $h; Check 'the middle keeps the size' ([math]::Abs(($n.L + $n.R2) - ($w.L + $w.R2)) -le 2 -and [math]::Abs(($n.T + $n.B) - ($w.T + $w.B)) -le 2 -and [math]::Abs(($n.R2 - $n.L) - ($first.R2 - $first.L)) -le 2) $n
    Press 14 $h; [void][TL.W]::ShowWindow($h, 3); Start-Sleep -Milliseconds 500; Press 9 $h; $n = Seen $h; Check 'a maximised window can go to a half' ((Near $n ($half + $s) $t $r $b) -and -not [TL.W]::IsZoomed($h)) $n
    Press 14 $h; Check 'and is maximised again after Back' ([TL.W]::IsZoomed($h)); [void][TL.W]::ShowWindow($h, 9); Start-Sleep -Milliseconds 500
    Chord 0x11, 0x5B, 0x12, 0x25 $h; $n = Seen $h; Check 'the real keys work' (Near $n $l $t ($half - $s) $b) $n
    Drag $h ([int]($w.R2 * 0.6)) ([int]($w.B * 0.4)); $n = Seen $h; Check 'dragged away it has its old size again' ([math]::Abs(($n.R2 - $n.L) - ($first.R2 - $first.L)) -le 2 -and [math]::Abs(($n.B - $n.T) - ($first.B - $first.T)) -le 2) "$n, was $first"
    Drag $h 0 ([int]((Screen-Height) / 2)); $n = Seen $h; Check 'dragged to the left edge it gets the same place with its gap' (Near $n $l $t ($half - $s) $b) $n
    [TL.W]::keybd_event(0x1B, 0, 0, [UIntPtr]::Zero); [TL.W]::keybd_event(0x1B, 0, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 600
    Drag $h ([int]($w.R2 * 0.6)) ([int]($w.B * 0.4)); $n = Seen $h; Check 'and out again it has its old size' ([math]::Abs(($n.R2 - $n.L) - ($first.R2 - $first.L)) -le 2) "$n, was $first"
    Chord 0x5B, 0x27 $h; $n = Seen $h; Check 'Windows and an arrow gets the gap too' (Near $n ($half + $s) $t $r $b) $n
    [TL.W]::keybd_event(0x1B, 0, 0, [UIntPtr]::Zero); [TL.W]::keybd_event(0x1B, 0, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 400
    Stop-Process $forms[0]; $wide = [int](($w.R2 - $w.L) * 0.7); $h = Form 'lumra tile wide' "MinimumSize = (New-Object Drawing.Size $wide, 300)"; Press 9 $h; $n = Seen $h; Check 'a window that stays wider does not leave the screen' ($n.R2 -le $w.R2 -and $n.L -ge $w.L -and $n.R2 - $n.L -gt ($w.R2 - $w.L) / 2) $n
    Stop-Process $forms[1]; $h = Form 'lumra tile fixed' "FormBorderStyle = 'FixedDialog'"; $a = Seen $h; Press 8 $h; $n = Seen $h; Check 'one of a fixed size keeps it, in the middle of the half' ([math]::Abs(($n.R2 - $n.L) - ($a.R2 - $a.L)) -le 2 -and [math]::Abs(($n.L + $n.R2) / 2 - ($l + $half - $s) / 2) -le 3) $n
    Stop-Process $forms[2]; & $exe files "$dir\files"; if (-not (Until { [GD.W]::FindWindow('LumraWindow', 'files') -ne [IntPtr]::Zero })) { throw 'Files did not open' }; Start-Sleep 1; $h = [GD.W]::FindWindow('LumraWindow', 'files'); $a = Seen $h
    Press 9 $h; $n = Seen $h; Check 'Files goes to a half' (Near $n ($half + $s) $t $r $b) $n; Press 14 $h; $n = Seen $h; Check 'and back' (Near $n $a.L $a.T $a.R2 $a.B) "$n, was $a"
    $state = Told 'tiles-list' 'tiles.txt'; Check 'three corners are watched' (@($state -split "`n" -match '^corners\.').Count -eq 3) ($state -replace "`r?`n", ', ')
    Touch 0 0; $o = Told 'overview-list' 'overview.txt'; Check 'the corner at the top left shows all windows' ($o -notmatch 'now=Closed') ($o -split "`n")[0]
    & $exe overview; Start-Sleep 1; $o = Told 'overview-list' 'overview.txt'; Check 'it stays closed while the mouse rests there' ($o -match 'now=Closed') ($o -split "`n")[0]
    Touch ((Screen-Width) - 1) 0; Check 'the one at the top right locks' (Test-Path "$dir\locked.txt")
    Touch ((Screen-Width) - 1) ((Screen-Height) - 1); Check 'the one at the bottom right shows the desktop' ((Get-Content "$dir\corner.txt" -Raw -ErrorAction SilentlyContinue) -match 'desktop')
    Remove-Item "$dir\corner.txt", "$dir\locked.txt" -ErrorAction SilentlyContinue; Touch 0 ((Screen-Height) - 1); $o = Told 'overview-list' 'overview.txt'; Check 'the fourth does nothing' ($o -match 'now=Closed' -and -not (Test-Path "$dir\corner.txt") -and -not (Test-Path "$dir\locked.txt"))
} catch { Check "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)" $false } finally {
    [GD.W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); foreach ($k in 0x25, 0x27, 0x12, 0x5B, 0x11) { [TL.W]::keybd_event($k, 0, 2, [UIntPtr]::Zero) }; [void][GD.W]::SetCursorPos($was.X, $was.Y)
    foreach ($p in $forms) { Stop-Process $p -ErrorAction SilentlyContinue }
    if (Get-Process lumra -ErrorAction SilentlyContinue) { & $exe quit; Start-Sleep 2 }
    if ($dir -like '*\lumra-tiles-*') { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
    [void][TL.W]::SetForegroundWindow($front)
}
if ($bad) { "$bad failed"; exit 1 }
'all checks passed'
