# Adds or removes one folder in the CURRENT USER's PATH (HKCU\Environment), for the IndieSilicon installer.
#   indie-path.ps1 add|remove <folder>
# Why PowerShell and not NSIS strings: NSIS cuts strings at about 1000 characters, and a cut PATH breaks the user's
# setup. Here the value is read raw (no %VAR% expansion), changed as text, and written back as REG_EXPAND_SZ, so
# entries such as %USERPROFILE%\bin keep working. Nothing else in the PATH is reordered, merged or dropped. Before the
# first change the old PATH is saved to HKCU\Software\IndieSilicon\PathBackup. Prints: added | removed | unchanged.
# The folder must look like an absolute Windows path without quotes or semicolons, otherwise nothing is written.
# (Tests set INDIE_PATH_TEST_KEY to a throwaway registry key under HKCU; production never sets it.)
param([string]$Mode, [string]$Dir)
$ErrorActionPreference = 'Stop'
if (($Mode -ne 'add' -and $Mode -ne 'remove') -or $Dir -notmatch '^[A-Za-z]:\\[^";]+$') { Write-Output 'usage'; exit 2 }
$keyPath = if ($env:INDIE_PATH_TEST_KEY) { $env:INDIE_PATH_TEST_KEY } else { 'Environment' }
$key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($keyPath)
$cur = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
$want = $Dir.TrimEnd('\')
$segs = @($cur -split ';')
$has = $false
foreach ($s in $segs) { if ($s.TrimEnd('\') -ieq $want) { $has = $true } }
if ($Mode -eq 'add') {
    if ($has) { Write-Output 'unchanged'; exit 0 }
    if ($keyPath -eq 'Environment') {
        [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\IndieSilicon').SetValue('PathBackup', $cur)
    }
    if ($cur -eq '') { $new = $Dir } elseif ($cur.EndsWith(';')) { $new = $cur + $Dir } else { $new = $cur + ';' + $Dir }
    $key.SetValue('Path', $new, [Microsoft.Win32.RegistryValueKind]::ExpandString)
    Write-Output 'added'
} else {
    if (-not $has) { Write-Output 'unchanged'; exit 0 }
    $new = ($segs | Where-Object { $_.TrimEnd('\') -ine $want }) -join ';'
    $key.SetValue('Path', $new, [Microsoft.Win32.RegistryValueKind]::ExpandString)
    Write-Output 'removed'
}
