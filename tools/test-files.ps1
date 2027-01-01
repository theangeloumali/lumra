# Tries Files with files of its own in a test folder. The copy under test may only change files in that folder, everything
# else it only writes down. Clicks are messages to our own windows. Keys with Ctrl are real ones, and only pressed while our
# window is in front. One small file goes through the Recycle Bin and comes back. With -Shots pictures are saved there.
param([string]$Shots = '', [string]$Theme = 'light')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\guard.ps1"
$root = Split-Path $PSScriptRoot; $exe = "$root\target\release\lumra.exe"
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace FT -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, UIntPtr e);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
public struct R { public int L, T, R2, B; }
"@
Real-Pixels
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-files-$(Get-Date -Format yyyyMMddHHmmss)"
$files = "$dir\files"; $outside = "$dir\outside"
New-Item -ItemType Directory $dir, $files, $outside, "$files\Sub", "$files\Sub\Deep" | Out-Null
foreach ($n in 'a2.txt', 'a10.txt', 'b.txt', 'Sub\inner.txt', 'Sub\Deep\find me.txt') { Set-Content "$files\$n" $n }
Set-Content "$outside\stay.txt" 'stay'
Add-Type -AssemblyName System.Drawing
$bmp = [Drawing.Bitmap]::new(300, 200); $gr = [Drawing.Graphics]::FromImage($bmp); $gr.Clear([Drawing.Color]::SeaGreen); $gr.Dispose(); $bmp.Save("$files\picture.png"); $bmp.Dispose()
(Get-Content "$root\config.default.toml" -Raw).Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('theme = "auto"', "theme = `"$Theme`"").Replace('[files]', "[files]`nonly = `"$files`"") | Set-Content "$dir\config.toml" -NoNewline
$env:LUMRA_CONFIG = $dir
$bad = 0
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Told($cmd, $file) { Remove-Item "$dir\$file" -ErrorAction SilentlyContinue; & $exe $cmd; for ($i = 0; $i -lt 40 -and -not (Test-Path "$dir\$file"); $i++) { Start-Sleep -Milliseconds 25 }; Start-Sleep -Milliseconds 25; @(Get-Content "$dir\$file" -ErrorAction SilentlyContinue) }
function List { Told 'files-list' 'files-list.txt' }
function Names { @(@(List) -match '^Item\(' -replace '^Item\(\d+\) \S+ (.*) \| .*$', '$1') }
function Win($t = 'files') { [GD.W]::FindWindow('LumraWindow', $t) }
# Waits until something is true, at most two seconds.
function Until([scriptblock]$s) { for ($i = 0; $i -lt 20; $i++) { if (& $s) { return $true }; Start-Sleep -Milliseconds 100 }; [bool](& $s) }
function Spot($like) { $l = @(@(List) -match $like)[0]; if (-not $l) { throw "nothing like $like is shown" }; $r = ($l -split '\| ')[1].Split(' '); , @([int](([int]$r[0] + [int]$r[2]) / 2), [int](([int]$r[1] + [int]$r[3]) / 2)) }
# The picture of a file, not the free place around it.
function File($name) { $l = @(@(List) -match "^Item\(\d+\) \S+ $([regex]::Escape($name)) \|")[0]; if (-not $l) { throw "$name is not shown" }; $r = ($l -split '\| ')[1].Split(' '); $icons = $script:view -eq 'icons'; , @($(if ($icons) { [int](([int]$r[0] + [int]$r[2]) / 2) } else { [int]$r[0] + 60 }), $(if ($icons) { [int]$r[1] + 50 } else { [int](([int]$r[1] + [int]$r[3]) / 2) })) }
function Send($m, $p, $held = 0, $h = [GD.W]::FindWindow('LumraWindow', $script:title)) { $r = New-Object FT.W+R; [void][FT.W]::GetWindowRect($h, [ref]$r); [void][FT.W]::PostMessage($h, $m, [IntPtr]$held, [IntPtr]((($p[1] - $r.T) -shl 16) -bor (($p[0] - $r.L) -band 0xffff))); Start-Sleep -Milliseconds 50 }
function Click($p) { $h = [GD.W]::FindWindow('LumraWindow', $script:title); foreach ($m in 0x200, 0x201, 0x202) { Send $m $p 0 $h }; Start-Sleep -Milliseconds 100 }
function Double($p) { foreach ($m in 0x201, 0x202, 0x203, 0x202) { Send $m $p }; Start-Sleep -Milliseconds 200 }
function Key($k) { [void][FT.W]::PostMessage([GD.W]::FindWindow('LumraWindow', $script:title), 0x100, [IntPtr]$k, [IntPtr]0); Start-Sleep -Milliseconds 120 }
function Type-Text($t) { foreach ($c in $t.ToCharArray()) { [void][FT.W]::PostMessage([GD.W]::FindWindow('LumraWindow', $script:title), 0x102, [IntPtr][int]$c, [IntPtr]0) }; Start-Sleep -Milliseconds 150 }
function To-Front {
    $h = [GD.W]::FindWindow('LumraWindow', $script:title); if ([GD.W]::GetForegroundWindow() -eq $h) { return }
    $r = New-Object FT.W+R; [void][FT.W]::GetWindowRect($h, [ref]$r); $was = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$was)
    [void][FT.W]::SetCursorPos($r.L + (Scaled 150), $r.T + (Scaled 18)); Start-Sleep -Milliseconds 100; Assert-Ours
    foreach ($m in 2, 4) { [FT.W]::mouse_event($m, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60 }
    [void][FT.W]::SetCursorPos($was.X, $was.Y); Start-Sleep -Milliseconds 150
}
function Chord([byte[]]$keys) {
    To-Front; Assert-OurKeys
    foreach ($k in $keys) { [FT.W]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }
    [array]::Reverse($keys); foreach ($k in $keys) { [FT.W]::keybd_event($k, 0, 2, [UIntPtr]::Zero) }
    Start-Sleep -Milliseconds 200
}
function Menu { $m = [IntPtr]::Zero; while (($m = [FT.W]::FindWindowEx([IntPtr]::Zero, $m, 'LumraWindow', 'lumra menu')) -ne [IntPtr]::Zero) { if ([GD.W]::IsWindowVisible($m)) { return $m } } }
function Choose($n) { if (-not (Until { [bool](Menu) })) { throw 'no menu is open' }; $m = Menu; foreach ($k in @(0x28) * $n + 0x0D) { [void][FT.W]::PostMessage($m, 0x100, [IntPtr]$k, [IntPtr]0) }; Start-Sleep -Milliseconds 300 }
function Right($p) { foreach ($m in 0x204, 0x205) { Send $m $p }; Start-Sleep -Milliseconds 150 }
function Tagged { Get-Content "$dir\files-tags.txt" -Raw -ErrorAction SilentlyContinue }
function Picture($name) {
    if (-not $Shots) { return }
    New-Item -ItemType Directory -Force $Shots | Out-Null
    $r = New-Object FT.W+R; [void][FT.W]::GetWindowRect([GD.W]::FindWindow('LumraWindow', $script:title), [ref]$r); $x = $r.L - 40; $y = $r.T - 40; $w = $r.R2 - $r.L + 80; $h = $r.B - $r.T + 80
    Assert-Covered $x $y $w $h $cover; & "$PSScriptRoot\shot.ps1" -X $x -Y $y -W $w -H $h -Out "$Shots\files-$Theme-$name.png"
}
$front = [GD.W]::GetForegroundWindow(); $cover = $null; $title = 'files'; $view = 'icons'
try {
    if ($Shots) { $cover = Start-Cover "$root\assets\folds-$Theme.png" 55 }
    Start-Process $exe; Start-Sleep 3
    $t = [Diagnostics.Stopwatch]::StartNew(); & $exe files $files
    for ($i = 0; $i -lt 60 -and -not ([GD.W]::IsWindowVisible((Win))); $i++) { Start-Sleep -Milliseconds 25 }; $ms = $t.ElapsedMilliseconds
    Check 'it opens the folder' (Until { @(Names).Count -eq 5 }) "after $ms ms"
    Check 'folders first, and 2 before 10' (((Names) -join ',') -eq 'Sub,a2.txt,a10.txt,b.txt,picture.png') ((Names) -join ', ')
    Check 'the dock shows it as an app' (Until { [bool]((Told 'dock-list' 'dock.txt') -match '^Files \| .*windows=1') })
    Start-Sleep -Milliseconds 700; Picture 'icons'
    # around
    Double (File 'Sub'); $title = 'Sub'; Check 'a double-click opens a folder' (Until { ((Names) -join ',') -eq 'Deep,inner.txt' }) ((Names) -join ', ')
    Click (Spot '^Back'); $title = 'files'; Check 'back again' (Until { @(Names).Count -eq 5 })
    Click (Spot '^Mode\(List\)'); $view = 'list'; Check 'the list' ((List)[0] -match 'view=List')
    Click (Spot '^Head\(Size\)'); Check 'sorted by size' ((List)[0] -match 'sort=Size down=true'); Click (Spot '^Head\(Name\)')
    Picture 'list'
    Click (Spot '^Mode\(Columns\)'); Click (File 'Sub'); Check 'in columns, a folder opens beside' (Until { [bool]((List) -match '^Pane\(1,\d+\) inner\.txt') }) (List)[0]
    Click (Spot '^Pane\(1,\d+\) Deep'); $title = 'Sub'; Check 'and the next one beside that' ((Until { (List)[0] -match 'view=Columns.* columns=2' }) -and (Until { [bool]((List) -match '^Pane\(2,\d+\) find me\.txt') })) (List)[0]; Start-Sleep -Milliseconds 300; Picture 'columns'
    Key 0x25; $title = 'files'; Check 'the left arrow goes back a column' (Until { (List)[0] -match 'columns=1' }) (List)[0]
    Click (Spot '^Mode\(Gallery\)'); $view = 'icons'; Click (File 'b.txt'); Key 0x27; Check 'the gallery goes on with the arrow' ((List)[0] -match 'view=Gallery' -and ((List) -match 'chosen picture\.png').Count -eq 1); Start-Sleep -Milliseconds 400; Picture 'gallery'
    Click (Spot '^Mode\(List\)'); $view = 'list'; Send 0x208 (File 'Sub'); $title = 'Sub'; Check 'the middle button opens a tab' (Until { (List)[0] -match 'tab=2/2' -and ((Names) -join ',') -eq 'Deep,inner.txt' }) (List)[0]
    Chord 0x11, 0x10, 0x09; $title = 'files'; Check 'Ctrl+Shift+Tab goes to the one before' (Until { (List)[0] -match 'tab=1/2' -and @(Names).Count -eq 5 }) (List)[0]
    Click (File 'picture.png'); Chord 0x11, 0x10, 0x50; Check 'Ctrl+Shift+P shows a preview, and keeps that' ((Until { (List)[0] -match 'preview=true' }) -and (Get-Content "$dir\config.toml" -Raw) -match '(?m)^preview = true'); Start-Sleep -Milliseconds 400; Picture 'preview'; Chord 0x11, 0x10, 0x50
    Click (Spot '^TabClose\(1\)'); Check 'the cross closes a tab' (Until { (List)[0] -match 'tab=1/1' }) (List)[0]
    # it follows the folder
    Click (File 'b.txt'); Set-Content "$files\a1.txt" 'new'; Check 'a new file appears, and the choice stays' ((Until { (Names) -contains 'a1.txt' }) -and ((List) -match 'chosen b\.txt').Count -eq 1)
    # a new name
    Click (File 'b.txt'); Key 0x71; Type-Text 'renamed'; Key 0x0D; Check 'F2 changes the name and keeps the ending' (Until { Test-Path "$files\renamed.txt" })
    Start-Sleep -Milliseconds 400; Click (File 'renamed.txt'); Key 0x71; Type-Text 'a?b'; Key 0x0D; Check 'a name that Windows forbids is not taken' ((List)[0] -match 'edit=true' -and (Test-Path "$files\renamed.txt")) (List)[0]; Key 0x1B
    # copies, with a clipboard of the test
    Click (File 'renamed.txt'); Chord 0x11, 0x43; Chord 0x11, 0x56; Check 'copy and paste make a copy' (Until { Test-Path "$files\renamed copy.txt" })
    Chord 0x11, 0x5A; Check 'and undo takes it away' (Until { -not (Test-Path "$files\renamed copy.txt") }) ((Names) -join ', ')
    Chord 0x11, 0x10, 0x4E; Check 'a new folder, whose name can be written at once' ((Until { Test-Path "$files\untitled folder" }) -and (Until { (List)[0] -match 'edit=true' })); Type-Text 'Mine'; Key 0x0D; Check 'and it gets it' (Until { Test-Path "$files\Mine" })
    # the bin
    Start-Sleep -Milliseconds 400; Click (File 'a1.txt'); Key 0x2E; Check 'Delete puts a file into the Recycle Bin' (Until { -not (Test-Path "$files\a1.txt") })
    Chord 0x11, 0x5A; Check 'and undo brings it back' (Until { (Test-Path "$files\a1.txt") -and (Get-Content "$files\a1.txt") -eq 'new' }) ((Names) -join ', ')
    # search
    Click (Spot '^Find'); Type-Text 'find'; Check 'the search finds what lies deeper' (Until { ((Names) -join ',') -eq 'find me.txt' }) ((Names) -join ', '); Picture 'search'; Key 0x1B; [void](Until { @(Names).Count -gt 4 })
    # Quick Look
    Click (File 'picture.png'); Key 0x20; Check 'the space bar shows the picture' (Until { [GD.W]::IsWindowVisible((Win 'Lumra look')) }); Start-Sleep -Milliseconds 300; if ($Shots) { Picture 'look' }
    Key 0x20; Check 'and closes it' (Until { -not [GD.W]::IsWindowVisible((Win 'Lumra look')) })
    Right (File 'a2.txt'); Choose 4; Choose 1; Check 'a tag can be given' (Until { (Tagged) -match '(?m)^red\t.*a2\.txt' }) (Tagged)
    Check 'and the sidebar has it' (Until { [bool]((List) -match '^Side\(\d+\) Red') }); Right (File 'a2.txt'); [void](Until { [bool](Menu) }); Picture 'menu'; Choose 3; $title = 'a2.txt Info'
    Check 'Get Info opens a window of its own' ((Until { [GD.W]::IsWindowVisible((Win $title)) }) -and (Until { (List)[0] -match '^info size=.* bytes tags=Red' })) (List)[0]; Start-Sleep -Milliseconds 300; Picture 'info'
    Click (Spot '^Tag Blue'); Check 'where a click gives another tag' (Until { (Tagged) -match '(?m)^red,blue\t.*a2\.txt' }) (Tagged)
    Key 0x1B; $title = 'files'; Check 'and Escape closes it' (Until { (Win 'a2.txt Info') -eq [IntPtr]::Zero })
    Rename-Item "$files\a2.txt" 'elsewhere.txt'; Click (Spot '^Side\(\d+\) Blue'); $title = 'Blue'; Check 'a tag lists its files, also one that got another name' (Until { ((Names) -join ',') -eq 'elsewhere.txt' }) "$((Names) -join ', ') $(Tagged)"; Picture 'tag'
    Right (Spot '^Side\(\d+\) Blue'); Choose 1; Type-Text 'Clients'; Picture 'tag-name'; Key 0x0D; Check 'a tag can have a name of its own' ((Until { [bool]((List) -match '^Side\(\d+\) Clients') }) -and (Get-Content "$dir\config.toml" -Raw) -match '(?m)^tag_names = "blue=Clients"') (@(@(List) -match '^Side\(\d+\) (Red|Blue|Clients)') -join ', ')
    Click (Spot '^Back'); $title = 'files'; [void](Until { @(Names).Count -gt 4 })
    # another size
    $r = New-Object FT.W+R; [void][FT.W]::GetWindowRect((Win), [ref]$r); [void][FT.W]::SetWindowPos((Win), [IntPtr]::Zero, $r.L, $r.T, $r.R2 - $r.L + 150, $r.B - $r.T + 40, 0x14); Start-Sleep -Milliseconds 300
    $f = (@(@(List) -match '^Find \|')[0] -split '\| ')[1].Split(' '); $q = New-Object FT.W+R; [void][FT.W]::GetWindowRect((Win), [ref]$q); Check 'a larger window is filled' ($q.R2 -eq $r.R2 + 150 -and [math]::Abs([int]$f[2] - ($q.R2 - 17)) -lt 6) "$($f[2]) of $($q.R2)"
    # outside of the test folder nothing is done
    & $exe files $outside; $title = 'outside'; $view = 'list'; [void](Until { [GD.W]::IsWindowVisible((Win 'outside')) }); [void](Until { (Names) -contains 'stay.txt' })
    Check 'a second window, one app' ([bool]((Told 'dock-list' 'dock.txt') -match '^Files \| .*windows=2'))
    Click (File 'stay.txt'); Key 0x2E; Start-Sleep -Milliseconds 600; Check 'a copy under test only writes down what it would do elsewhere' ((Test-Path "$outside\stay.txt") -and (Get-Content "$dir\files.txt" -Raw) -match 'Bin\(.*stay')
    Click (Spot '^Close'); $title = 'files'; [void](Until { (Win 'outside') -eq [IntPtr]::Zero })
    $m = Get-CimInstance Win32_Process -Filter "Name='lumra.exe'" | Where-Object CommandLine -match ' files ' | ForEach-Object { Get-Process -Id $_.ProcessId }; "      memory of the window: private {0:n1} MB, working set {1:n1} MB" -f (($m.PrivateMemorySize64 | Measure-Object -Sum).Sum / 1MB), (($m.WorkingSet64 | Measure-Object -Sum).Sum / 1MB)
    Click (Spot '^Close'); Check 'the red button closes it' (Until { (Win) -eq [IntPtr]::Zero })
} catch { Check "stopped: $_ at line $($_.InvocationInfo.ScriptLineNumber)" $false } finally {
    foreach ($k in 0x11, 0x10) { [FT.W]::keybd_event($k, 0, 2, [UIntPtr]::Zero) }
    if (Get-Process lumra -ErrorAction SilentlyContinue) { & $exe quit; Start-Sleep 2 }
    if ($cover) { Stop-Process $cover -ErrorAction SilentlyContinue }
    if ($dir -like '*\lumra-files-*') { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
    [void][FT.W]::SetForegroundWindow($front)
}
if ($bad) { exit 1 }
'all checks passed'
