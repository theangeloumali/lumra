# The badges on dock icons, with made-up notifications for the character map only. The mouse is not used. With -Shots a
# picture of the dock is saved there: it also shows the icons of other open apps, so it is not for anybody else.
param([string]$Shots = '', [ValidateSet('bottom', 'left', 'right')][string]$Side = 'bottom')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"; Real-Pixels
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"; $script:bad = 0
if (Get-Process lumra, charmap -ErrorAction SilentlyContinue) { 'Lumra or the character map already runs'; exit 2 }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -Namespace BD -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
"@
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-badges-$(Get-Date -Format yyyyMMddHHmmss)"; New-Item -ItemType Directory $dir | Out-Null; $env:LUMRA_CONFIG = $dir
$on = (Get-Content "$root\config.default.toml" -Raw) -replace '(?m)^side = "bottom"', "side = `"$Side`""; if ($Side -ne 'bottom' -and $on -notlike "*side = `"$Side`"*") { throw 'the side is not in the settings' }; $on | Set-Content "$dir\config.toml" -NoNewline
$notes = "$dir\sample-notes.txt"; $book = "$dir\badges.txt"; Set-Content $notes ''; Set-Content $book '0' # all that is on the list counts
function Check($n, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $n, $more }
function Until($what, $ms = 4000) { $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt $ms) { if (& $what) { return $true }; Start-Sleep -Milliseconds 60 }; $false }
function Ask($of, $file) { Remove-Item "$dir\$file" -ErrorAction SilentlyContinue; & $exe $of; [void](Until { (Test-Path "$dir\$file") -and (Get-Item "$dir\$file").Length }); Start-Sleep -Milliseconds 30; @(Get-Content "$dir\$file" -Encoding utf8) }
function Icons { Ask 'dock-list' 'dock.txt' | ForEach-Object { $m = [regex]::Match($_, '^(.+?) \| (.+?) \| .*?(?:badge=(\d+) \| )?windows=(\d+)$'); if ($m.Success) { [pscustomobject]@{ Id = $m.Groups[2].Value; N = [int]('0' + $m.Groups[3].Value) } } } }
function Badge { $k = @(Icons | Where-Object Id -eq $script:id); if ($k.Count) { $k[0].N } else { -1 } }
# Notifications of this app that are `ago` minutes old.
function Notes($n, $ago = 60, $app = $script:id, $from = 1) { 0..($n - 1) | ForEach-Object { "$($from + $_)|$app|Sample|$ago|Title|Text" } }
function Write-Notes($lines) { [IO.File]::WriteAllLines($notes, [string[]]@($lines)) }
function Front($h) { [void][BD.W]::ShowWindow($h, 6); Start-Sleep -Milliseconds 300; [void][BD.W]::ShowWindow($h, 9); [void](Until { [GD.W]::GetForegroundWindow() -eq $h }) }
function Settings($text) { $text | Set-Content "$dir\config.toml" -NoNewline }
function Shot($name) { if (-not $Shots) { return }; $s = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $up = $Side -ne 'bottom'; $b = New-Object Drawing.Bitmap $(if ($up) { 190, $s.Height } else { $s.Width, 190 }); $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($(if ($Side -eq 'right') { $s.Width - 190 } else { 0 }), $(if ($up) { 0 } else { $s.Height - 190 }), 0, 0, $b.Size); $b.Save("$Shots\badges-$Side-$name.png"); $g.Dispose(); $b.Dispose() }
$app = $null; $other = $null; $cover = $null
try {
    if ($Shots) { New-Item -ItemType Directory -Force $Shots | Out-Null; $cover = Start-Cover "$root\assets\folds-dark.png" 90 }
    Start-Process $exe; Start-Sleep 4; $before = @((Icons).Id)
    $app = Start-Process charmap.exe -PassThru; [void](Until { $app.Refresh(); $app.MainWindowHandle -ne [IntPtr]::Zero } 8000)
    [void](Until { $script:id = @((Icons).Id | Where-Object { $_ -notin $before -and $_ -like '*charmap*' })[0]; $script:id } 10000); if (-not $script:id) { throw 'the character map is not in the dock' }
    $other = Start-Process powershell.exe -ArgumentList '-NoProfile -WindowStyle Hidden -Command "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form; $f.Text = ''badge test''; [Windows.Forms.Application]::Run($f)"' -PassThru -WindowStyle Hidden
    $form = [IntPtr]::Zero; [void](Until { $script:form = [GD.W]::FindWindow([NullString]::Value, 'badge test'); $script:form -ne [IntPtr]::Zero } 10000); [void][BD.W]::ShowWindow($form, 5); Start-Sleep -Milliseconds 300; Front $form
    Check 'without notifications there is no badge' ((Badge) -eq 0) (Badge)
    $t = [Diagnostics.Stopwatch]::StartNew(); Write-Notes (Notes 3); $ok = Until { (Badge) -eq 3 }; Check 'three notifications make a badge with 3' $ok "$(Badge), seen after $($t.ElapsedMilliseconds) ms"
    Write-Notes ((Notes 3) + (Notes 5 60 'sample.unknown' 50)); Start-Sleep -Milliseconds 700; Check 'those of other apps do not count' ((Badge) -eq 3) (Badge)
    Write-Notes (Notes 2 60 $script:id.ToUpper()); Check 'one that is cleared goes from the number' (Until { (Badge) -eq 2 }) (Badge)
    if ($Shots) { $k = @($before | Where-Object { $_ -notlike 'lumra:*' -and $_ -notlike '::*' }); Write-Notes ((Notes 3) + (Notes 1 60 $k[0] 200) + (Notes 12 60 $k[1] 300) + (Notes 120 60 $k[2] 400)); Start-Sleep 1; Shot 'rest'; & $exe dock-hover 3; Start-Sleep 1; Shot 'large'; & $exe dock-hover -1; Start-Sleep -Milliseconds 600; Write-Notes (Notes 2) }
    [void](Until { (Badge) -eq 2 }); Front $app.MainWindowHandle; Check 'opening the app clears it' (Until { (Badge) -eq 0 }) (Badge)
    Check 'the notifications themselves stay' (@(Get-Content $notes).Count -eq 2)
    Write-Notes (Notes 4 0); Start-Sleep 3; Check 'what comes while the app is in front has been seen' ((Badge) -eq 0) (Badge)
    Write-Notes (Notes 2); Start-Sleep -Milliseconds 600; Front $form; Start-Sleep 1; Check 'and it stays away behind another window' ((Badge) -eq 0) (Badge)
    Write-Notes ((Notes 2) + (Notes 1 0 $script:id 9)); Check 'a new one counts from 1 again' (Until { (Badge) -eq 1 }) (Badge)
    Write-Notes (Notes 2); [void](Until { (Badge) -eq 0 }); & $exe quit; [void](Until { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 6000); Start-Process $exe; Start-Sleep 5
    Check 'after a new start what was seen stays seen' ((Badge) -eq 0) (Badge)
    Write-Notes ((Notes 2) + (Notes 1 0 $script:id 9)); [void](Until { (Badge) -eq 1 })
    Settings ($on -replace '(?m)^badges = true', 'badges = false'); Check 'the switch takes it away, and its file' ((Until { (Badge) -eq 0 }) -and (Until { -not (Test-Path $book) })) (Badge)
    Write-Notes (Notes 5); Settings $on; [void](Until { Test-Path $book }); Start-Sleep 1; Check 'switched on again nothing old waits' ((Badge) -eq 0) (Badge)
    $l = [string]@(Ask 'banner-list' 'banner.txt')[0]; Check "Windows' own banners are left alone" ($l.StartsWith('on=false') -and -not (Test-Path "$dir\banners.txt")) $l
    Settings ($on -replace '(?m)^banners = false', 'banners = true'); Check 'banners can be added' (Until { ([string]@(Ask 'banner-list' 'banner.txt')[0]).StartsWith('on=true') })
    Settings $on; Check 'and taken away, the badges stay' ((Until { ([string]@(Ask 'banner-list' 'banner.txt')[0]).StartsWith('on=false') }) -and $(Write-Notes (Notes 2 0); Until { (Badge) -eq 2 })) (Badge)
    # Windows writes something down when it is asked for its list, which once made the next look come, again and again. This reads
    # the real list, and only how often.
    & $exe quit; [void](Until { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 6000); Remove-Item $notes; Settings $on; Start-Process $exe; Start-Sleep 7
    function Looks { [int][regex]::Match([string]@(Ask 'banner-list' 'banner.txt')[0], 'looks=(\d+)').Groups[1].Value }
    $a = Looks; Start-Sleep 12; $b = Looks; Check 'looking at the list does not bring the next look' ($a -ge 1 -and $b - $a -le 2) "$a, and $b after 12 s"
    & $exe quit; [void](Until { -not (Get-Process lumra -ErrorAction SilentlyContinue) } 6000); $wide = Screen-Width; $high = Screen-Height; $half = [int]($wide / 2)
    Write-Notes (Notes 3 0); Set-Content "$dir\update.txt" '99.0.0'; $env:LUMRA_SCREENS = "0,0,$half,$high,96;$half,0,$half,$high,96"; Start-Process $exe; Start-Sleep 8; $env:LUMRA_SCREEN = 2
    Check 'the dock on the second screen has the badge too' (Until { (Badge) -eq 3 } 8000) (Badge)
    Write-Notes (Notes 1 0); Check 'and follows when the number changes' (Until { (Badge) -eq 1 } 8000) (Badge)
    Check 'its menu bar knows about the newer version' (@(Ask 'bar-list' 'bar.txt') -contains 'update=Some("99.0.0")')
    Remove-Item Env:\LUMRA_SCREEN, Env:\LUMRA_SCREENS
    Check 'no crash happened' ([bool](Get-Process lumra -ErrorAction SilentlyContinue))
} catch { "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)"; $script:bad++ } finally {
    Remove-Item Env:\LUMRA_SCREEN, Env:\LUMRA_SCREENS -ErrorAction SilentlyContinue; & $exe quit; foreach ($p in $app, $other, $cover) { if ($p -and -not $p.HasExited) { Stop-Process $p -ErrorAction SilentlyContinue } }; Start-Sleep 2; Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
