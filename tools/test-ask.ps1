# Checks the question before a restart or shutdown. The PC never really restarts: a copy with its own settings folder only
# writes down what it would have done, and before every yes the test makes sure that it talks to that copy.
# With -Mouse the real mouse and keyboard are used, over a test wallpaper. -Out saves pictures, dark and light.
param([switch]$Mouse, [string]$Out = '')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace QA -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, UIntPtr e);
[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
public struct R { public int L, T, R2, B; }
"@
Real-Pixels
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-ask-$(Get-Date -Format yyyyMMddHHmmss)"
New-Item -ItemType Directory $dir | Out-Null; if ($Out) { New-Item -ItemType Directory $Out -Force | Out-Null }
$env:LUMRA_CONFIG = $dir
$fail = 0; $cover = $null
function Check($name, $ok, $more = '') { if (-not $ok) { $script:fail++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Win($n) { [GD.W]::FindWindow('LumraWindow', "Lumra $n") }
function Until($f, $ms = 1500) { for ($i = 0; $i -lt $ms / 25; $i++) { if (& $f) { return $true }; Start-Sleep -Milliseconds 25 }; $false }
# What the question says. The answer comes from our own folder, so it also proves which copy is talking.
function State {
    Remove-Item "$dir\ask.txt" -ErrorAction SilentlyContinue; & $exe ask-list
    if (-not (Until { (Test-Path "$dir\ask.txt") -and (Get-Item "$dir\ask.txt").Length })) { throw 'the copy under test does not answer' }
    $s = @{}; foreach ($l in Get-Content "$dir\ask.txt") { $k, $v = $l.Split('=', 2); $s[$k] = $v }; $s
}
function Spot($s, $which) { $m = [regex]::Matches($s["${which}_at"], '-?\d+'); , @([int]$m[0].Value, [int]$m[1].Value) }
function Open-It($down) { & $exe ask $down; if (-not (Until { (State).open -eq 'true' })) { throw 'the question did not open' }; State }
function Closed { Until { (State).open -eq 'false' } }
function Would { $f = "$dir\shutdown.txt"; if (Test-Path $f) { Get-Content $f; Remove-Item $f } else { 'nothing' } }
function Send($m, $w, $p) {
    $h = Win 'question'; if (-not (Test-Ours $h)) { throw 'the question does not belong to this test' }
    $l = 0; if ($p) { $r = New-Object QA.W+R; [void][QA.W]::GetWindowRect($h, [ref]$r); $l = (($p[1] - $r.T) -shl 16) -bor (($p[0] - $r.L) -band 0xffff) }
    [void][QA.W]::PostMessage($h, $m, [IntPtr]$w, [IntPtr]$l)
}
function Key($k) { Send 0x100 $k }
function Press($p, $to = $p) { Send 0x200 0 $p; Send 0x201 1 $p; Send 0x202 0 $to }
function Start-Copy($theme) {
    (Get-Content "$root\config.default.toml" -Raw).Replace('theme = "auto"', "theme = `"$theme`"").Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('files = true', 'files = false') | Set-Content "$dir\config.toml"
    Start-Process $exe
    if (-not (Until { (Win 'question') -ne [IntPtr]::Zero -or [GD.W]::IsWindowVisible((Win 'bar')) } 6000)) { throw 'Lumra did not start' }
    Start-Sleep -Milliseconds 500; if ((State).open -ne 'false') { throw 'unexpected question' }
}
function Stop-Copy { & $exe quit; [void](Until { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 4000) }
function Picture($n) { if ($Out) { Start-Sleep -Milliseconds 250; Assert-Covered 660 300 600 420 $cover; & "$PSScriptRoot\shot.ps1" -X 660 -Y 300 -W 600 -H 420 -Out "$Out\$n.png" } }
$home0 = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$home0)
try {
    Start-Copy 'dark'
    $s = Open-It 0
    Check 'asks before a restart' ($s.title -eq 'Are you sure you want to restart your computer now?' -and $s.yes -eq 'Restart') $s.title
    Key 0x1B; Check 'Escape says no' ((Closed) -and (Would) -eq 'nothing')
    $s = Open-It 0; Press (Spot $s 'no'); Check 'Cancel says no' ((Closed) -and (Would) -eq 'nothing')
    $s = Open-It 0; Press (Spot $s 'yes') (Spot $s 'no'); Start-Sleep -Milliseconds 150
    Check 'letting go on another button does nothing' ((State).open -eq 'true' -and (Would) -eq 'nothing')
    Send 0x202 0 (Spot $s 'yes'); Start-Sleep -Milliseconds 150; Check 'letting go without pressing does nothing' ((State).open -eq 'true' -and (Would) -eq 'nothing')
    [void][QA.W]::PostMessage((Win 'question'), 0x100, [IntPtr]0x0D, [IntPtr]0x40000001); Start-Sleep -Milliseconds 150
    Check 'a key still held down does nothing' ((State).open -eq 'true' -and (Would) -eq 'nothing')
    Press (Spot $s 'yes'); $o = Closed; $w = Would; Check 'Restart restarts, once' ($o -and $w -eq '/r /t 0' -and (Would) -eq 'nothing') "shutdown.exe $w"
    $s = Open-It 1; Check 'asks before shutting down' ($s.title -eq 'Are you sure you want to shut down your computer now?' -and $s.yes -eq 'Shut Down') $s.title
    Key 0x0D; $o = Closed; $w = Would; Check 'Enter shuts down' ($o -and $w -eq '/s /t 0') "shutdown.exe $w"
    [void](Open-It 1); Key 0x09; Key 0x0D; Check 'Tab chooses Cancel, Enter takes it' ((Closed) -and (Would) -eq 'nothing')
    [void](Open-It 1); Key 0x09; Key 0x27; $f = (State).focus; Key 0x20; $o = Closed; $w = Would; Check 'an arrow chooses the other button, Space takes it' ($o -and $w -eq '/s /t 0') "$f"
    [void](Open-It 0); & $exe search; Check 'going to another window says no' ((Closed) -and (Would) -eq 'nothing'); & $exe search; Start-Sleep -Milliseconds 200
    & $exe menu 0; Start-Sleep -Milliseconds 300; $m = Win 'menu'; if (-not (Test-Ours $m)) { throw 'not our menu' }
    foreach ($k in 0x26, 0x26, 0x26, 0x0D) { [void][QA.W]::PostMessage($m, 0x100, [IntPtr]$k, [IntPtr]0) }
    [void](Until { (State).open -eq 'true' }); $s = State
    Check 'the menu item opens it, in front and with the keyboard' ($s.title -like '*shut down*' -and [GD.W]::GetForegroundWindow() -eq (Win 'question') -and -not [GD.W]::IsWindowVisible($m)); Key 0x1B; [void](Closed)
    $id = (Get-Process lumra | Sort-Object PrivateMemorySize64 | Select-Object -Last 1).Id
    $a = (Get-Process -Id $id).PrivateMemorySize64; foreach ($i in 1..25) { & $exe ask 0; Start-Sleep -Milliseconds 40; Key 0x1B; Start-Sleep -Milliseconds 25 }; Start-Sleep -Milliseconds 400
    $g = [math]::Round(((Get-Process -Id $id).PrivateMemorySize64 - $a) / 1KB); Check '25 questions leave nothing behind in memory' ($g -lt 800 -and (State).open -eq 'false' -and (Would) -eq 'nothing') "$g KB"
    if ($Mouse -or $Out) { $cover = Start-Cover "$root\assets\folds-dark.png" 40 }
    if ($Out) { [void](Open-It 0); Picture 'dark-restart'; Key 0x1B; [void](Closed); $s = Open-It 1; Key 0x09; Picture 'dark-shutdown-tab'; Key 0x1B; [void](Closed) }
    if ($Mouse) {
        function Go($p) { [void][QA.W]::SetCursorPos($p[0], $p[1]); Start-Sleep -Milliseconds 120 }
        function Click { Assert-Ours; [QA.W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40; [QA.W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 250 }
        function Tap($k) { Assert-OurKeys; [QA.W]::keybd_event($k, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40; [QA.W]::keybd_event($k, 0, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 200 }
        function From-Menu($up) { & $exe menu 0; Start-Sleep -Milliseconds 350; $r = New-Object QA.W+R; [void][QA.W]::GetWindowRect((Win 'menu'), [ref]$r); Go @([int]($r.L + 60), [int]($r.B - 7.5 - 31.25 * $up)); Click; if (-not (Until { (State).open -eq 'true' })) { throw 'the menu did not open the question' }; State }
        $s = From-Menu 2.85; Check 'real mouse: menu, Shut Down...' ($s.title -like '*shut down*') $s.title
        Go (Spot $s 'no'); Click; Check 'real mouse: Cancel' ((Closed) -and (Would) -eq 'nothing')
        $s = From-Menu 3.85; Check 'real mouse: menu, Restart...' ($s.title -like '*restart*') $s.title
        Go (Spot $s 'yes'); Click; $o = Closed; $w = Would; Check 'real mouse: Restart' ($o -and $w -eq '/r /t 0') "shutdown.exe $w"
        [void](From-Menu 2.85); Tap 0x1B; Check 'real keyboard: Escape' ((Closed) -and (Would) -eq 'nothing')
        [void](From-Menu 2.85); Tap 0x0D; $o = Closed; $w = Would; Check 'real keyboard: Enter' ($o -and $w -eq '/s /t 0') "shutdown.exe $w"
    }
    if ($Out) {
        Stop-Copy; if (-not $cover.HasExited) { Stop-Process $cover }; Start-Copy 'light'; $cover = Start-Cover "$root\assets\folds-light.png" 15
        [void](Open-It 0); Picture 'light-restart'; Key 0x1B; [void](Closed); [void](Open-It 1); Picture 'light-shutdown'; Key 0x1B
    }
} catch { "FAIL  stopped early: $_"; $fail++ }
finally {
    Stop-Copy; if ($cover -and -not $cover.HasExited) { Stop-Process $cover -ErrorAction SilentlyContinue }
    if ($Mouse) { [void][QA.W]::SetCursorPos($home0.X, $home0.Y) }
    Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
}
exit [int]($fail -gt 0)
