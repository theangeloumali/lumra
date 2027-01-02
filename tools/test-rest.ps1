param([string]$Exe = "$PSScriptRoot\..\target\release\lumra.exe", [int]$Least = 20, [string]$Pictures = '')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Real-Pixels
$cfg = Join-Path ([IO.Path]::GetTempPath()) "lumra-rest-$(Get-Date -Format yyyyMMddHHmmss)"; New-Item -ItemType Directory $cfg | Out-Null
(Get-Content "$PSScriptRoot\..\config.default.toml" -Raw).Replace('theme = "auto"', 'theme = "dark"') | Set-Content "$cfg\config.toml"
$env:LUMRA_CONFIG = $cfg
$script:bad = 0
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1}  {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Rest($ms) { $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.ElapsedMilliseconds -lt $ms) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 15 } }
function Memory { [math]::Round((Get-Process lumra | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB, 1) }
function Dock { [GD.W]::IsWindowVisible([GD.W]::FindWindow('LumraWindow', 'Lumra dock')) }
function Open($color, $x, $y, $w, $h) { $f = New-Object Windows.Forms.Form -Property @{ FormBorderStyle = 'None'; StartPosition = 'Manual'; ShowInTaskbar = $false; AutoScaleMode = 'None'; BackColor = $color }; $f.SetBounds($x, $y, $w, $h); $f.Show(); $f.SetBounds($x, $y, $w, $h); $f }
$wide = Screen-Width; $high = Screen-Height; $mid = [int]($wide / 2); $glass = $high - (Scaled 66)
function Shot { $p = New-Object Drawing.Bitmap (Scaled 896), (Scaled 120); $g = [Drawing.Graphics]::FromImage($p); $g.CopyFromScreen($mid - (Scaled 448), $high - (Scaled 120), 0, 0, $p.Size); $g.Dispose(); $p }
function Far($c, $to) { [Math]::Abs($c.R - $to.R) + [Math]::Abs($c.G - $to.G) + [Math]::Abs($c.B - $to.B) }
$red = [Drawing.Color]::FromArgb(200, 40, 40); $blue = [Drawing.Color]::FromArgb(40, 60, 200)
$back = $film = $null; $was = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$was); [void][GD.W]::SetCursorPos($mid, [int]($high / 2))
try {
    $back = Open $red 0 0 $wide ($high - 2); To-Front $back.Handle @($PID)
    Start-Process $Exe; Rest 7000
    $before = Memory; $one = Shot; if ($Pictures) { $one.Save("$Pictures\before.png") }; $at = $one.GetPixel((Scaled 448), (Scaled 54))
    Check 'the dock shows the red window through its glass' ((Dock) -and $at.R -gt $at.B + 40) "$($at.R),$($at.G),$($at.B)"
    $film = Open ([Drawing.Color]::Black) 0 0 $wide $high; To-Front $film.Handle @($PID); Rest 3000
    Check 'a full-screen app sends the dock away' (-not (Dock))
    $early = Memory; Rest 12000; $during = Memory
    Check "the memory of the glass is given back after a while (at least $Least MB)" ($before - $during -ge $Least) "$before MB before, $early after 3 s, $during after 15 s"
    $back.BackColor = $blue
    $film.Close(); $film = $null; $t = [Diagnostics.Stopwatch]::StartNew(); $seen = @(); $bare = 0
    while ($t.ElapsedMilliseconds -lt 4000) {
        [Windows.Forms.Application]::DoEvents()
        if (Dock) { $ms = $t.ElapsedMilliseconds; $p = Shot; $c = $p.GetPixel((Scaled 448), (Scaled 54)); $seen += [pscustomobject]@{ Ms = $ms; C = $c }; if ($seen.Count -gt 3 -and (Far $c $blue) -lt 12) { $bare++ }; if ($Pictures) { $p.Save("$Pictures\back-{0:d5}.png" -f $ms) }; $p.Dispose() }
        Start-Sleep -Milliseconds 15
    }
    $last = $seen[-1].C; $settled = ($seen | Where-Object { (Far $_.C $last) -le 6 } | Select-Object -First 1).Ms
    Check 'the dock comes back with glass, and never without' ($seen.Count -gt 10 -and $bare -eq 0) "$($seen.Count) pictures, first after $($seen[0].Ms) ms, final look after $settled ms, $bare without glass"
    Check 'and the glass shows what is behind it now' ($last.B -gt $last.R + 40) "$($last.R),$($last.G),$($last.B)"
    $back.BackColor = $red; Rest 700; $p = Shot; $c = $p.GetPixel((Scaled 448), (Scaled 54)); $same = Far $c $at
    Check 'and looks exactly as before' ($same -le 6) "$($c.R),$($c.G),$($c.B) against $($at.R),$($at.G),$($at.B)"
    "memory afterwards: $(Memory) MB"
} finally {
    foreach ($f in $film, $back) { if ($f) { $f.Close() } }
    & $Exe quit; Start-Sleep 2; Remove-Item Env:\LUMRA_CONFIG; [void][GD.W]::SetCursorPos($was.X, $was.Y)
    if ($cfg -like '*\lumra-rest-*') { Remove-Item $cfg -Recurse -Force -ErrorAction SilentlyContinue }
}
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
