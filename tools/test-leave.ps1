# The Lumra page of the settings: the version, what is new, and uninstalling. Nothing is removed: a copy under test only writes
# down what it would do. Clicks and keys are messages to our own windows. With -Shots pictures are saved there.
param([string]$Shots = '', [ValidateSet('light', 'dark')][string]$Theme = 'dark')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"; Real-Pixels
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"; $script:bad = 0; $cover = $null
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace LV -Name W -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);'
$now = [regex]::Match((Get-Content "$root\Cargo.toml" -Raw), '(?m)^version = "(.+?)"').Groups[1].Value
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-leave-$(Get-Date -Format yyyyMMddHHmmss)"; New-Item -ItemType Directory $dir | Out-Null; $env:LUMRA_CONFIG = $dir
(Get-Content "$root\config.default.toml" -Raw) -replace '(?m)^theme = "auto"', "theme = `"$Theme`"" | Set-Content "$dir\config.toml" -NoNewline
function Check($n, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $n, $more }
function Until($what, $ms = 3000) { $time = [Diagnostics.Stopwatch]::StartNew(); while ($time.ElapsedMilliseconds -lt $ms) { if (& $what) { return $true }; Start-Sleep -Milliseconds 50 }; $false }
function Win($t = 'Desktop Settings') { [GD.W]::FindWindow('LumraWindow', $t) }
function There($t = 'Desktop Settings') { [GD.W]::IsWindowVisible((Win $t)) }
function Look { $f = "$dir\settings.txt"; Remove-Item $f -ErrorAction SilentlyContinue; & $exe settings-list; [void](Until { (Test-Path $f) -and (Get-Item $f).Length } 5000); Start-Sleep -Milliseconds 30; @(Get-Content $f -ErrorAction SilentlyContinue) }
function Of($name) { $l = @(Look) -like "ask $name=*"; if ($l) { $l[0].Substring($name.Length + 5) } }
function Press($h, $x, $y) { $r = New-Object GD.W+R; [void][GD.W]::GetWindowRect($h, [ref]$r); $at = [IntPtr]((($y - $r.T) -shl 16) -bor ($x - $r.L)); foreach ($m in 0x200, 0x201, 0x202) { [void][LV.W]::PostMessage($h, $m, [IntPtr]0, $at); Start-Sleep -Milliseconds 50 }; Start-Sleep -Milliseconds 300 }
function Click($zone) { $l = @(Look) -like "$zone |*"; if (-not $l) { throw "there is no $zone" }; $p = [int[]]($l[0] -split '\| ')[1].Split(' '); Press (Win) ([int](($p[0] + $p[2]) / 2)) ([int](($p[1] + $p[3]) / 2)) }
function Answer($which) { $p = [int[]]((Of "$($which)_at").Trim('(', ')') -split ', '); Press (Win 'lumra question') $p[0] $p[1] }
function Key($k) { [void][LV.W]::PostMessage((Win 'lumra question'), 0x100, [IntPtr]$k, [IntPtr]0); Start-Sleep -Milliseconds 300 }
function Would { if (Test-Path "$dir\uninstall.txt") { Get-Content "$dir\uninstall.txt" -Raw; Remove-Item "$dir\uninstall.txt" } else { 'nothing' } }
function Shot($name) { if (-not $Shots) { return }; Start-Sleep -Milliseconds 400; $r = New-Object GD.W+R; [void][GD.W]::GetWindowRect((Win), [ref]$r); $x, $y, $w, $h = ($r.L - 30), ($r.T - 30), ($r.Ri - $r.L + 60), ($r.B - $r.T + 60); Assert-Covered $x $y $w $h $cover; & "$PSScriptRoot\shot.ps1" -X $x -Y $y -W $w -H $h -Out "$Shots\leave-$Theme-$name.png" | Out-Null }
try {
    if ($Shots) { New-Item -ItemType Directory -Force $Shots | Out-Null; $cover = Start-Cover "$root\assets\folds-$Theme.png" 60 }
    Start-Process $exe; [void](Until { Test-Path "$dir\started.txt" } 8000); Start-Sleep 2; & $exe settings 16; [void](Until { There }); Start-Sleep -Milliseconds 500; $l = Look
    Check 'the page tells the version' ($l[0] -like 'page=Lumra*' -and @($l -like "about=$now |*").Count -eq 1) $l[0]
    Check 'without the uninstaller on this PC there is no button for it' (@($l -like 'leave=*').Count -eq 0); Shot 'without'
    New-Item -ItemType Directory "$dir\uninstall" | Out-Null; Copy-Item "$root\uninstall.ps1" "$dir\uninstall"; Click 'page=Dock'; Click 'page=Lumra'
    Check 'with it there are two' (@(@(Look) -like 'leave=*').Count -eq 2); Shot 'page'
    Click 'leave=keep'; Check 'uninstalling asks first' ((Of 'open') -eq 'true' -and (Of 'title') -eq 'Uninstall Lumra?' -and (Would) -eq 'nothing') (Of 'title'); Shot 'keep'
    Check 'and Cancel is chosen at first' ((Of 'focus') -eq 'Some(0)') (Of 'focus')
    Key 0x0D; Check 'so Enter does nothing' ((Of 'open') -eq 'false' -and (Would) -eq 'nothing' -and (There))
    Click 'leave=keep'; Key 0x1B; Check 'nor does Escape' ((Of 'open') -eq 'false' -and (Would) -eq 'nothing')
    Click 'leave=all'; $t = Of 'title'; Shot 'all'; Answer 'no'; Check 'deleting everything asks its own question, and Cancel works' ($t -like '*delete your settings*' -and (Would) -eq 'nothing') $t
    Click "about=$now"; $ok = Until { There 'Welcome to Lumra' }; Check 'its other button shows what is new' $ok; [void][LV.W]::PostMessage((Win 'Welcome to Lumra'), 0x10, [IntPtr]0, [IntPtr]0); [void](Until { -not (There 'Welcome to Lumra') })
    Click 'leave=keep'; Answer 'yes'; $w = Would; Check 'Uninstall starts it and keeps the settings' ($w -eq '-Window') $w; Check 'and closes the window' (Until { -not (There) })
    & $exe settings 16; [void](Until { There }); Start-Sleep -Milliseconds 500; Click 'leave=all'; Answer 'yes'; $w = Would; Check 'Delete All starts it with -All' ($w -eq '-Window -All') $w
    Check 'nothing was really removed' ((Test-Path $exe) -and (Test-Path "$dir\config.toml") -and (Get-Process lumra -ErrorAction SilentlyContinue))
} catch { "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)"; $script:bad++ } finally {
    & $exe quit; if ($cover -and -not $cover.HasExited) { Stop-Process $cover -ErrorAction SilentlyContinue }; Start-Sleep 2; Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
