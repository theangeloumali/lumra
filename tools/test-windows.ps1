# Clicks on the icon of an app with several windows, with the real mouse: all of them come to the front in their order, a
# second click shows the list of them, and a minimised one stays in the dock. The windows belong to this test. The mouse goes back at the end.
param([int]$Rounds = 8)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"; Real-Pixels
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"; $script:bad = 0
if (Get-Process lumra, charmap -ErrorAction SilentlyContinue) { 'Lumra or the character map already runs'; exit 2 }
Add-Type -AssemblyName System.Windows.Forms
Add-Type -Namespace AW -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, UIntPtr e);
[DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetTopWindow(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint c);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
"@
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-windows-$(Get-Date -Format yyyyMMddHHmmss)"; New-Item -ItemType Directory $dir | Out-Null; $env:LUMRA_CONFIG = $dir
Copy-Item "$root\config.default.toml" "$dir\config.toml"
function Check($n, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $n, $more }
function Until($what, $ms = 3000) { $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt $ms) { if (& $what) { return $true }; Start-Sleep -Milliseconds 40 }; $false }
function Find-Window($title) { [GD.W]::FindWindow([NullString]::Value, $title) }
function Menu { [GD.W]::IsWindowVisible([GD.W]::FindWindow('LumraWindow', 'Lumra menu')) }
# The names of the windows of this test, from the front to the back.
function Order { $v = @(); $h = [AW.W]::GetTopWindow([IntPtr]::Zero); while ($h -ne [IntPtr]::Zero) { foreach ($k in $script:all.Keys) { if ($script:all[$k] -eq $h -and -not [AW.W]::IsIconic($h)) { $v += $k } }; $h = [AW.W]::GetWindow($h, 2) }; $v -join '' }
function Icons { Remove-Item "$dir\dock.txt" -ErrorAction SilentlyContinue; & $exe dock-list; [void](Until { (Test-Path "$dir\dock.txt") -and (Get-Item "$dir\dock.txt").Length }); Start-Sleep -Milliseconds 30
    Get-Content "$dir\dock.txt" | ForEach-Object { $m = [regex]::Match($_, '^(.+?) \| (.+?) \| .*x=(-?\d+) y=(-?\d+).*windows=(\d+)$'); if ($m.Success) { [pscustomobject]@{ Id = $m.Groups[2].Value; X = [int]$m.Groups[3].Value; Y = [int]$m.Groups[4].Value; N = [int]$m.Groups[5].Value } } } }
function Place { $k = Icons | Where-Object Id -eq $script:id; if (-not $k) { throw 'the icon of the windows of this test is gone' }; $k.X, $k.Y }
function Click { foreach ($i in 1, 2) { $p = Place; [void][AW.W]::SetCursorPos($p[0], $p[1]); Start-Sleep -Milliseconds 300 }; Assert-Ours; [AW.W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40; [AW.W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero) }
function Away { [void][AW.W]::SetCursorPos(960, 300); Start-Sleep -Milliseconds 300 }
$form = 'Add-Type -AssemblyName System.Windows.Forms; $n = $args[0]; $v = foreach ($c in $n.ToCharArray()) { $f = New-Object Windows.Forms.Form; $f.Text = "window test $c"; $f.StartPosition = "Manual"; $f.SetBounds(200 + 90 * ([int]$c - 65), 150 + 60 * ([int]$c - 65), 500, 300); $f.Show(); $f }; [Windows.Forms.Application]::Run($v[0])'
Set-Content "$dir\form.ps1" $form
$was = [Windows.Forms.Cursor]::Position; $mine = @()
try {
    Start-Process $exe; Start-Sleep 5; $before = @(Icons)
    foreach ($n in 'AB', 'C') { $mine += Start-Process powershell.exe -ArgumentList "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$dir\form.ps1`" $n" -PassThru -WindowStyle Hidden } # two programs, one icon
    [void](Until { ('A', 'B', 'C' | Where-Object { (Find-Window "window test $_") -eq [IntPtr]::Zero }).Count -eq 0 } 15000); Start-Sleep 1
    $mine += Start-Process charmap.exe -PassThru; [void](Until { $mine[2].Refresh(); $mine[2].MainWindowHandle -ne [IntPtr]::Zero } 8000)
    $script:all = @{ O = $mine[2].MainWindowHandle }; foreach ($c in 'A', 'B', 'C') { $script:all[$c] = Find-Window "window test $c"; [void][AW.W]::ShowWindow($all[$c], 5) }; Start-Sleep 2 # a program that was started hidden hides its first window
    # Their icon can have any name: the one of a shortcut that starts PowerShell, too.
    $new = @(Icons | Where-Object { $k = $_; $k.N -eq 3 + ($before | Where-Object Id -eq $k.Id).N }); if ($new.Count -ne 1) { throw "$($new.Count) icons got three windows" }; if ($new[0].N -ne 3) { throw 'that app has other windows open, close them first' }; $script:id = $new[0].Id
    function Other { [void][AW.W]::ShowWindow($all.O, 6); [void][AW.W]::ShowWindow($all.O, 9); [void](Until { (Order).StartsWith('O') }); Start-Sleep -Milliseconds 500 }
    $wrong = @(); foreach ($i in 1..$Rounds) { Other; $o = Order; Click; $want = $o.Substring(1) + 'O'; if (-not (Until { (Order) -eq $want -and [GD.W]::GetForegroundWindow() -eq $all["$($want[0])"] } 2000)) { $wrong += "$o became $(Order)" }; if (Menu) { $wrong += 'the list opened' }; Away }
    Check 'one click brings all three windows, in their order' ($wrong.Count -eq 0) "wrong $($wrong.Count) of $Rounds times $($wrong -join ', ')"
    $o = Order; Click; $m = Until { Menu }; Check 'a click on the app in front shows its list' ($m -and (Order) -eq $o) (Order)
    Click; Check 'and one more closes it' ((Until { -not (Menu) }) -and (Order) -eq $o) (Order); Start-Sleep -Milliseconds 400
    Click; [void](Until { Menu }); $h = [GD.W]::FindWindow('LumraWindow', 'Lumra menu'); foreach ($k in 0x28, 0x28, 0x0D) { [void][AW.W]::PostMessage($h, 0x100, [IntPtr]$k, [IntPtr]0); Start-Sleep -Milliseconds 150 }
    Check 'the second line brings another window' (Until { (Order)[0] -ne $o[0] -and (Order)[0] -ne 'O' }) "$o became $(Order)"; Away
    [void][AW.W]::ShowWindow($all.B, 6); Start-Sleep 1; Other; Click
    Check 'a minimised window stays in the dock' ((Until { (Order) -match '^(AC|CA)O$' }) -and [AW.W]::IsIconic($all.B)) (Order); Away
    foreach ($c in 'A', 'C') { [void][AW.W]::ShowWindow($all[$c], 6) }; Start-Sleep 1; Other; Click
    Check 'one comes out when all are minimised' (Until { (Order) -match '^[ABC]O$' }) (Order); Away
    Check 'no crash happened' ([bool](Get-Process lumra -ErrorAction SilentlyContinue))
} catch { "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)"; $script:bad++ } finally {
    [void][AW.W]::SetCursorPos($was.X, $was.Y); & $exe quit; foreach ($p in $mine) { if (-not $p.HasExited) { Stop-Process $p -ErrorAction SilentlyContinue } }; Start-Sleep 2; Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
