# Runs a full install, uninstall and install, and writes the settings after each step so they can be compared.
# With -Own it uninstalls with the copy that the installer left on this PC.
param([Parameter(Mandatory)][string]$Out, [switch]$Own)
$root = Split-Path $PSScriptRoot
& "$PSScriptRoot\status.ps1" > "$Out\1-before.txt"
& "$root\install.ps1"; Start-Sleep 5; & "$PSScriptRoot\status.ps1" > "$Out\2-installed.txt"
"running after install: $(@(Get-Process lumra -ErrorAction SilentlyContinue).Count)" >> "$Out\2-installed.txt"
& $(if ($Own) { Join-Path $env:USERPROFILE '.config\lumra\uninstall\uninstall.ps1' } else { "$root\uninstall.ps1" }); Start-Sleep 2; & "$PSScriptRoot\status.ps1" > "$Out\3-removed.txt"
"running after uninstall: $(@(Get-Process lumra -ErrorAction SilentlyContinue).Count)" > "$Out\3-extra.txt"
Get-ChildItem (Join-Path $env:USERPROFILE '.config\lumra') | ForEach-Object Name >> "$Out\3-extra.txt"
'cycle finished'
