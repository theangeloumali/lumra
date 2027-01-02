$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
$Before = Join-Path ([IO.Path]::GetTempPath()) "lumra-before-$PID.json"
$wallpaper = 'C:\' + -join [char[]](0x43, 0x61, 0x66, 0xe9, 0x5c, 0x43c, 0x438, 0x440, 0x5c, 0x5c71, 0x5c, 0xd83c, 0xdf04) + '.png'
try {
    Save-Before ([ordered]@{ saved = 'now'; wallpaper = $wallpaper; values = @() })
    if ([IO.File]::ReadAllBytes($Before) | Where-Object { $_ -gt 127 }) { throw 'before.json depends on the code page' }
    $b = Get-Content $Before -Raw | ConvertFrom-Json
    $b.values = @([pscustomobject]@{ key = 'HKCU:\a'; name = 'b'; old = $null }, [pscustomobject]@{ key = 'HKCU:\a'; name = 'c'; old = 1 })
    Save-Before $b
    $b = Get-Content $Before -Raw | ConvertFrom-Json
    if ($b.wallpaper -cne $wallpaper) { throw "The wallpaper came back as $($b.wallpaper)" }
    if ($b.values.Count -ne 2 -or $null -ne $b.values[0].old -or $b.values[1].old -ne 1) { throw 'The values came back different' }
} finally { Remove-Item $Before -ErrorAction SilentlyContinue }
"before.json keeps every path, PowerShell $($PSVersionTable.PSVersion)"
