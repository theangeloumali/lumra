param([string]$Shots = '', [string]$Theme = 'light')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace SH -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
public struct R { public int L, T, R2, B; }
"@
Add-Type -AssemblyName System.Drawing
Real-Pixels
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-shots-$(Get-Date -Format yyyyMMddHHmmss)"; $out = "$dir\shots"
New-Item -ItemType Directory $dir, "$dir\files" | Out-Null
(Get-Content "$root\config.default.toml" -Raw).Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('theme = "auto"', "theme = `"$Theme`"").Replace('folder = "pictures"', "folder = `"$out`"").Replace('stays = 5', 'stays = 3') | Set-Content "$dir\config.toml" -NoNewline
$env:LUMRA_CONFIG = $dir; $bad = 0; $cover = $null; $front = [GD.W]::GetForegroundWindow()
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Until([scriptblock]$s, $n = 40) { for ($i = 0; $i -lt $n; $i++) { if (& $s) { return $true }; Start-Sleep -Milliseconds 100 }; [bool](& $s) }
function Win($t) { [GD.W]::FindWindow('LumraWindow', $t) }
function Seen($t) { $h = Win $t; $h -ne [IntPtr]::Zero -and [GD.W]::IsWindowVisible($h) }
function Told { Remove-Item "$dir\shot.txt" -ErrorAction SilentlyContinue; & $exe shot-list; [void](Until { Test-Path "$dir\shot.txt" } 10); Start-Sleep -Milliseconds 40; "$(Get-Content "$dir\shot.txt" -Raw -ErrorAction SilentlyContinue)".Trim() }
function Notes { "$(Get-Content "$dir\files.txt" -Raw -ErrorAction SilentlyContinue)" }
function Files { @(Get-ChildItem $out -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime) }
function Send($t, $m, $x, $y, $held = 0) { $h = Win $t; $r = New-Object SH.W+R; [void][SH.W]::GetWindowRect($h, [ref]$r); [void][SH.W]::PostMessage($h, $m, [IntPtr]$held, [IntPtr]((($y - $r.T) -shl 16) -bor (($x - $r.L) -band 0xffff))); Start-Sleep -Milliseconds 60 }
function Key($t, $k) { [void][SH.W]::PostMessage((Win $t), 0x100, [IntPtr]$k, [IntPtr]0); Start-Sleep -Milliseconds 150 }
function Ask($kind) { $script:n = @(Files).Count; & $exe shot $kind; if (-not (Until { Seen 'lumra shot' })) { throw "nothing asks for the $kind" }; Start-Sleep -Milliseconds 150 }
function Taken { [void](Until { @(Files).Count -gt $script:n }); Start-Sleep -Milliseconds 200; if (@(Files).Count -le $script:n) { throw 'no file was saved' }; [Drawing.Bitmap]::new((Files)[-1].FullName) }
function Gone { [void](Until { -not (Seen 'lumra shot picture') } 80) }
function Keep($bmp, $name) { if ($Shots) { New-Item -ItemType Directory -Force $Shots | Out-Null; $bmp.Save("$Shots\shot-$name.png") } }
try {
    & $exe; if (-not (Until { Test-Path "$dir\started.txt" } 100)) { throw 'Lumra did not start' }; Start-Sleep 2
    Check 'the shortcuts are ready' (@((Get-Content "$dir\hotkey.txt") -match 'alt\+shift\+[345]: ready').Count -eq 3) ((Get-Content "$dir\hotkey.txt") -join ', ')
    $cover = Start-Cover "$root\assets\folds-dark.png" 120; $w = Screen-Width; $h = Screen-Height
    $n = 0; $t = [Diagnostics.Stopwatch]::StartNew(); [void][SH.W]::PostMessage((Win 'lumra main'), 0x312, [IntPtr]5, [IntPtr]0)
    Check 'a small picture comes at once' (Until { Seen 'lumra shot picture' }) "after $($t.ElapsedMilliseconds) ms"
    $whole = Taken; Check 'the whole screen is saved' ($whole.Width -eq $w -and $whole.Height -eq $h) "$($whole.Width)x$($whole.Height) $((Files)[-1].Name)"
    Check 'with the date as its name' ((Files)[-1].Name -match '^Screenshot \d{4}-\d\d-\d\d at \d\d\.\d\d\.\d\d\.png$'); Keep $whole 'screen'
    Start-Sleep -Milliseconds 500; $s = Told; Check 'the small picture knows its file' ($s -match [regex]::Escape((Files)[-1].Name)) $s
    Check 'a copy under test leaves the clipboard alone' ((Notes) -match 'Copy the screenshot')
    $r = [int[]](($s -split ' at=')[1] -split ' '); $mid = [int](($r[0] + $r[2]) / 2), [int](($r[1] + $r[3]) / 2); Check 'it lies in the corner at the bottom right' ($r[2] -gt $w - (Scaled 40) -and $r[0] -gt $w / 2 -and $r[1] -gt $h / 2) ($r -join ' ')
    foreach ($m in 0x200, 0x201, 0x202) { Send 'lumra shot picture' $m $mid[0] $mid[1] }; Check 'a click opens it' (Until { (Notes) -match 'Preview .*Screenshot' }); Gone; Check 'and it goes away' (-not (Seen 'lumra shot picture'))
    Ask 'area'; $x = [int]($w / 4); $y = [int]($h / 4)
    Send 'lumra shot' 0x201 $x $y; Send 'lumra shot' 0x200 ($x + 200) ($y + 100) 1; Send 'lumra shot' 0x200 ($x + 399) ($y + 299) 1; $s = Told; Check 'the part is shown while it is chosen' ($s -match 'kind=Area lit=Some') $s
    Send 'lumra shot' 0x202 ($x + 399) ($y + 299); $part = Taken; Check 'exactly this part is saved' ($part.Width -eq 400 -and $part.Height -eq 300) "$($part.Width)x$($part.Height)"
    $same = 0; foreach ($i in 0..19) { $p = ($i * 19), ($i * 14); if ($part.GetPixel($p[0], $p[1]).ToArgb() -eq $whole.GetPixel($x + $p[0], $y + $p[1]).ToArgb()) { $same++ } }; Check 'with the same pixels as the screen' ($same -eq 20) "$same of 20"; Keep $part 'area'; $part.Dispose()
    Gone; Check 'left alone, the small picture goes away' (-not (Seen 'lumra shot picture'))
    Ask 'area'; Key 'lumra shot' 0x1B; Start-Sleep 1; Check 'Escape takes none' (@(Files).Count -eq $n -and -not (Seen 'lumra shot'))
    Ask 'area'; Send 'lumra shot' 0x201 $x $y; Send 'lumra shot' 0x202 $x $y; Check 'a click without a part goes on asking' (Seen 'lumra shot'); Send 'lumra shot' 0x205 $x $y; Start-Sleep 1; Check 'the right button takes none' (@(Files).Count -eq $n -and -not (Seen 'lumra shot'))
    & $exe files "$dir\files"; if (-not (Until { Seen 'files' })) { throw 'Files did not open' }; Start-Sleep 1; [GD.W]::mouse_event(1, 0, 0, 0, [UIntPtr]::Zero); [void][GD.W]::SetWindowPos((Win 'files'), [IntPtr](-1), 0, 0, 0, 0, 0x13); $q = New-Object SH.W+R; [void][SH.W]::GetWindowRect((Win 'files'), [ref]$q)
    $red = New-Object Windows.Forms.Form -Property @{ FormBorderStyle = 'None'; StartPosition = 'Manual'; ShowInTaskbar = $false; TopMost = $true; BackColor = 'Red'; Left = $q.L + 300; Top = $q.T + 120; Width = 160; Height = 90 }; $red.Show(); [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 300
    Ask 'area'; Key 'lumra shot' 0x20; Send 'lumra shot' 0x200 ($q.L + 120) ([int](($q.T + $q.B) / 2)); $s = Told; Check 'the space bar changes to windows, and finds one' ($s -match 'kind=Window .*window=Some') $s
    foreach ($m in 0x201, 0x202) { Send 'lumra shot' $m ($q.L + 120) ([int](($q.T + $q.B) / 2)) }; $one = Taken; Check 'the window is saved' ([math]::Abs($one.Width - ($q.R2 - $q.L)) -le 2 -and [math]::Abs($one.Height - ($q.B - $q.T)) -le 2) "$($one.Width)x$($one.Height) of $($q.R2 - $q.L)x$($q.B - $q.T)"
    $c = $one.GetPixel(380, 165); Check 'without what lies in front of it' ($c.R -lt 200 -or $c.G -gt 60) "$c"; $red.Close()
    Check 'with clear corners' ($one.GetPixel(0, 0).A -eq 0 -and $one.GetPixel($one.Width - 1, $one.Height - 1).A -eq 0 -and $one.GetPixel([int]($one.Width / 2), [int]($one.Height / 2)).A -eq 255); Keep $one 'window'; $one.Dispose(); $whole.Dispose(); Gone
    (Get-Content "$dir\config.toml" -Raw).Replace('format = "png"', 'format = "jpg"').Replace('stays = 3', 'stays = 0') | Set-Content "$dir\config.toml" -NoNewline
    $n = @(Files).Count; & $exe shot screen; $j = Taken; Check 'as JPEG, and without the small picture' ((Files)[-1].Extension -eq '.jpg' -and $j.Width -eq $w -and -not (Seen 'lumra shot picture')); $j.Dispose()
    Check 'nothing is left running' (Until { -not (Get-CimInstance Win32_Process -Filter "Name='lumra.exe'" | Where-Object CommandLine -match ' shot ') })
} catch { Check "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)" $false } finally {
    foreach ($t in 'lumra shot', 'lumra shot picture') { if ((Win $t) -ne [IntPtr]::Zero) { [void][SH.W]::PostMessage((Win $t), 0x10, [IntPtr]0, [IntPtr]0) } }
    if (Get-Process lumra -ErrorAction SilentlyContinue) { & $exe quit; Start-Sleep 2 }
    if ($cover) { Stop-Process $cover -ErrorAction SilentlyContinue }
    if ($dir -like '*\lumra-shots-*') { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
    [void][SH.W]::SetForegroundWindow($front)
}
if ($bad) { exit 1 }
'all checks passed'
