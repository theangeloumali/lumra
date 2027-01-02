# The updates on the Lumra page of the settings. A copy under test never goes online: it finds the files of GitHub in the folder
# "server" of its settings, and only writes down that it would install. Clicks are messages to our own windows. With -Daily it
# also waits for the look that comes by itself, which takes over a minute. With -Shots pictures are saved there.
param([string]$Shots = '', [ValidateSet('light', 'dark')][string]$Theme = 'dark', [switch]$Daily)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"; Real-Pixels
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"; $script:bad = 0; $cover = $null
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace UP -Name W -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);'
$now = [regex]::Match((Get-Content "$root\Cargo.toml" -Raw), '(?m)^version = "(.+?)"').Groups[1].Value
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-update-$(Get-Date -Format yyyyMMddHHmmss)"; New-Item -ItemType Directory $dir, "$dir\server" | Out-Null; $env:LUMRA_CONFIG = $dir
$config = (Get-Content "$root\config.default.toml" -Raw) -replace '(?m)^theme = "auto"', "theme = `"$Theme`""; $config | Set-Content "$dir\config.toml" -NoNewline
function Check($n, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $n, $more }
function Until($what, $ms = 3000) { $time = [Diagnostics.Stopwatch]::StartNew(); while ($time.ElapsedMilliseconds -lt $ms) { if (& $what) { return $true }; Start-Sleep -Milliseconds 50 }; $false }
function Win($t = 'Desktop Settings') { [GD.W]::FindWindow('LumraWindow', $t) }
function There($t = 'Desktop Settings') { [GD.W]::IsWindowVisible((Win $t)) }
function Look { $f = "$dir\settings.txt"; Remove-Item $f -ErrorAction SilentlyContinue; & $exe settings-list; [void](Until { (Test-Path $f) -and (Get-Item $f).Length } 1500); Start-Sleep -Milliseconds 30; @(Get-Content $f -Encoding utf8 -ErrorAction SilentlyContinue) }
function Dot { $f = "$dir\bar.txt"; Remove-Item $f -ErrorAction SilentlyContinue; & $exe bar-list; [void](Until { (Test-Path $f) -and (Get-Item $f).Length } 1500); Start-Sleep -Milliseconds 30; (@(Get-Content $f -ErrorAction SilentlyContinue) -like 'update=*')[0] }
function News { (@(Look) -like 'news=*')[0] }
function Of($name) { $l = @(Look) -like "ask $name=*"; if ($l) { $l[0].Substring($name.Length + 5) } }
function Press($h, $x, $y) { $r = New-Object GD.W+R; [void][GD.W]::GetWindowRect($h, [ref]$r); $at = [IntPtr]((($y - $r.T) -shl 16) -bor ($x - $r.L)); foreach ($m in 0x200, 0x201, 0x202) { [void][UP.W]::PostMessage($h, $m, [IntPtr]0, $at); Start-Sleep -Milliseconds 40 } }
function Click($zone) { $l = @(Look) -like "$zone |*"; if (-not $l) { throw "there is no $zone" }; $p = [int[]]($l[0] -split '\| ')[1].Split(' '); Press (Win) ([int](($p[0] + $p[2]) / 2)) ([int](($p[1] + $p[3]) / 2)) }
function Answer($which) { $p = [int[]]((Of "$($which)_at").Trim('(', ')') -split ', '); Press (Win 'lumra question') $p[0] $p[1] }
function Shot($name) { if (-not $Shots) { return }; Start-Sleep -Milliseconds 400; $r = New-Object GD.W+R; [void][GD.W]::GetWindowRect((Win), [ref]$r); $x, $y, $w, $h = ($r.L - 30), ($r.T - 30), ($r.Ri - $r.L + 60), ($r.B - $r.T + 60); Assert-Covered $x $y $w $h $cover; & "$PSScriptRoot\shot.ps1" -X $x -Y $y -W $w -H $h -Out "$Shots\update-$Theme-$name.png" }
# The files as they are on GitHub, with a version and, if wanted, a checksum that does not fit.
function Publish($v, [switch]$Damaged) {
    $s = "$dir\server"; Remove-Item "$s\*" -Recurse -Force; $f = "$s\lumra-$v"; New-Item -ItemType Directory "$f\tools" | Out-Null
    foreach ($n in 'lumra.exe', 'install.ps1', 'tools\common.ps1') { Set-Content "$f\$n" 'only for a test' }
    Compress-Archive $f "$f-x64.zip"; Remove-Item $f -Recurse
    $sum = (Get-FileHash "$f-x64.zip").Hash.ToLower(); if ($Damaged) { Add-Content "$f-x64.zip" 'x' }
    Set-Content "$s\SHA256SUMS.txt" "$('0' * 64)  lumra-signin-$v-x64.zip`n$sum  lumra-$v-x64.zip`n" -NoNewline
    Set-Content "$s\CHANGELOG.md" "# Changes`n`n## $v, 3 May 2027`n`n- **Windows on all screens:** the Dock too.`n- A sum in the search box can be copied. With Ctrl+C.`n`n## $now, before`n`n- old`n"
}
function Settings { & $exe settings 16; [void](Until { There }); Start-Sleep -Milliseconds 500 }
try {
    if ($Shots) { New-Item -ItemType Directory -Force $Shots | Out-Null; $cover = Start-Cover "$root\assets\folds-$Theme.png" 90 }
    Start-Process $exe; [void](Until { Test-Path "$dir\started.txt" } 8000); Start-Sleep 2; Settings; $l = Look
    Check 'nobody asked yet, and the daily look is off' ((News) -eq 'news=Idle' -and @($l -like 'update.check=false |*').Count -eq 1 -and -not (Test-Path "$dir\update.txt")); Shot 'idle'
    Click 'update=Check Now'; Check 'a project without a release has nothing newer' (Until { (News) -eq 'news=Newest' }) (News); Remove-Item "$dir\server" -Recurse
    Click 'update=Check Now'; Check 'without the internet it says so' (Until { (News) -like 'news=Failed("GitHub could not be reached*' }) (News); Shot 'failed'
    New-Item -ItemType Directory "$dir\server" | Out-Null; Publish $now; Click 'update=Try Again'; Check 'this is the newest' (Until { (News) -eq 'news=Newest' }) (News); Shot 'newest'
    Publish '0.0.9'; Click 'update=Check Now'; Start-Sleep -Milliseconds 300; Check 'an older one is no update' ((Until { (News) -eq 'news=Newest' }) -and (Dot) -eq 'update=None') "$(News) $(Dot)"
    Publish '99.0.0' -Damaged; Click 'update=Check Now'; Check 'a newer one is found, with its changes' (Until { (News) -like '*99.0.0*Windows on all screens*can be copied"]*' }) (News); Shot 'found'
    Check 'and the menu bar knows' ((Get-Content "$dir\update.txt" -TotalCount 1) -eq '99.0.0' -and (Until { (Dot) -eq 'update=Some("99.0.0")' })) (Dot)
    if ($Shots) { & $exe menu; Start-Sleep -Milliseconds 700; Assert-Covered 0 0 420 420 $cover; & "$PSScriptRoot\shot.ps1" -X 0 -Y 0 -W 420 -H 420 -Out "$Shots\update-$Theme-menu.png"; & $exe close; Start-Sleep -Milliseconds 400 }
    Click 'update=Update...'; Check 'the button asks first' ((Of 'open') -eq 'true' -and (Of 'title') -eq 'Update to Lumra 99.0.0?' -and -not (Test-Path "$dir\update")) (Of 'title'); Shot 'ask'
    Answer 'no'; Start-Sleep -Milliseconds 400; Check 'Cancel does nothing' ((News) -like 'news=Found*' -and -not (Test-Path "$dir\update") -and -not (Test-Path "$dir\updating.txt"))
    Click 'update=Update...'; Answer 'yes'; Check 'a damaged download is not installed' (Until { (News) -like '*damaged*' } 5000) (News)
    Check 'and nothing of it stays' (-not (Test-Path "$dir\update") -and -not (Test-Path "$dir\updating.txt") -and (There)); Shot 'damaged'
    Publish '99.0.1'; Click 'update=Try Again'; [void](Until { (News) -like '*99.0.1*' }); Click 'update=Update...'; Answer 'yes'; $seen = Until { (News) -match 'Loading\(\d+\)' } 2000; Shot 'loading'
    Check 'the download shows how far it is' $seen; Check 'then the window closes' (Until { -not (There) } 6000)
    $u = @(Get-Content "$dir\updating.txt" -ErrorAction SilentlyContinue)
    Check 'and the unpacked version would be installed' ($u[0] -eq '99.0.1' -and (Test-Path "$($u[1])\install.ps1") -and (Test-Path "$($u[1])\tools\common.ps1") -and -not (Test-Path "$dir\update\lumra.zip")) ($u -join ' | ')
    Settings; Check 'opened again it still knows' ((News) -like 'news=Found*99.0.1*'); [void][UP.W]::PostMessage((Win), 0x10, [IntPtr]0, [IntPtr]0)
    if ($Daily) {
        & $exe quit; Start-Sleep 3; Remove-Item "$dir\update.txt"; $config.Replace('check = false', 'check = true') | Set-Content "$dir\config.toml" -NoNewline
        Start-Process $exe; Start-Sleep 30; $early = Test-Path "$dir\update.txt"; Check 'switched on it asks by itself, a minute after the start' (-not $early -and (Until { Test-Path "$dir\update.txt" } 45000))
        Start-Sleep 1; $n = @(Get-Process lumra).Count; Check 'and the small program for it is gone again' ($n -eq 2) "$n run"
    }
    Check 'the desktop still runs' ([bool](Win 'Lumra bar'))
} catch { "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)"; $script:bad++ } finally {
    & $exe quit; if ($cover -and -not $cover.HasExited) { Stop-Process $cover -ErrorAction SilentlyContinue }; Start-Sleep 2; Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
