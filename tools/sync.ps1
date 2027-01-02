param(
    [switch]$Merge,
    [string]$From = 'https://github.com/nylla8444/lumra',
    [string]$Branch = 'main',
    [string]$Repo = (Split-Path $PSScriptRoot)
)
$ErrorActionPreference = 'Stop'
$ref = 'refs/lumra/original'

function Git { $ErrorActionPreference = 'Continue'; $out = & git.exe -C $Repo @args 2>&1 | ForEach-Object { "$_" }; $script:code = $LASTEXITCODE; $out }
function Must { $out = Git @args; if ($script:code) { throw "git $($args -join ' ') failed: $($out -join "`n")" }; $out }

$null = Must fetch --no-tags --no-write-fetch-head $From "+refs/heads/${Branch}:$ref"
$here = Must rev-parse --abbrev-ref HEAD
$null = Git merge-base --is-ancestor $ref HEAD
if (-not $script:code) { "Nothing new: $here has everything the original project has."; exit 0 }
if ($script:code -gt 1) { throw 'git could not compare the two.' }
$new = @(Must log --no-merges --reverse '--format=%h  %as  %s' "HEAD..$ref")
if (-not $new) { $new = @(Must log --reverse '--format=%h  %as  %s' "HEAD..$ref") }

"$($new.Count) new in the original project that $here does not have:"
$new | ForEach-Object { "  $_" }
''
"They change $(@(Must diff --name-only "HEAD...$ref").Count) files."

$tried = @(Git merge-tree --write-tree --name-only --no-messages HEAD $ref)
if ($script:code -gt 1) { throw "git could not try the merge: $($tried -join "`n")" }
$clash = @($tried | Select-Object -Skip 1 | Where-Object { $_ })
if ($clash) {
    "Both sides changed the same lines in $($clash.Count) of them:"
    $clash | ForEach-Object { "  $_" }
} else { 'They fit together with ours without a conflict.' }

if (-not $Merge) { ''; 'Nothing was changed. Run it again with -Merge to bring them in on a new branch.'; exit 0 }

if (Must status --porcelain --untracked-files=no) { throw 'There are changes that are not committed yet. Commit them first, then run this again.' }
$to = "sync/original-$(Must rev-parse --short $ref)"
$null = Git rev-parse --verify --quiet "refs/heads/$to"
if (-not $script:code) { throw "The branch $to is already there. Delete it or go on with it." }
$null = Must switch --no-track -c $to
$null = Git merge --no-ff -m "merge: brought in $($new.Count) changes of the original project" $ref
''
if ($script:code) {
    $open = @(Must diff --name-only --diff-filter=U)
    if (-not $open) { $null = Git merge --abort; $null = Must switch $here; $null = Must branch -D $to; throw 'The merge did not work, and everything is as it was.' }
    "On the branch $to. These files need a decision, then run git commit:"
    $open | ForEach-Object { "  $_" }
    "To give up: git merge --abort; git switch $here; git branch -D $to"
    exit 1
}
"Merged on the branch $to. Nothing was sent anywhere, and $here is as it was."
