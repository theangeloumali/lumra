# Tries the Island with a silent player of our own, two volume steps (put back at once) and a charger that is only
# pretended. Then the same for timers, or only those with -Only timer. Clicks are messages to our own window. With -Shots a picture of every state is saved there.
param([string]$Shots = '', [ValidateSet('all', 'music', 'timer')][string]$Only = 'all')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"; . "$PSScriptRoot\sound.ps1"
Add-Type -AssemblyName System.Windows.Forms
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace IL -Name W -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l); [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p); [DllImport("kernel32.dll")] public static extern bool QueryProcessCycleTime(IntPtr h, out ulong c); [StructLayout(LayoutKind.Sequential)] public struct I { public int Size; public uint At; } [DllImport("user32.dll")] public static extern bool GetLastInputInfo(ref I i); public static uint Input() { var i = new I(); i.Size = 8; GetLastInputInfo(ref i); return i.At; } public struct R { public int L, T, R2, B; }'
Real-Pixels
$wide = Screen-Width; $high = Screen-Height; $mid = [int]($wide / 2); $pill = Scaled 11; $battery = [bool](Get-CimInstance Win32_Battery)
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-island-$(Get-Date -Format yyyyMMddHHmmss)"
New-Item -ItemType Directory $dir | Out-Null
$default = (Get-Content "$root\config.default.toml" -Raw).Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('files = true', 'files = false').Replace('player = ""', 'player = "powershell"')
$default | Set-Content "$dir\config.toml" -NoNewline
$env:LUMRA_CONFIG = $dir; $bad = 0
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Win { [GD.W]::FindWindow('LumraWindow', 'Lumra island') }
function Look { Remove-Item "$dir\island.txt" -ErrorAction SilentlyContinue; & $exe island-list; for ($i = 0; $i -lt 400 -and -not (Test-Path "$dir\island.txt"); $i++) { Start-Sleep -Milliseconds 10 }; Start-Sleep -Milliseconds 15; $h = @{}; foreach ($l in Get-Content "$dir\island.txt" -Encoding utf8) { $k, $v = $l -split '=', 2; $h[$k] = $v }; $h.b = @(([string]$h.body).Split(' ') | ForEach-Object { [int]$_ }); $h }
function Until($what, $ms = 4000) { $w = [Diagnostics.Stopwatch]::StartNew(); do { $s = Look; if (& $what $s) { return $s }; Start-Sleep -Milliseconds 40 } while ($w.ElapsedMilliseconds -lt $ms); $s }
function Send($m, $x, $y, $w = 0) { $r = New-Object IL.W+R; [void][IL.W]::GetWindowRect((Win), [ref]$r); [void][IL.W]::PostMessage((Win), $m, [IntPtr]$w, [IntPtr]((($y - $r.T) -shl 16) -bor (($x - $r.L) -band 0xffff))) }
function Click($x, $y) { foreach ($m in 0x201, 0x202) { Send $m $x $y } }
function Snap($name) { if ($Shots) { Assert-Covered 660 0 600 260 $cover; New-Item -ItemType Directory -Force $Shots | Out-Null; & "$PSScriptRoot\shot.ps1" -X 660 -Y 0 -W 600 -H 260 -Out "$Shots\$name.png" } }
$mhz = [Microsoft.Win32.Registry]::GetValue('HKEY_LOCAL_MACHINE\HARDWARE\DESCRIPTION\System\CentralProcessor\0', '~MHz', 2500)
function Mine { [uint32[]]@(Get-Process -Name Lumra -ErrorAction SilentlyContinue | ForEach-Object Id) }
# only the process with the island: another one may just be reading icons
function Used { $id = [uint32]0; [void][IL.W]::GetWindowThreadProcessId((Win), [ref]$id); $c = [uint64]0; [void][IL.W]::QueryProcessCycleTime((Get-Process -Id $id).Handle, [ref]$c); $c / ($mhz * 1000) }
# milliseconds of processor time per second, and whether somebody used the PC meanwhile: then the dock and the bar work too
function Cost { $i = [IL.W]::Input(); $a = Used; Start-Sleep 5; $b = Used; '{0:n2} ms per second{1}' -f (($b - $a) / 5), $(if ([IL.W]::Input() -ne $i) { ' (while somebody used the PC)' }) }
$cover = $null; $player = $null
try {
    $cover = Start-Cover "$root\assets\folds-dark.png" 110
    Start-Process $exe; Start-Sleep 3
    $s = Look; Check 'a small pill waits in the middle of the menu bar' ($s.show -eq 'Idle' -and [Math]::Abs(($s.b[0] + $s.b[2]) / 2 - $mid) -le 1 -and $s.b[1] -ge 0 -and $s.b[3] -le (Scaled 29)) $s.body; Snap '1-idle'
    if ($Only -ne 'timer') {
    # the volume, really changed by one step of the wheel and back
    $v = [int]$s.volume; $first = $(if ($v -ge 4) { -120 } else { 120 }); Send 0x20A $mid $pill ($first -shl 16)
    $s = Until { param($s) $s.show -eq 'Volume' } 1500; $was = $s.volume; Send 0x20A $mid $pill (-$first -shl 16); Start-Sleep -Milliseconds 450; Snap '2-volume'; $s = Look
    Check 'it shows the volume when that changes' ($s.show -eq 'Volume' -and [int]$was -ne $v -and [int]$s.volume -eq $v) "$v, $was, then $($s.volume) again"
    & $exe island-power 64; & $exe island-power 164; Start-Sleep -Milliseconds 700; $s = Look; Snap '3-charging'; Check 'it shows the charger' ($s.show -eq 'Power')
    $s = Until { param($s) $s.show -eq 'Idle' } 9000; Check 'and gets small again' ($s.show -eq 'Idle')
    # music
    $player = Start-Process powershell.exe -ArgumentList "-NoProfile -WindowStyle Hidden -File `"$PSScriptRoot\player.ps1`" -Dir `"$dir`"" -WindowStyle Hidden -PassThru
    $s = Until { param($s) $s.show -eq 'Track' -and $s.cover -eq 'true' } 12000; Start-Sleep -Milliseconds 500; Snap '4-song'
    Check 'a new song shows its name and its cover' ($s.show -eq 'Track' -and $s.title -eq 'Glass Houses' -and $s.artist -eq 'The Quiet Ones' -and $s.cover -eq 'true') "$($s.title), $($s.artist)"
    $s = Until { param($s) $s.show -eq 'Music' -and $s.moving -eq 'false' } 5000; Snap '5-music'; Check 'then only the cover and the bars stay' ($s.show -eq 'Music')
    Start-Sleep 1; $c = Cost; $m = Get-Process -Name Lumra | Sort-Object PrivateMemorySize64 | Select-Object -Last 1
    "      processor time: {0} with the bars moving. Private memory {1:n1} MB" -f $c, ($m.PrivateMemorySize64 / 1MB)
    Click $mid $pill; $s = Until { param($s) $s.show -eq 'Player' -and $s.moving -eq 'false' } 2000; Snap '6-player'
    Check 'a click opens the player' ($s.show -eq 'Player' -and $s.b[2] - $s.b[0] -gt (Scaled 352) -and [double]$s.length -gt 180 -and [double]$s.at -gt 3) "$($s.at) of $($s.length) seconds"
    $y = $s.b[3] - (Scaled 28); Click $mid $y; $p = Until { param($s) $s.playing -eq 'false' }; $t1 = $p.at; Start-Sleep -Milliseconds 700; $t2 = (Look).at; Click $mid $y; $q = Until { param($s) $s.playing -eq 'true' }
    Check 'pause and play' ($p.playing -eq 'false' -and $t1 -eq $t2 -and $q.playing -eq 'true') "stood still at $t1"
    Click ($mid + (Scaled 66)) $y; $s = Until { param($s) $s.title -like 'A Rather*' }; Start-Sleep -Milliseconds 400; $s = Look; Snap '7-next'; Check 'the next song' ($s.title -like 'A Rather*' -and $s.show -eq 'Player' -and $s.cover -eq 'true') $s.title
    Click ($mid - (Scaled 66)) $y; $s = Until { param($s) $s.title -like 'Glass*' }; Check 'and the one before' ($s.title -like 'Glass*')
    Click ($mid - (Scaled 48)) (Scaled 32); $s = Until { param($s) $s.show -ne 'Player' } 2000; Check 'a click on the song closes the player' ($s.show -in 'Music', 'Track') $s.show
    'stop' | Set-Content "$dir\stop.txt"; $s = Until { param($s) $s.show -eq 'Idle' -and -not $s.title } 6000; Check 'without a player the small pill is back' ($s.show -eq 'Idle' -and -not $s.title)
    }
    if ($Only -ne 'music') {
    function At($s, $name) { $k = @($s.Keys | Where-Object { $_ -eq "button $name" })[0]; if (-not $k) { throw "no button $name" }; [int[]]$s[$k].Split(' ') }
    function Push($s, $name) { $p = At $s $name; Click $p[0] $p[1] }
    function Rests($show, $ms = 3000) { Until { param($s) $s.show -eq $show -and $s.moving -eq 'false' } $ms }
    & $exe island-power 64; [void](Until { param($s) $s.show -eq 'Idle' } 5000)
    Click $mid $pill; $s = Rests 'Panel'; Snap 't1-panel'; Check 'a click on the empty pill opens quick timers and the battery' ($s.show -eq 'Panel' -and $s['button Start(300)'] -and $s['button Start(600)'] -and $s['button Start(1500)'] -and (-not $battery -or $s.b[3] - $s.b[1] -eq (Scaled 104))) $s.body
    $p = At $s 'Start(300)'; Click $p[0] ($s.b[1] + (Scaled 5)); $s = Rests 'Idle'; Check 'a click beside the buttons closes it' ($s.show -eq 'Idle' -and -not $s.timer)
    Click $mid $pill; $s = Rests 'Panel'; Push $s 'Start(300)'; $s = Rests 'Clock'; Snap 't2-clock'; Check 'a button starts a timer and shows its buttons' ($s.show -eq 'Clock' -and $s.timer -eq '300' -and $s.left -match '^(5:00|4:5\d)$') $s.left
    $t0 = $s.left; Start-Sleep -Milliseconds 1300; $a = (Look).left; Push $s 'Hold'; $s = Until { param($s) $s.paused -eq 'true' }; Start-Sleep -Milliseconds 1200; $t = Look; Snap 't3-paused'
    Check 'it counts down, and stands still when paused' ($t0 -ne $a -and $s.paused -eq 'true' -and $t.left -eq $s.left) "$t0, $a, then stands at $($t.left)"
    Push $s 'Hold'; $s = Until { param($s) $s.paused -eq 'false' }; Click $mid ($s.b[1] + (Scaled 5)); $s = Rests 'Timing'; Snap 't4-small'; Check 'closed, the pill keeps the time' ($s.show -eq 'Timing' -and $s.b[3] - $s.b[1] -lt (Scaled 24)) "$($s.left), $($s.body)"
    Start-Sleep -Milliseconds 300; "      processor time: $(Cost) with a timer in the pill"
    $t = (Look).left; & $exe quit; Start-Sleep -Milliseconds 1500; Start-Process $exe; Start-Sleep 2; $s = Until { param($s) $s.show -eq 'Timing' }; Check 'the timer goes on after a restart of Lumra' ($s.timer -eq '300' -and $s.left -lt $t) "$t, then $($s.left)"
    Click $mid $pill; $s = Rests 'Clock'; Push $s 'Cancel'; $s = Rests 'Idle'; Check 'cancel ends it' ($s.show -eq 'Idle' -and -not $s.timer -and -not (Test-Path "$dir\timer.txt"))
    # the end: mutes our own sound as soon as it begins
    $ids = Mine; & $exe timer 2; $w = [Diagnostics.Stopwatch]::StartNew(); $sound = -1; while ($w.ElapsedMilliseconds -lt 5000 -and $sound -ne 1) { $sound = [SO.Session]::Of($ids, 1); if ($w.ElapsedMilliseconds -lt 1700) { Start-Sleep -Milliseconds 20 } }; $heard = $w.ElapsedMilliseconds
    $s = Until { param($s) $s.show -eq 'Ring' } 1000; Start-Sleep -Milliseconds 350; Snap 't5-over'
    Check 'the end is shown on time, and Windows plays the alarm' ($s.show -eq 'Ring' -and $heard -gt 1700 -and $heard -lt 2900 -and $s.loud -eq 'true' -and [SO.Session]::Of($ids, 1) -eq 1) "sound after $heard ms"
    Push $s 'Again'; $s = Until { param($s) $s.show -eq 'Timing' -and $s.timer -eq '2' }; $x = $s.loud; $s = Until { param($s) $s.show -eq 'Ring' } 5000; Check 'once more' ($x -eq 'false' -and $s.show -eq 'Ring'); Push $s 'Silence'; $s = Rests 'Idle'; Start-Sleep -Milliseconds 400; $sound = [SO.Session]::Of($ids, 0); Check 'and quiet' ($s.show -eq 'Idle' -and $s.loud -eq 'false' -and $sound -ne 1) "sound: $sound"
    & $exe timer 2; Start-Sleep -Milliseconds 300; & $exe quit; Start-Sleep 3; Start-Process $exe; $ids = @(); $w.Restart(); while ($w.ElapsedMilliseconds -lt 6000 -and [SO.Session]::Of($ids, 1) -ne 1) { $ids = Mine }
    $s = Until { param($s) $s.show -eq 'Ring' } 2000; Check 'one that ended while Lumra was closed is told about at the start' ($s.show -eq 'Ring' -and $s.loud -eq 'true'); Click $mid ($s.b[1] + (Scaled 8)); $s = Rests 'Idle'; Start-Sleep -Milliseconds 400; [void][SO.Session]::Of($ids, 0)
    & $exe timer 7200; $s = Rests 'Timing'; Click $mid $pill; $s = Rests 'Clock'; Snap 't6-hours'; & $exe timer 0; [void](Rests 'Idle')
    # the menu after a right-click
    $m = [GD.W]::FindWindow('LumraWindow', 'Lumra menu'); Send 0x205 $mid $pill; Start-Sleep -Milliseconds 700; $on = [GD.W]::IsWindowVisible($m); Snap 't7-menu'; & $exe close; Start-Sleep -Milliseconds 500; Check 'a right-click opens a menu' ($on -and -not [GD.W]::IsWindowVisible($m))
    # together with music
    Remove-Item "$dir\stop.txt", "$dir\playing.txt" -ErrorAction SilentlyContinue; & $exe timer 1500
    $player = Start-Process powershell.exe -ArgumentList "-NoProfile -WindowStyle Hidden -File `"$PSScriptRoot\player.ps1`" -Dir `"$dir`"" -WindowStyle Hidden -PassThru
    $s = Until { param($s) $s.show -eq 'Music' -and $s.moving -eq 'false' -and $s.cover -eq 'true' } 15000; Snap 't8-both'; Click $mid $pill; $s = Rests 'Player'; Snap 't9-both-open'
    Check 'with music, the player has the timer below it' ($s.show -eq 'Player' -and $s['button Hold'] -and $s['button Song(Toggle)'] -and $s.timer -eq '1500') $s.body
    Push $s 'Cancel'; $s = Until { param($s) -not $s.timer }; Check 'and it can be cancelled there' (-not $s.timer -and $s.playing -eq 'true')
    'stop' | Set-Content "$dir\stop.txt"; $s = Until { param($s) $s.show -eq 'Idle' -and -not $s.title } 6000
    }
    # a full screen, as a game has it
    $f = New-Object Windows.Forms.Form; $f.FormBorderStyle = 'None'; $f.AutoScaleMode = 'None'; $f.BackColor = 'Black'; $f.StartPosition = 'Manual'; $f.TopMost = $true; $f.SetBounds(0, 0, $wide, $high); $f.Show(); $f.Activate(); $ids = Mine; & $exe timer 3; $sound = $false
    $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt 4500 -and [GD.W]::IsWindowVisible((Win))) { [Windows.Forms.Application]::DoEvents(); if ([SO.Session]::Of($ids, 1) -eq 1) { $sound = $true }; Start-Sleep -Milliseconds 15 }; $gone = -not [GD.W]::IsWindowVisible((Win))
    while ($w.ElapsedMilliseconds -lt 6000 -and -not $sound) { [Windows.Forms.Application]::DoEvents(); $sound = [SO.Session]::Of($ids, 1) -eq 1 }; $hidden = -not [GD.W]::IsWindowVisible((Win)); $s = Look; $f.Close()
    Check 'a timer behind a full screen rings, but does not show' ($sound -and $hidden -and $s.show -eq 'Ring' -and $s.loud -eq 'true')
    $w.Restart(); while ($w.ElapsedMilliseconds -lt 4500 -and -not [GD.W]::IsWindowVisible((Win))) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 30 }; Check 'it hides for a full screen and comes back' ($gone -and [GD.W]::IsWindowVisible((Win)))
    $s = Look; Check 'and then shows that the timer is over' ($s.show -eq 'Ring'); & $exe timer 0; Start-Sleep -Milliseconds 400; [void][SO.Session]::Of($ids, 0)
    $default.Replace('idle = true ', 'idle = false ') | Set-Content "$dir\config.toml" -NoNewline; $s = Until { param($s) $s.show -eq 'Gone' } 5000; $e = $s.show; $s = Until { param($s) $s.moving -eq 'false' }; Check 'the empty pill can be switched off' ($e -eq 'Gone' -and $s.b[3] - $s.b[1] -le 1) $s.body
    $default.Replace("[island]`r`nenabled = true", "[island]`r`nenabled = false").Replace("[island]`nenabled = true", "[island]`nenabled = false") | Set-Content "$dir\config.toml" -NoNewline; $s = Until { param($s) $s.on -eq 'false' } 5000; Check 'and so can all of it' ($s.on -eq 'false' -and -not [GD.W]::IsWindowVisible((Win)))
} catch { Check "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)" $false } finally {
    'stop' | Set-Content "$dir\stop.txt"
    & $exe quit; Start-Sleep 2; if ($cover) { Stop-Process $cover -ErrorAction SilentlyContinue }
    if ($player -and -not $player.HasExited) { Stop-Process $player -ErrorAction SilentlyContinue }
}
if ($bad) { exit 1 }
'all checks passed'
