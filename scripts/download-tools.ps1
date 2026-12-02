<#
.SYNOPSIS
  Downloads the large tools IndieSilicon needs, resumably, with hash checks, onto the F: drive.

.DESCRIPTION
  Everything is pinned (CLAUDE.md rule 8). Downloads resume where they stopped (curl -C -),
  retry on network errors, and are verified with SHA-256 before they are kept. Re-running the
  script skips what is already complete. Nothing is written to the C: drive: the cache, pip's
  cache and this script's temp files all live under -CacheDir.

  Stages (run all by default, or pick with -Only):
    oss-cad-suite   OSS CAD Suite, Windows x64, release 2026-11-26   (610 MB)
    lsp-tools       slang-server 0.3.1 and Verible v0.0-4302 (Windows) (10 MB)
    cocotb          Python venv with cocotb 2.1.0                     (50 MB)
    engine-image    Docker base image hpretl/iic-osic-tools 2026.11   (4.2 GB, ~15 GB on disk)
    engine-build    Build engine/Dockerfile into indie-engine:local   (OFF by default; ~30 GB free,
                    unvalidated: 9B wrote the Dockerfile but never built it)

  Docker Desktop keeps its disk image on C: by default. The engine-image stage refuses to run
  until Docker's disk image is on a different drive (see -DockerDataDir below).

.PARAMETER Only
  Stage names to run, e.g. -Only oss-cad-suite,lsp-tools. Default: every stage except engine-build.

.PARAMETER CacheDir
  Where archives, extracted tools, the venv and temp files go. Default F:\IndieSilicon-downloads.

.PARAMETER DockerDataDir
  The folder you set in Docker Desktop > Settings > Resources > Advanced > "Disk image location".
  The engine stages look for docker_data.vhdx under it and stop if it is not there.
  Default F:\DockerData.

.PARAMETER LimitRate
  Optional curl rate limit so the link stays usable, e.g. 400k or 1m. Default: unlimited.

.PARAMETER List
  Print the stages and exit.

.PARAMETER DryRun
  Show what would be downloaded, and what is already present, without downloading.

.EXAMPLE
  .\scripts\download-tools.ps1 -List
  .\scripts\download-tools.ps1 -DryRun
  .\scripts\download-tools.ps1 -Only oss-cad-suite,lsp-tools,cocotb
  .\scripts\download-tools.ps1 -LimitRate 500k            # leave some bandwidth for other things
#>
[CmdletBinding(PositionalBinding = $false)]
param(
    [string[]]$Only,
    [string]$CacheDir = 'F:\IndieSilicon-downloads',
    [string]$DockerDataDir = 'F:\DockerData',
    [string]$LimitRate = '',
    [switch]$List,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'

# ---------------------------------------------------------------- pins (edit here, nowhere else)
$OssCad = @{
    Name   = 'oss-cad-suite-windows-x64-20261126.tgz'
    Url    = 'https://github.com/YosysHQ/oss-cad-suite-build/releases/download/2026-11-26/oss-cad-suite-windows-x64-20261126.tgz'
    Sha256 = '7121ec44c77fe583916f505f5ccf0c7b72e8c21a7fbb22d5bb18753727f0a30f'
    Size   = 609669239
    # An earlier download from this project lives here; it is reused when its hash matches.
    Reuse  = 'F:\Projects\IndieSilicon-worktrees\.shared\oss-cad-suite-windows-x64-20261126.tgz'
}
$LspTools = @(
    @{ Name = 'slang-server-windows-x64.zip'
       Url = 'https://github.com/hudson-trading/slang-server/releases/download/v0.3.1/slang-server-windows-x64.zip'
       Sha256 = '8ceac5165ad30f0a7bd2cf2501a8152e2dfb9deb370dc72d706daded5ab6a623'; Dir = 'slang-server' },
    @{ Name = 'verible-v0.0-4302-gc6b29d62-win64.zip'
       Url = 'https://github.com/chipsalliance/verible/releases/download/v0.0-4302-gc6b29d62/verible-v0.0-4302-gc6b29d62-win64.zip'
       Sha256 = 'b91628715c19e66571116ccea6c1aa699291d257cbcf49b6b318c29371fafded'; Dir = 'verible' }
)
$CocotbVersion = '2.1.0'
$EngineBaseImage = 'hpretl/iic-osic-tools@sha256:bc8a36ad88a3c9a8edf24cb4fa97141aaa570e1243be50b28eb90f980498e380'
$EngineTag = 'indie-engine:local'
# ------------------------------------------------------------------------------------------

$AllStages = @('oss-cad-suite', 'lsp-tools', 'cocotb', 'engine-image', 'engine-build')
$DefaultStages = @('oss-cad-suite', 'lsp-tools', 'cocotb', 'engine-image')
$RepoRoot = Split-Path -Parent $PSScriptRoot

if ($List) {
    Write-Host 'Stages (default = all except engine-build):'
    Write-Host '  oss-cad-suite   610 MB   Yosys, SBY, EQY, Icarus, Verilator, solvers (Windows x64)'
    Write-Host '  lsp-tools        10 MB   slang-server, Verible'
    Write-Host '  cocotb           50 MB   Python venv with cocotb'
    Write-Host '  engine-image    4.2 GB   Docker base image for the Linux engine (needs Docker data off C:)'
    Write-Host '  engine-build    big      docker build of engine/Dockerfile (optional, unvalidated)'
    return
}

# "-File script.ps1 -Only a,b" arrives as one string 'a,b', so split on commas ourselves.
if (-not $Only -or $Only.Count -eq 0) {
    $Stages = $DefaultStages
} else {
    $Stages = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
}
foreach ($s in $Stages) {
    if ($AllStages -notcontains $s) { throw "Unknown stage '$s'. Valid: $($AllStages -join ', ')" }
}

# Refuse to touch C: (the user's rule for this project).
$cacheRoot = [System.IO.Path]::GetPathRoot($CacheDir)
if ($cacheRoot -like 'C:*') { throw "CacheDir '$CacheDir' is on C:. Pick a folder on another drive." }

$Tmp = Join-Path $CacheDir 'tmp'
$Dl = Join-Path $CacheDir 'archives'
$ToolsDir = Join-Path $CacheDir 'tools'
$LogFile = Join-Path $CacheDir 'download.log'
if (-not $DryRun) {
    foreach ($d in @($CacheDir, $Tmp, $Dl, $ToolsDir)) {
        if (-not (Test-Path $d)) { New-Item -ItemType Directory -Force -Path $d | Out-Null }
    }
    # Keep this script's and its children's temp files off C:.
    $env:TEMP = $Tmp
    $env:TMP = $Tmp
    $env:PIP_CACHE_DIR = Join-Path $CacheDir 'pip-cache'
}

function Write-Log([string]$Message) {
    $line = '{0}  {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Message
    Write-Host $line
    if (-not $DryRun) { Add-Content -Path $LogFile -Value $line -Encoding ASCII }
}

function Get-FreeGB([string]$Path) {
    $drive = New-Object System.IO.DriveInfo([System.IO.Path]::GetPathRoot($Path))
    return [math]::Round($drive.AvailableFreeSpace / 1GB, 1)
}

function Test-Sha256([string]$File, [string]$Expected) {
    if (-not (Test-Path -LiteralPath $File)) { return $false }
    $actual = (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant()
    return ($actual -eq $Expected.ToLowerInvariant())
}

function Invoke-Native([string]$Exe, [string[]]$ArgList) {
    # Start-Process keeps PowerShell 5.1 from turning native stderr output into errors.
    $quoted = $ArgList | ForEach-Object { if ($_ -match '[\s"]') { '"' + ($_ -replace '"', '\"') + '"' } else { $_ } }
    $p = Start-Process -FilePath $Exe -ArgumentList ($quoted -join ' ') -NoNewWindow -Wait -PassThru
    return $p.ExitCode
}

function Get-Pinned([hashtable]$Item) {
    $dest = Join-Path $Dl $Item.Name
    $part = "$dest.part"
    # 1. already complete?
    if (Test-Sha256 $dest $Item.Sha256) { Write-Log "have   $($Item.Name) (hash ok)"; return $dest }
    if ($Item.Reuse -and (Test-Sha256 $Item.Reuse $Item.Sha256)) {
        Write-Log "reuse  $($Item.Reuse) (hash ok, nothing to download)"
        return $Item.Reuse
    }
    if ($DryRun) { Write-Log "would download $($Item.Url)"; return $null }

    # 2. download with resume and retries
    $needGB = if ($Item.Size) { [math]::Round($Item.Size / 1GB, 1) + 0.5 } else { 0.5 }
    $free = Get-FreeGB $Dl
    if ($free -lt $needGB) { throw "Not enough free space on $([System.IO.Path]::GetPathRoot($Dl)): $free GB free, need about $needGB GB." }
    $curlArgs = @('--location', '--fail', '--retry', '30', '--retry-delay', '5', '--retry-all-errors',
        '--connect-timeout', '30', '-C', '-', '--output', $part, $Item.Url)
    if ($LimitRate) { $curlArgs = @('--limit-rate', $LimitRate) + $curlArgs }
    $ok = $false
    for ($attempt = 1; $attempt -le 10 -and -not $ok; $attempt++) {
        Write-Log "download $($Item.Name) (attempt $attempt of 10; resumes if interrupted)"
        $code = Invoke-Native 'curl.exe' $curlArgs
        if ($code -eq 0) { $ok = $true } else { Write-Log "curl exit code $code, retrying in 15 s"; Start-Sleep -Seconds 15 }
    }
    if (-not $ok) { throw "Could not download $($Item.Url). Run the script again to resume." }

    # 3. verify, then keep
    if (-not (Test-Sha256 $part $Item.Sha256)) {
        Remove-Item -LiteralPath $part -Force
        throw "SHA-256 mismatch for $($Item.Name). The partial file was deleted; run again."
    }
    Move-Item -LiteralPath $part -Destination $dest -Force
    Write-Log "ok     $($Item.Name) (hash verified)"
    return $dest
}

function Test-DockerOffC {
    if (-not (Get-Command docker -ErrorAction SilentlyContinue)) { throw 'docker.exe not found. Install and start Docker Desktop.' }
    $found = $null
    if (Test-Path -LiteralPath $DockerDataDir) {
        $found = Get-ChildItem -LiteralPath $DockerDataDir -Recurse -Filter 'docker_data.vhdx' -ErrorAction SilentlyContinue | Select-Object -First 1
    }
    if (-not $found) {
        $onC = Join-Path $env:LOCALAPPDATA 'Docker\wsl\disk\docker_data.vhdx'
        $msg = @(
            "Docker's disk image is not under '$DockerDataDir'."
            "It is currently at: $onC (the C: drive) if that file exists."
            ''
            'Pulling now would fill C:. Move it first (one time):'
            "  1. Docker Desktop > Settings > Resources > Advanced > 'Disk image location'"
            "  2. Choose $DockerDataDir (create it first), Apply and restart."
            '  3. Run this script again.'
        ) -join [Environment]::NewLine
        throw $msg
    }
    $freeGB = Get-FreeGB $found.FullName
    Write-Log "docker disk image: $($found.FullName) ($freeGB GB free on that drive)"
    return $freeGB
}

Write-Log "stages: $($Stages -join ', ')   cache: $CacheDir   free: $(if (Test-Path $CacheDir) { Get-FreeGB $CacheDir } else { 'n/a' }) GB"
if ($DryRun) { Write-Log 'DRY RUN: nothing will be downloaded or changed.' }

foreach ($stage in $Stages) {
    Write-Log "=== $stage"
    switch ($stage) {
        'oss-cad-suite' {
            $f = Get-Pinned $OssCad
            if ($f) {
                Write-Log "next:  .\target\debug\indie.exe setup --archive `"$f`"   (installs it as the managed toolchain)"
                Write-Log "       or set INDIE_OSS_CAD_SUITE to an extracted copy (the folder that contains bin)"
            }
        }
        'lsp-tools' {
            foreach ($t in $LspTools) {
                $f = Get-Pinned $t
                if ($f -and -not $DryRun) {
                    $out = Join-Path $ToolsDir $t.Dir
                    if (-not (Test-Path $out)) {
                        Expand-Archive -LiteralPath $f -DestinationPath $out -Force
                        Write-Log "extracted to $out"
                    } else { Write-Log "have   $out (already extracted)" }
                }
            }
            Write-Log "next:  set INDIE_TOOL_PATH to the folders that contain slang-server.exe and verible-verilog-format.exe"
        }
        'cocotb' {
            $venv = Join-Path $CacheDir 'venv-cocotb'
            $py = Join-Path $venv 'Scripts\python.exe'
            if ((Test-Path $py) -and ((& $py -c "import cocotb; print(cocotb.__version__)" 2>$null) -eq $CocotbVersion)) {
                Write-Log "have   $venv (cocotb $CocotbVersion)"
            } elseif ($DryRun) {
                Write-Log "would create $venv and pip install cocotb==$CocotbVersion"
            } else {
                if (-not (Get-Command python -ErrorAction SilentlyContinue)) { throw 'python not found on PATH.' }
                if (-not (Test-Path $py)) {
                    $c = Invoke-Native 'python' @('-m', 'venv', $venv)
                    if ($c -ne 0) { throw "python -m venv failed ($c)" }
                }
                $c = Invoke-Native $py @('-m', 'pip', 'install', '--cache-dir', $env:PIP_CACHE_DIR, "cocotb==$CocotbVersion")
                if ($c -ne 0) { throw "pip install cocotb failed ($c)" }
                Write-Log "ok     cocotb $CocotbVersion in $venv"
            }
            Write-Log "next:  set INDIE_PYTHON=$py   (or [test] python in indie.toml)"
        }
        'engine-image' {
            if ($DryRun) {
                Write-Log "would docker pull $EngineBaseImage (4.2 GB; checks first that Docker's disk is off C:)"
            } else {
                [void](Test-DockerOffC)
                $ok = $false
                for ($attempt = 1; $attempt -le 10 -and -not $ok; $attempt++) {
                    Write-Log "docker pull (attempt $attempt of 10; finished layers are kept between attempts)"
                    $code = Invoke-Native 'docker' @('pull', $EngineBaseImage)
                    if ($code -eq 0) { $ok = $true } else { Write-Log "docker pull exit code $code, retrying in 30 s"; Start-Sleep -Seconds 30 }
                }
                if (-not $ok) { throw 'docker pull did not finish. Run the script again; completed layers are not downloaded twice.' }
                Write-Log 'ok     base image pulled'
            }
        }
        'engine-build' {
            if ($DryRun) {
                Write-Log "would run: docker build -t $EngineTag $RepoRoot\engine   (needs about 30 GB free on Docker's drive)"
            } else {
                $freeGB = Test-DockerOffC
                if ($freeGB -lt 40) { throw "Only $freeGB GB free where Docker's disk lives; the build needs about 30 GB plus the base image." }
                Write-Log 'WARNING: engine/Dockerfile has never been built. Expect small fixes (see docs/status/9B-engine-image.md).'
                $code = Invoke-Native 'docker' @('build', '-t', $EngineTag, (Join-Path $RepoRoot 'engine'))
                if ($code -ne 0) { throw "docker build failed ($code). See the output above and docs/status/9B-engine-image.md." }
                Write-Log "ok     built $EngineTag"
                Write-Log 'next:  engine\check-versions.sh and engine\smoke\run.sh inside the image (see the 9B status note)'
            }
        }
    }
}
Write-Log 'done.'
