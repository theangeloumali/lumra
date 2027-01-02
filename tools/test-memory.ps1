# Uses the app grid and the dock the way a person does and reports what stays in memory afterwards.
param([string]$Exe = "$PSScriptRoot\..\target\release\lumra.exe", [int]$Rounds = 10)
$ErrorActionPreference = 'Stop'
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace M -Name W -MemberDefinition @"
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr h, uint f);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
"@
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-memory-$(Get-Date -Format yyyyMMddHHmmss)"
New-Item -ItemType Directory $dir | Out-Null; $env:LUMRA_CONFIG = $dir
(Get-Content "$PSScriptRoot\..\config.default.toml" -Raw) -replace '(?m)^files = true', 'files = false' | Set-Content "$dir\config.toml"; $closed = @()
function Show($what) { $p.Refresh(); "{0,-28} private {1,6:n1} MB   threads {2,3}   handles {3,4}   drawing objects {4}" -f $what, ($p.PrivateMemorySize64 / 1MB), $p.Threads.Count, $p.HandleCount, [M.W]::GetGuiResources($p.Handle, 0) }
try {
    Start-Process $Exe; Start-Sleep 5
    $id = [uint32]0; [void][M.W]::GetWindowThreadProcessId([M.W]::FindWindow('LumraWindow', 'Lumra main'), [ref]$id); $p = Get-Process -Id $id
    $h = [M.W]::FindWindow('LumraWindow', 'Lumra search'); Show 'after start'
    foreach ($r in 1..$Rounds) {
        & $Exe apps; Start-Sleep -Milliseconds 900
        foreach ($i in 1..30) { [void][M.W]::PostMessage($h, 0x20A, [IntPtr]([long]-120 -shl 16), [IntPtr]0); Start-Sleep -Milliseconds 50 }
        Start-Sleep -Milliseconds 700; if ($r -eq 1) { Show 'grid open, scrolled to end' }
        & $Exe apps; Start-Sleep -Milliseconds 1200; Show "closed again, round $r"; $closed += $p.PrivateMemorySize64 / 1MB
    }
    foreach ($i in 1..12) { & $Exe dock-hover ($i % 6 + 1); Start-Sleep -Milliseconds 120 }; & $Exe dock-hover -1; Start-Sleep -Milliseconds 500; Show 'after using the dock'
    $more = $closed[-1] - $closed[1]; $kept = $more -gt 15; '{0}  opening it again and again keeps no more memory ({1:n1} MB more after {2} rounds)' -f $(if ($kept) { 'FAIL' } else { 'PASS' }), $more, $Rounds
} finally { & $Exe quit; Start-Sleep 2; Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
exit [int]$kept
