# Opens pictures and PDFs that it makes itself in Preview. Clicks and keys are messages to our own windows, only Ctrl+C, Ctrl+1
# and Ctrl+W are real keys, and those only while such a window is in front. The settings are those of a test folder, where the
# clipboard, "Open with" and Explorer are only written down. With -Shots pictures of the windows are saved there.
param([string]$Shots = '', [string]$Theme = 'light')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -AssemblyName System.Drawing
Add-Type -Namespace PV -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
public struct R { public int L, T, R2, B; }
"@
Real-Pixels
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-preview-$(Get-Date -Format yyyyMMddHHmmss)"
$files = New-Item -ItemType Directory "$dir\pictures"
(Get-Content "$root\config.default.toml" -Raw).Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('theme = "auto"', "theme = `"$Theme`"") | Set-Content "$dir\config.toml" -NoNewline
$env:LUMRA_CONFIG = $dir
$bad = 0
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }

# the files: two pictures, one of them held sideways, a PDF with five pages and two that cannot be opened
function Picture($name, $w, $h, $kind, $held = 0) {
    $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b)
    $g.FillRectangle((New-Object Drawing.Drawing2D.LinearGradientBrush ([Drawing.Rectangle]::new(0, 0, $w, $h)), ([Drawing.Color]::SteelBlue), ([Drawing.Color]::Moccasin), 90), 0, 0, $w, $h)
    $g.FillEllipse([Drawing.Brushes]::Gold, $w * 0.6, $h * 0.2, $h * 0.2, $h * 0.2); $g.FillRectangle([Drawing.Brushes]::SeaGreen, 0, $h * 0.75, $w, $h * 0.25)
    if ($held) { $i = [Runtime.Serialization.FormatterServices]::GetUninitializedObject([Drawing.Imaging.PropertyItem]); $i.Id = 0x112; $i.Type = 3; $i.Len = 2; $i.Value = [byte[]]($held, 0); $b.SetPropertyItem($i) }
    $b.Save("$files\$name", $kind); $g.Dispose(); $b.Dispose()
}
function Pages($name, $n) {
    $all = @('<< /Type /Catalog /Pages 2 0 R >>', "<< /Type /Pages /Count $n /Kids [$((0..($n - 1) | ForEach-Object { "$(4 + 2 * $_) 0 R" }) -join ' ')] >>", '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>')
    foreach ($i in 0..($n - 1)) {
        $all += "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F 3 0 R >> >> /Contents $(5 + 2 * $i) 0 R >>"
        $t = "0.2 0.4 0.6 rg 54 678 90 60 re f 0.1 g BT /F 26 Tf 162 698 Td (Chapter $($i + 1)) Tj ET"; $all += "<< /Length $($t.Length) >>`nstream`n$t`nendstream"
    }
    $o = "%PDF-1.4`n"; $at = foreach ($i in 0..($all.Count - 1)) { $o.Length; $o += "$($i + 1) 0 obj`n$($all[$i])`nendobj`n" }
    $end = $o.Length; $o += "xref`n0 $($all.Count + 1)`n0000000000 65535 f `n$(($at | ForEach-Object { "$($_.ToString('0000000000')) 00000 n `n" }) -join '')trailer`n<< /Size $($all.Count + 1) /Root 1 0 R >>`nstartxref`n$end`n%%EOF`n"
    [IO.File]::WriteAllText("$files\$name", $o, [Text.Encoding]::ASCII)
}
Picture 'a1.png' 1600 1000 ([Drawing.Imaging.ImageFormat]::Png)
Picture 'a2.jpg' 1200 800 ([Drawing.Imaging.ImageFormat]::Jpeg) 6
Pages 'b.pdf' 5
'this is not a picture' | Set-Content "$files\broken.png"
'neither is this' | Set-Content "$files\broken.pdf"
function Sums { (Get-ChildItem $files | Sort-Object Name | ForEach-Object { "$($_.Name) $((Get-FileHash $_.FullName).Hash) $($_.LastWriteTimeUtc.Ticks)" }) -join "`n" }
$sums = Sums

function Win($name) { [GD.W]::FindWindow('LumraWindow', $name) }
function Until($what, $ms = 4000) { $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.ElapsedMilliseconds -lt $ms) { if (& $what) { return $true }; Start-Sleep -Milliseconds 25 }; $false }
function Told($cmd, $file) { Remove-Item "$dir\$file" -ErrorAction SilentlyContinue; & $exe $cmd; [void](Until { Test-Path "$dir\$file" } 1000); Start-Sleep -Milliseconds 25; @(Get-Content "$dir\$file" -Encoding utf8 -ErrorAction SilentlyContinue) }
function List { Told 'preview-list' 'preview.txt' } # of the window in front
function Says($words, $ms = 4000) { Until { (List) -match $words } $ms }
function Fact($key) { if ((List) -join ' ' -match "\b$key=(\S+)") { $Matches[1] } }
function Place($what) { $l = @((List) -match "^$([regex]::Escape($what)) \| ")[0]; if (-not $l) { throw "$what is not in the window" }; , [int[]](($l -split ' \| ')[1].Split(' ')) }
function Middle($what) { $r = Place $what; , @([int](($r[0] + $r[2]) / 2), [int](($r[1] + $r[3]) / 2)) }
function Send($h, $m, $p, $held = 0) { $r = New-Object PV.W+R; [void][PV.W]::GetWindowRect($h, [ref]$r); [void][PV.W]::PostMessage($h, $m, [IntPtr]$held, [IntPtr]((($p[1] - $r.T) -shl 16) -bor (($p[0] - $r.L) -band 0xffff))); Start-Sleep -Milliseconds 40 }
function Click($h, $p) { foreach ($m in 0x200, 0x201, 0x202) { Send $h $m $p }; Start-Sleep -Milliseconds 120 }
function Wheel($h, [int]$by, $p, $held = 0) { [void][PV.W]::PostMessage($h, 0x20A, [IntPtr]($by * 65536 + $held), [IntPtr](($p[1] -shl 16) -bor $p[0])); Start-Sleep -Milliseconds 250 }
function Key($h, $k) { [void][PV.W]::PostMessage($h, 0x100, [IntPtr]$k, [IntPtr]0); Start-Sleep -Milliseconds 150 }
function Ctrl($name, $k) { & $exe preview "$files\$name"; Start-Sleep -Milliseconds 600; Assert-OurKeys; # opening it again brings it to the front
    foreach ($e in @(0x11, 0), @($k, 0), @($k, 2), @(0x11, 2)) { [PV.W]::keybd_event($e[0], 0, $e[1], [UIntPtr]::Zero) }; Start-Sleep -Milliseconds 300 }
function Open($name) { $t = [Diagnostics.Stopwatch]::StartNew(); & $exe preview "$files\$name"; $ok = Until { $h = Win $name; $h -ne [IntPtr]::Zero -and [GD.W]::IsWindowVisible($h) }; $script:ms = $t.ElapsedMilliseconds; Start-Sleep -Milliseconds 300; $ok }
function Did { Start-Sleep -Milliseconds 300; Get-Content "$dir\preview-did.txt" -ErrorAction SilentlyContinue }
function Shoot($h, $name) { if ($Shots) { $r = New-Object PV.W+R; [void][PV.W]::GetWindowRect($h, [ref]$r); $x = [Math]::Max(0, $r.L - 30); $y = [Math]::Max(0, $r.T - 30); $w = $r.R2 - $x + 30; $t = $r.B - $y + 30; Assert-Covered $x $y $w $t $cover; & "$PSScriptRoot\shot.ps1" -X $x -Y $y -W $w -H $t -Out "$Shots\$Theme-$name.png" } }

$front = [GD.W]::GetForegroundWindow(); $cover = $null
try {
    if ($Shots) { New-Item -ItemType Directory -Force $Shots | Out-Null; $cover = Start-Cover "$root\assets\folds-$Theme.png" 60 }
    Start-Process $exe; Start-Sleep 3
    # a picture
    Check 'a picture opens' (Open 'a1.png') "after $ms ms"; $a = Win 'a1.png'
    Check 'it is read and fits the window' ((Says 'sharp=true') -and (Fact 'fit') -eq 'true') "zoom $(Fact 'zoom')"
    Check 'the name and size are shown' ((List) -match 'about=1600 . 1000')
    Check 'the dock shows it as an app' ((Told 'dock-list' 'dock.txt') -match '^Preview \| .*windows=1$')
    Check 'there is a picture after it, and none before' (Says 'beside=\(false, true\)')
    Shoot $a 'picture'
    $s = Place 'sheet=1'; $p = @([int]($s[0] + ($s[2] - $s[0]) * 0.3), [int]($s[1] + ($s[3] - $s[1]) * 0.6))
    foreach ($i in 1..5) { Wheel $a 120 $p 8 }
    $n = Place 'sheet=1'; $u = ($p[0] - $n[0]) / ($n[2] - $n[0]); $v = ($p[1] - $n[1]) / ($n[3] - $n[1])
    Check 'the wheel with Ctrl zooms at the pointer' (($n[2] - $n[0]) -gt 1.5 * ($s[2] - $s[0]) -and [Math]::Abs($u - 0.3) -lt 0.01 -and [Math]::Abs($v - 0.6) -lt 0.01) ('{0:n3} {1:n3}' -f $u, $v)
    Check 'and reads what is seen in that size' (Says 'sharp=true')
    Send $a 0x200 $p; Send $a 0x201 $p 1; Send $a 0x200 @(($p[0] - 80), ($p[1] - 50)) 1; Send $a 0x202 @(($p[0] - 80), ($p[1] - 50)); $m = Place 'sheet=1'
    Check 'the mouse moves it' ($m[0] -eq $n[0] - 80 -and $m[1] -eq $n[1] - 50) "$($m[0] - $n[0]), $($m[1] - $n[1])"
    Shoot $a 'zoomed'
    Ctrl 'a1.png' 0x31; Check 'Ctrl+1 shows its real size' ((Fact 'zoom') -eq '1.000')
    Ctrl 'a1.png' 0x43; Check 'Ctrl+C would copy all of it' ((Did) -eq 'copy 1600 x 1000') (Did)
    Click $a (Middle 'Open'); Check '"Open with" would open' ((Did) -eq 'open with')
    Click $a (Middle 'Folder'); Check '"Show in folder" would open' ((Did) -eq 'show in folder')
    Key $a 0x52; Check 'R turns it' ((Fact 'turns') -eq '1' -and (List) -match 'about=1000 . 1600')
    Click $a (Middle 'Next'); $ok = Until { (Win 'a2.jpg') -eq $a }
    Check 'the next picture comes into the same window, and lies as the camera was held' ($ok -and (Says 'about=800 . 1200'))
    Check 'and it can go back' ((Says 'beside=\(true, true\)') -and $(Key $a 0x25; Until { (Win 'a1.png') -eq $a }) -and (Says 'about=1600 . 1000'))
    # the size of the window
    [void][PV.W]::SetWindowPos($a, [IntPtr]::Zero, 0, 0, 900, 640, 0x16); Start-Sleep -Milliseconds 300; $q = New-Object PV.W+R; [void][PV.W]::GetWindowRect($a, [ref]$q); $s = Place 'sheet=1'
    Check 'the picture follows the size of the window' ((Fact 'fit') -eq 'true' -and $s[0] -ge $q.L -and $s[2] -le $q.R2 -and $s[3] -le $q.B -and (Says 'sharp=true')) "zoom $(Fact 'zoom')"
    Click $a (Middle 'Grow'); $w = Place 'Close'; Click $a (Middle 'Grow'); $r = New-Object PV.W+R; [void][PV.W]::GetWindowRect($a, [ref]$r)
    Check 'the green button fills the screen and goes back' ($w[0] -lt $q.L -and $r.L -eq $q.L -and $r.R2 -eq $q.R2)
    # a PDF, in a window of its own
    Check 'a PDF opens' (Open 'b.pdf') "after $ms ms"; $b = Win 'b.pdf'
    Check 'with its pages at the side' ((Says 'about=Page 1 of 5') -and (Fact 'side') -eq 'true' -and (Says 'sharp=true')) "$(Fact 'small') small ones"
    Check 'the dock still shows one app, with two windows' (@((Told 'dock-list' 'dock.txt') -match '^Preview \| .*windows=2$').Count -eq 1)
    Shoot $b 'pdf'
    & $exe preview "$files\b.pdf"; Start-Sleep -Milliseconds 700
    Check 'the same file brings no other window' (@(Get-CimInstance Win32_Process -Filter "Name='lumra.exe'" | Where-Object CommandLine -match 'lumra\.exe"? preview ').Count -eq 2)
    Click $b (Middle 'Page(2)'); Check 'a click at the side goes to that page' ((Fact 'page') -eq '3')
    $y = (Place 'sheet=3')[1]; Wheel $b -120 (Middle 'sheet=3'); Start-Sleep -Milliseconds 300; Check 'the wheel scrolls' ((Place 'sheet=3')[1] -lt $y) "$((Place 'sheet=3')[1] - $y) pixels"
    Key $b 0x23; Check 'End goes to the last page' ((Fact 'page') -eq '5' -and (Says 'sharp=true')); Key $b 0x24; Check 'and Home to the first' ((Fact 'page') -eq '1')
    Click $b (Middle 'Side'); Check 'the pages at the side can be hidden' ((Fact 'side') -eq 'false')
    foreach ($h in $a, $b) { $i = [uint32]0; [void][GD.W]::GetWindowThreadProcessId($h, [ref]$i); $m = Get-Process -Id $i; "      memory of the $(if ($h -eq $a) { 'picture' } else { 'PDF' }): private {0:n1} MB, working set {1:n1} MB, processor {2:n2} s" -f ($m.PrivateMemorySize64 / 1MB), ($m.WorkingSet64 / 1MB), $m.TotalProcessorTime.TotalSeconds }
    # files that cannot be opened
    foreach ($f in 'broken.png', 'broken.pdf') { Check "$f gives a message" ((Open $f) -and (Says 'trouble=Some\(Broken\)')); Shoot (Win $f) $f.Replace('.', '-'); Key (Win $f) 0x1B; Check 'and Esc closes it' (Until { (Win $f) -eq [IntPtr]::Zero }) }
    Ctrl 'b.pdf' 0x57; Check 'Ctrl+W closes a window' (Until { (Win 'b.pdf') -eq [IntPtr]::Zero })
    Check 'the files are as they were' ((Sums) -eq $sums)
    & $exe quit; Check 'the other one closes with the desktop' (Until { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 5000)
} catch { Check "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)" $false } finally {
    if (Get-Process lumra -ErrorAction SilentlyContinue) { & $exe quit; Start-Sleep 2 }
    if ($cover) { Stop-Process $cover -ErrorAction SilentlyContinue }
    [void][PV.W]::SetForegroundWindow($front)
    Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
}
if ($bad) { exit 1 }
'all checks passed'
