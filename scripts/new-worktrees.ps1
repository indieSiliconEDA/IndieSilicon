<#
.SYNOPSIS
  Creates one git worktree per agent task and opens each in its own VS Code window.

.EXAMPLE
  .\scripts\new-worktrees.ps1 1B-toolhost 1A-agent 2A-app-shell 9A-docker-backend 9B-engine-image
  .\scripts\new-worktrees.ps1 -Wave 1            # every Wave 1 task
  .\scripts\new-worktrees.ps1 -Wave 1 -DryRun    # show what would happen

  In each window that opens: open Claude Code, pick the Sonnet model (/model), then paste
  the launch line this script prints for that task.
#>
[CmdletBinding(PositionalBinding = $false)]
param(
    [Parameter(Position = 0, ValueFromRemainingArguments = $true)] [string[]] $Tasks,
    [int] $Wave = -1,
    [switch] $NoOpen,
    [switch] $DryRun
)
$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent $PSScriptRoot
$root = Join-Path (Split-Path -Parent $repo) 'IndieSilicon-worktrees'

$waves = @{
    1 = @('1A-agent', '1B-toolhost', '1C-mcp', '2A-app-shell', '2B-lsp', '3A-cocotb', '3B-coverage',
          '3C-wave', '4A-formal', '4B-equiv', '9A-docker-backend', '9B-engine-image', '9C-setup')
    2 = @('1D-agent-tools-v2', '2C-ai-panel', '2D-terminal-settings', '2E-editor-lsp', '3D-waveform-panel',
          '3E-test-explorer', '5A-pdk', '5C-schematic', '8A-klayout-bridge', '9D-github-action')
}
if ($Wave -ge 0) {
    if (-not $waves.ContainsKey($Wave)) { throw "Wave $Wave isn't listed here; pass task IDs explicitly." }
    $Tasks = $waves[$Wave]
}
if (-not $Tasks) { throw 'Give task IDs (e.g. 1B-toolhost) or -Wave N.' }

$hasCode = [bool](Get-Command code -ErrorAction SilentlyContinue)

foreach ($id in $Tasks) {
    $prompt = Join-Path $repo "docs\agents\prompts\$id.md"
    if (-not (Test-Path $prompt)) { throw "No prompt file for '$id' ($prompt)." }

    $dir = Join-Path $root $id
    $branch = "task/$id"
    if (Test-Path $dir) {
        Write-Host "[$id] worktree already exists: $dir"
    } elseif ($DryRun) {
        Write-Host "[$id] would run: git worktree add $dir -b $branch main"
    } else {
        $exists = git -C $repo branch --list $branch
        if ($exists) { git -C $repo worktree add $dir $branch }
        else { git -C $repo worktree add $dir -b $branch main }
        if ($LASTEXITCODE -ne 0) { throw "git worktree add failed for $id" }
        # Keep downloaded tools out of git (docs/agents/README.md, "The dev machine").
        # info/exclude is shared by all worktrees of the repo (it lives in the common git dir).
        $exclude = (git -C $dir rev-parse --path-format=absolute --git-path info/exclude).Trim()
        New-Item -ItemType Directory -Force (Split-Path $exclude) | Out-Null
        if (-not (Test-Path $exclude)) { New-Item -ItemType File $exclude | Out-Null }
        if (-not (Select-String -Path $exclude -Pattern '^\.scratch/$' -Quiet)) {
            Add-Content -Path $exclude -Value '.scratch/'
        }
        Write-Host "[$id] created $dir on branch $branch"
    }

    if (-not $NoOpen -and -not $DryRun -and $hasCode) { code --new-window $dir }
}

Write-Host ''
Write-Host 'Paste this into Claude Code in each window (Sonnet model), replacing <ID>:'
Write-Host '  Read docs/agents/README.md and docs/agents/prompts/<ID>.md, then do the task. You are already in the task/<ID> worktree.'
Write-Host ''
foreach ($id in $Tasks) {
    Write-Host "  [$id] Read docs/agents/README.md and docs/agents/prompts/$id.md, then do the task. You are already in the task/$id worktree."
}
if (-not $hasCode -and -not $NoOpen) {
    Write-Host ''
    Write-Host "VS Code's 'code' command isn't on PATH: open each folder under $root yourself (File > New Window > Open Folder)."
}
