# Fills in and accepts the native "choose a folder" dialog of a running indie-app.exe, through
# Windows UI Automation. Used by ui-shots.mjs because the DevTools protocol cannot reach OS dialogs.
param(
  [Parameter(Mandatory = $true)][int]$ProcessId,
  [Parameter(Mandatory = $true)][string]$Path
)
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::RootElement
$byPid = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
$isWindow = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Window)
$both = New-Object System.Windows.Automation.AndCondition($byPid, $isWindow)

# The dialog is a top-level window of the app, or an owned child of the main window.
$dialog = $null
for ($i = 0; $i -lt 60 -and -not $dialog; $i++) {
  foreach ($scope in @([System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.TreeScope]::Descendants)) {
    $dialog = $root.FindAll($scope, $both) | Where-Object { $_.Current.ClassName -eq '#32770' } | Select-Object -First 1
    if ($dialog) { break }
  }
  if (-not $dialog) { Start-Sleep -Milliseconds 250 }
}
if (-not $dialog) { Write-Error 'folder dialog not found'; exit 2 }

# The Folder: box is not exposed to UI Automation, so type into the address bar (Ctrl+L), which
# navigates into the folder, then press the dialog's own Select Folder button (control id 1) by Win32.
Add-Type -AssemblyName System.Windows.Forms
Add-Type -Namespace Win -Name User32 -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern System.IntPtr GetDlgItem(System.IntPtr hDlg, int id);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern System.IntPtr SendMessage(System.IntPtr h, int msg, System.IntPtr w, System.IntPtr l);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool SetForegroundWindow(System.IntPtr h);
'@
$hwnd = [System.IntPtr]$dialog.Current.NativeWindowHandle
[Win.User32]::SetForegroundWindow($hwnd) | Out-Null
Start-Sleep -Milliseconds 400
[System.Windows.Forms.SendKeys]::SendWait('^l')
Start-Sleep -Milliseconds 300
[System.Windows.Forms.SendKeys]::SendWait($Path)
Start-Sleep -Milliseconds 300
[System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
Start-Sleep -Milliseconds 800
$ok = [Win.User32]::GetDlgItem($hwnd, 1)
if ($ok -eq [System.IntPtr]::Zero) { Write-Error 'Select Folder button not found'; exit 4 }
[Win.User32]::SendMessage($ok, 0x00F5, [System.IntPtr]::Zero, [System.IntPtr]::Zero) | Out-Null # BM_CLICK
