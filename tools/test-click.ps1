# Uses the Island with the real mouse: a click only arrives when nothing of ours lies in front of the pill. After
# everything that brings another of our windows to the front, it has to be on top again. The mouse goes back at the end.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
Add-Type -AssemblyName System.Windows.Forms
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace CL -Name W -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y); [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e); [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);'
Real-Pixels
$wide = Screen-Width; $high = Screen-Height; $mid = [int]($wide / 2); $pill = Scaled 11
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-click-$(Get-Date -Format yyyyMMddHHmmss)"
New-Item -ItemType Directory $dir | Out-Null
(Get-Content "$root\config.default.toml" -Raw).Replace('apps = "taskbar"', 'apps = "own"').Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('player = ""', 'player = "powershell"').Replace('sound = true ', 'sound = false ') | Set-Content "$dir\config.toml" -NoNewline
$env:LUMRA_CONFIG = $dir; $bad = 0
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Look { Remove-Item "$dir\island.txt" -ErrorAction SilentlyContinue; & $exe island-list; for ($i = 0; $i -lt 400 -and -not (Test-Path "$dir\island.txt"); $i++) { Start-Sleep -Milliseconds 10 }; Start-Sleep -Milliseconds 15; $h = @{}; foreach ($l in Get-Content "$dir\island.txt" -Encoding utf8) { $k, $v = $l -split '=', 2; $h[$k] = $v }; $h }
function Until($show, $ms = 2500) { $w = [Diagnostics.Stopwatch]::StartNew(); do { $s = Look; if ($s.show -eq $show -and $s.moving -eq 'false') { return $s }; Start-Sleep -Milliseconds 40 } while ($w.ElapsedMilliseconds -lt $ms); $s }
# Whether the pill itself is what the mouse would hit in its middle and near its ends.
function Front { foreach ($x in ($mid - (Scaled 36)), $mid, ($mid + (Scaled 36))) { $p = New-Object GD.W+P; $p.X = $x; $p.Y = $pill; $t = New-Object Text.StringBuilder 99; [void][CL.W]::GetWindowText([GD.W]::WindowFromPoint($p), $t, 99); if ("$t" -ne 'Lumra island') { return "$t" } }; 'Lumra island' }
function Go($x, $y) { [void][CL.W]::SetCursorPos($x, $y); Start-Sleep -Milliseconds 90 }
function Click($x, $y) { Go $x $y; Assert-Ours; [CL.W]::mouse_event(2, 0, 0, 0, 0); Start-Sleep -Milliseconds 40; [CL.W]::mouse_event(4, 0, 0, 0, 0); Start-Sleep -Milliseconds 60 }
function Away { Go $mid ([int]($high * 0.6)) }
function Button($s, $name) { [int[]]$s["button $name"].Split(' ') }
# A click opens the panel and going away closes it.
function Works($after) { $f = Front; Click $mid $pill; $s = Until 'Panel'; Away; $t = Until 'Idle'; Check "a click opens it $after" ($f -eq 'Lumra island' -and $s.show -eq 'Panel' -and $t.show -eq 'Idle') "in front: $f, $($s.show), then $($t.show)" }
$was = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$was); $cover = $null
try {
    $cover = Start-Cover "$root\assets\folds-dark.png" 60
    Start-Process $exe; Start-Sleep 3; Away
    Works 'at first'; Works 'a second time'; Works 'a third time'
    Click $mid $pill; [void](Until 'Panel'); Click $mid (Scaled 8); $a = Until 'Idle'; Click $mid $pill; $b = Until 'Panel'; Check 'without moving, clicks close it and open it again' ($a.show -eq 'Idle' -and $b.show -eq 'Panel')
    $p = Button $b 'Start(300)'; Click $p[0] $p[1]; $s = Until 'Clock'; $x = $s.timer; $p = Button $s 'Cancel'; Click $p[0] $p[1]; $s = Until 'Idle'; Away; Check 'the mouse starts and cancels a timer' ($x -eq '300' -and -not $s.timer)
    Click 26 16; Start-Sleep -Milliseconds 400; & $exe close; Away; Works 'after the menu'
    Click 600 16; Away; Works 'after a click on the empty bar'
    foreach ($what in 'control', 'notifications', 'search', 'apps') { & $exe $what; Start-Sleep -Milliseconds 700; & $exe $what; Start-Sleep -Milliseconds 700; $f = Front; Check "it is in front after $what" ($f -eq 'Lumra island') $f }
    $f = New-Object Windows.Forms.Form; $f.FormBorderStyle = 'None'; $f.AutoScaleMode = 'None'; $f.BackColor = 'Black'; $f.StartPosition = 'Manual'; $f.TopMost = $true; $f.SetBounds(0, 0, $wide, $high); $f.Show(); $f.Activate()
    $h = [GD.W]::FindWindow('LumraWindow', 'Lumra island'); $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt 4500 -and [GD.W]::IsWindowVisible($h)) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 30 }; $gone = -not [GD.W]::IsWindowVisible($h); $f.Close()
    $w.Restart(); while ($w.ElapsedMilliseconds -lt 4500 -and -not [GD.W]::IsWindowVisible($h)) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 30 }; Start-Sleep -Milliseconds 300
    Check 'a full screen hides it' $gone; Works 'after a full screen'; Works 'and once more'
} catch { Check "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)" $false } finally {
    [void][CL.W]::SetCursorPos($was.X, $was.Y)
    & $exe quit; Start-Sleep 2; if ($cover) { Stop-Process $cover -ErrorAction SilentlyContinue }
}
if ($bad) { exit 1 }
'all checks passed'
