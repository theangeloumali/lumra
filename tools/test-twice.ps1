# Real clicks on the menu bar of the Lumra that is running: a title opens its panel, and a second click closes it, after
# any pause. Messages instead of clicks do not show what a click does to the window in front. It moves the mouse for about
# 20 seconds and puts it back. Every click only happens over a window of Lumra.
param([string]$Exe = "$env:USERPROFILE\.config\lumra\lumra.exe", [string]$Dir = "$env:USERPROFILE\.config\lumra")
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"; Real-Pixels
Add-Type -Namespace TW -Name W -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y); [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);'
$ids = @(Get-Process lumra -ErrorAction SilentlyContinue | Where-Object Path -eq $Exe).Id; if (-not $ids) { 'Lumra is not running'; exit 2 }
$script:bad = 0
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Click { Assert-Ours $ids; [TW.W]::mouse_event(2, 0, 0, 0, 0); Start-Sleep -Milliseconds 40; [TW.W]::mouse_event(4, 0, 0, 0, 0) }
function Lines($what) { $file = "$Dir\$(@{ bar = 'bar'; control = 'control'; notifications = 'center' }[$what]).txt"; Remove-Item $file -ErrorAction SilentlyContinue; & $Exe "$what-list"; for ($i = 0; $i -lt 60 -and -not ((Test-Path $file) -and (Get-Item $file).Length); $i++) { Start-Sleep -Milliseconds 50 }; Start-Sleep -Milliseconds 30; @(Get-Content $file) }
function Settles($open) { for ($i = 0; $i -lt 8; $i++) { if ((Any-Open) -eq $open) { return $true }; Start-Sleep -Milliseconds 250 }; $false }
function Any-Open { (Lines 'bar')[0] -ne 'open=None' -or (Lines 'control')[0] -match 'open=true' -or (Lines 'notifications')[0] -match 'open=true' }
$old = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$old); $at = @{}
foreach ($l in Lines 'bar') { if ($l -match '^(\w+) (-?\d+) (-?\d+) (-?\d+) (-?\d+)$') { $at[$Matches[1]] = @([int](([int]$Matches[2] + [int]$Matches[4]) / 2), [int](([int]$Matches[3] + [int]$Matches[5]) / 2)) } }
try {
    if (Any-Open) { throw 'something is open already' }
    foreach ($n in 'Clock', 'Control', 'Volume', 'Logo') { foreach ($pause in 1000, 300) {
        if (-not $at[$n]) { continue }
        [void][TW.W]::SetCursorPos($at[$n][0], $at[$n][1]); Start-Sleep -Milliseconds 100
        Click; Start-Sleep -Milliseconds $pause; $a = if ($pause -gt 500) { Settles $true } else { $true }; Click; Start-Sleep -Milliseconds 350; $b = -not (Settles $false)
        Check "$n opens, and closes with a second click after $pause ms" ($a -and -not $b); if ($b) { Click; Start-Sleep -Milliseconds 400 }
    } }
} catch { Check "stopped: $_" $false } finally { [void][TW.W]::SetCursorPos($old.X, $old.Y); 'bar', 'control', 'center' | ForEach-Object { Remove-Item "$Dir\$_.txt" -ErrorAction SilentlyContinue } }
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
