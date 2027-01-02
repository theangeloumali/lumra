# Does the dock's glass follow what is behind it? Plain coloured windows appear behind the dock, one after the other.
# Windows sometimes goes on showing the old picture until the glass is raised, see Dock::raise.
param([int]$Times = 12)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
$cfg = Join-Path ([IO.Path]::GetTempPath()) "lumra-glass-$(Get-Date -Format yyyyMMddHHmmss)"
New-Item -ItemType Directory $cfg | Out-Null
(Get-Content "$root\config.default.toml" -Raw).Replace('theme = "auto"', 'theme = "light"') | Set-Content "$cfg\config.toml"
$env:LUMRA_CONFIG = $cfg
Real-Pixels
$wide = Screen-Width; $high = Screen-Height; $mid = [int]($wide / 2)
function Dot($x, $y) { $p = New-Object Drawing.Bitmap 1, 1; $g = [Drawing.Graphics]::FromImage($p); $g.CopyFromScreen($x, $y, 0, 0, $p.Size); $c = $p.GetPixel(0, 0); $g.Dispose(); $p.Dispose(); $c }
function Wait-Ms($t) { $sw = [Diagnostics.Stopwatch]::StartNew(); while ($sw.ElapsedMilliseconds -lt $t) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 15 } }
$colours = [Drawing.Color]::FromArgb(130, 60, 40), [Drawing.Color]::FromArgb(40, 60, 130)
function Follows($r, $b, $k) { ($r - $b) * $(if ($k) { -1 } else { 1 }) -ge 40 }
function Between-Icons { & $exe dock-list; Start-Sleep 1; $x = @(Get-Content "$cfg\dock.txt" | ForEach-Object { if ($_ -match '\| x=(-?\d+) y=(-?\d+)') { , @([int]$Matches[1], [int]$Matches[2]) } }); $n = 1..($x.Count - 1) | Sort-Object { [Math]::Abs(($x[$_][0] + $x[$_ - 1][0]) / 2 - $mid) } | Select-Object -First 1; [int](($x[$n][0] + $x[$n - 1][0]) / 2); $x[$n][1] }
$good = 0; $hidden = 0; $seen = @(@(), @()); $bad = @()
try {
    Start-Process $exe; Start-Sleep 4; $spot, $glass = Between-Icons
    $last = $null
    foreach ($i in 1..$Times) {
        $k = $i % 2; $f = New-Object Windows.Forms.Form
        $f.FormBorderStyle = 'None'; $f.StartPosition = 'Manual'; $f.ShowInTaskbar = $false; $f.AutoScaleMode = 'None'; $f.BackColor = $colours[$k]
        $f.SetBounds($mid - (Scaled 448), $high - (Scaled 160), (Scaled 896), (Scaled 157)); $f.Show()
        foreach ($top in -1, -2) { [void][GD.W]::SetWindowPos($f.Handle, [IntPtr]$top, 0, 0, 0, 0, 0x13) }
        Wait-Ms 600
        $s = Dot ($mid - (Scaled 432)) ($high - (Scaled 152))
        if ([Math]::Abs($s.R - $colours[$k].R) + [Math]::Abs($s.B - $colours[$k].B) -gt 6) { $hidden++ }
        else { $c = Dot $spot $glass; $seen[$k] += , @($c.R, $c.G, $c.B) }
        if ($i -lt $Times) { $f.Close(); $f.Dispose(); Wait-Ms 120 } else { $last = $f }
    }
    # The last window stays and changes its colour. Windows tells nobody about that.
    $live = 0
    foreach ($i in 1..6) { $k = $i % 2; $last.BackColor = $colours[$k]; Wait-Ms 500; $c = Dot $spot $glass; if (Follows $c.R $c.B $k) { $live++ } }
    $last.Close(); $last.Dispose()
} finally { & $exe quit; Start-Sleep 1 }
foreach ($k in 0, 1) { foreach ($c in $seen[$k]) { if (-not (Follows $c[0] $c[2] $k)) { $bad += "$c over $($colours[$k].Name)" } else { $good++ } } }
$ok = $good -ge $Times * 0.7 -and -not $bad
"$(if ($ok) { 'PASS' } else { 'FAIL' })  the glass follows new windows behind it  $good of $($Times - $hidden) right, $hidden covered by another window $(($bad | Group-Object | ForEach-Object { "$($_.Count) times $($_.Name)" }) -join '; ')"
"$(if ($live -eq 6) { 'PASS' } else { 'FAIL' })  and changes inside a window  $live of 6 right"
if (-not $ok -or $live -lt 6) { exit 1 }
