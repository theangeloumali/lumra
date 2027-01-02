# Puts a downloaded version in the place of this one. Lumra starts it with the Update button, and it runs from a copy in the
# settings folder. The new version installs itself and changes no setting of Windows. Until it really runs the old program stays,
# and comes back when it does not.
param([Parameter(Mandatory)][string]$Folder, [Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = 'Stop'; $Window = $true
. "$PSScriptRoot\common.ps1"
$old = Join-Path $Home2 'lumra.old'; $ready = Join-Path $Home2 'started.txt'
$shell = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
function Get-Installed { @(Get-Ours | Where-Object Path -eq $Exe) }
Add-Type -Namespace Lumra -Name Main -MemberDefinition '[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string kind, string title); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint id);'
function Get-Desktop { $id = [uint32]0; [void][Lumra.Main]::GetWindowThreadProcessId([Lumra.Main]::FindWindow('LumraWindow', 'Lumra main'), [ref]$id); $id }
# True when the desktop was ready after this time, and still runs a moment later.
function Test-Runs($since) {
    for ($i = 0; $i -lt 120; $i++) {
        if ((Test-Path $ready) -and (Get-Item $ready).LastWriteTime -gt $since -and ($id = Get-Desktop)) { Start-Sleep 4; return $id -eq (Get-Desktop) }
        Start-Sleep -Milliseconds 500
    }
    $false
}
try {
    if (-not (Stop-All)) {
        explorer.exe $Exe
        throw 'Lumra is still busy, maybe with copying files. Nothing was changed. Try again when it is done.'
    }
    Copy-Item $Exe $old -Force
    $begin = Get-Date; $why = ''
    try {
        $p = Start-Process $shell "-NoProfile -ExecutionPolicy Bypass -File `"$Folder\install.ps1`" -KeepWallpaper -KeepSuggestions -KeepDelay -KeepLockScreen" -WindowStyle Hidden -PassThru
        [void]$p.Handle   # or its exit code is not kept
        if (-not $p.WaitForExit(180000)) { Stop-Process $p -Force; $why = 'The installer did not end.' }
        elseif ($p.ExitCode) { $why = 'The installer failed.' }
        elseif ((Get-Item $Exe).VersionInfo.ProductVersion -ne $Version) { $why = 'The program is not the new one.' }
        elseif (-not (Test-Runs $begin)) { $why = 'It did not start.' }
    } catch { $why = "$($_.Exception.Message)" }
    if ($why) {
        [void](Stop-All); Get-Installed | Stop-Process -Force; Start-Sleep 1
        Copy-Item $old $Exe -Force; explorer.exe $Exe
        for ($i = 0; $i -lt 40 -and -not (Get-Installed); $i++) { Start-Sleep -Milliseconds 250 }
        throw "Lumra $Version could not be installed, so the earlier version is back. $why"
    }
} catch { Say "$($_.Exception.Message)" 48 } finally {
    # When the old program could not be put back it stays there, so nothing is lost.
    if ((Test-Path $Exe) -and (Get-Installed)) { Remove-Item $old -Force -ErrorAction SilentlyContinue }
    Remove-Item (Join-Path $Home2 'update') -Recurse -Force -ErrorAction SilentlyContinue
}
