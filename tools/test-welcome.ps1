# The welcome window: after installing, after an update, and only once. Clicks are messages to our own window, and nothing is
# opened in the browser. With -Shots pictures are saved there, over a cover with our own wallpaper.
param([string]$Shots = '', [ValidateSet('auto', 'light', 'dark')][string]$Theme = 'auto')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"; Real-Pixels
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"; $script:bad = 0; $cover = $null
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -Namespace WC -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
public struct R { public int L, T, Ri, B; }
"@
$now = [regex]::Match((Get-Content "$root\Cargo.toml" -Raw), '(?m)^version = "(.+?)"').Groups[1].Value
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-welcome-$(Get-Date -Format yyyyMMddHHmmss)"; New-Item -ItemType Directory $dir | Out-Null; $env:LUMRA_CONFIG = $dir
$toml = (Get-Content "$root\config.default.toml" -Raw) -replace '(?m)^theme = "auto"', "theme = `"$Theme`""; $toml | Set-Content "$dir\config.toml" -NoNewline; $paper = "$dir\welcome.txt"
function Check($n, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $n, $more }
function Until($what, $ms = 5000) { $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt $ms) { if (& $what) { return $true }; Start-Sleep -Milliseconds 50 }; $false }
function Win { [GD.W]::FindWindow('LumraWindow', 'Welcome to Lumra') }
function There { [GD.W]::IsWindowVisible((Win)) }
function Look { $f = "$dir\welcome-list.txt"; Remove-Item $f -ErrorAction SilentlyContinue; & $exe welcome-list; [void](Until { (Test-Path $f) -and (Get-Item $f).Length } 1500); Start-Sleep -Milliseconds 30; @(Get-Content $f -ErrorAction SilentlyContinue) }
function Press($zone) { $l = Look | Where-Object { $_ -like "$zone |*" }; $p = [int[]]($l -split '\| ')[1].Split(' '); $r = New-Object WC.W+R; [void][WC.W]::GetWindowRect((Win), [ref]$r)
    $at = [IntPtr](((([int](($p[1] + $p[3]) / 2)) - $r.T) -shl 16) -bor (([int](($p[0] + $p[2]) / 2)) - $r.L)); foreach ($m in 0x200, 0x201, 0x202) { [void][WC.W]::PostMessage((Win), $m, [IntPtr]0, $at); Start-Sleep -Milliseconds 60 } }
function Begin($text) { if ($null -eq $text) { Remove-Item $paper -ErrorAction SilentlyContinue } else { [IO.File]::WriteAllText($paper, $text) }; Start-Process $exe }
function End { & $exe quit; [void](Until { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 8000) }
function Shot($name) { if (-not $Shots) { return }; Start-Sleep -Milliseconds 500; $r = New-Object WC.W+R; [void][WC.W]::GetWindowRect((Win), [ref]$r); $x, $y, $w, $h = ($r.L - 30), ($r.T - 30), ($r.Ri - $r.L + 60), ($r.B - $r.T + 60); Assert-Covered $x $y $w $h $cover
    $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($x, $y, 0, 0, $b.Size); $b.Save("$Shots\welcome-$Theme-$name.png"); $g.Dispose(); $b.Dispose() }
try {
    if ($Shots) { New-Item -ItemType Directory -Force $Shots | Out-Null; $cover = Start-Cover "$root\assets\folds-dark.png" 100 }
    Begin $null; Start-Sleep 5; Check 'another test is not disturbed by it' (-not (There)); End
    $t = [Diagnostics.Stopwatch]::StartNew(); Begin ''; $ok = Until { There } 12000; $ms = $t.ElapsedMilliseconds; $l = Look
    Check 'after installing it says welcome' ($ok -and $l[0] -like 'page=0 lines=6*') "after $ms ms, $($l[0])"
    Check 'it is in front' (Until { [GD.W]::GetForegroundWindow() -eq (Win) } 2000)
    Check 'the version is written down' ((Get-Content $paper -Raw) -eq $now) (Get-Content $paper -Raw); Shot 'hello'
    Press More; Check 'its button shows what is new' (Until { (Look)[0] -like 'page=1*' } 2000) (Look)[0]; Shot 'new'
    & $exe welcome 0; Start-Sleep -Milliseconds 700; Check 'opening it again brings no second one' ((Look)[0] -like 'page=0*' -and @(Get-CimInstance Win32_Process -Filter "Name='lumra.exe'" | Where-Object CommandLine -like '* welcome*').Count -eq 1)
    $id = (Get-CimInstance Win32_Process -Filter "Name='lumra.exe'" | Where-Object CommandLine -like '* welcome*').ProcessId; "      memory while it is open: {0:n1} MB" -f ((Get-Process -Id $id).WorkingSet64 / 1MB)
    Press Done; Check 'the blue button closes it and its process' ((Until { -not (There) }) -and (Until { -not (Get-Process -Id $id -ErrorAction SilentlyContinue) })); End
    Start-Process $exe; Start-Sleep 5; Check 'the next start does not show it again' (-not (There)); End
    Begin '0.2.2'; $ok = Until { There } 12000; Check 'after an update it tells what is new' ($ok -and (Look)[0] -like "page=1*version=$now") (Look)[0]
    [void][WC.W]::PostMessage((Win), 0x100, [IntPtr]0x1B, [IntPtr]0); Check 'Escape closes it' (Until { -not (There) }); End
    Begin '99.0.0'; Start-Sleep 5; Check 'an older version than before keeps quiet' (-not (There))
    & $exe welcome 1; [void](Until { There }); End
    # Another app is in use and keeps the keyboard: the window does not take it, but has to be seen.
    if ($cover) { Stop-Process $cover -ErrorAction SilentlyContinue }
    $cover = Start-Process (Get-Process -Id $PID).Path -ArgumentList "-NoProfile -WindowStyle Hidden -File `"$PSScriptRoot\backdrop.ps1`" -Seconds 40 -Hold" -PassThru -WindowStyle Hidden
    [void](Until { [GD.W]::IsWindowVisible([GD.W]::FindWindow([NullString]::Value, 'Lumra test backdrop')) } 15000); Start-Sleep 1; $f = [GD.W]::GetForegroundWindow()
    Begin ''; [void](Until { There } 12000); Start-Sleep -Milliseconds 700; $r = New-Object WC.W+R; [void][WC.W]::GetWindowRect((Win), [ref]$r)
    $p = New-Object GD.W+P; $p.X = ($r.L + $r.Ri) / 2; $p.Y = ($r.T + $r.B) / 2; $kept = [GD.W]::GetForegroundWindow() -eq $f
    $over = [GD.W]::GetAncestor([GD.W]::WindowFromPoint($p), 2); $whose = [uint32]0; [void][GD.W]::GetWindowThreadProcessId($over, [ref]$whose); if ($over -ne (Win)) { "      there is a window of $((Get-Process -Id $whose).ProcessName)" }
    Check 'over an app in use it lies on top' ($over -eq (Win)) $(if ($kept) { 'and that app keeps the keyboard' } else { 'and has the keyboard' })
    End; Check 'it closes with the desktop' (-not (Get-Process lumra -ErrorAction SilentlyContinue))
} catch { "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)"; $script:bad++ } finally {
    & $exe quit; if ($cover -and -not $cover.HasExited) { Stop-Process $cover -ErrorAction SilentlyContinue }; Start-Sleep 2; Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
