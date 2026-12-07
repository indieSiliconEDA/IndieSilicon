; Extra steps for the IndieSilicon NSIS installer (Tauri `installerHooks`).
;
; Install (per user, no administrator): offer to add the `indie` command to the user's PATH.
;   Only HKCU is written, by indie-path.ps1 (PowerShell, so there is no length limit; NSIS strings are
;   cut at about 1000 characters). The old PATH is saved first to HKCU\Software\IndieSilicon\PathBackup.
; Uninstall: remove exactly the entry the installer added, then ask, one question each and
;   "No" by default, before removing the downloaded tools, the engine WSL distros (only the
;   ones this app created, named indie-engine-*) and the engine Docker images. Projects are
;   never deleted. A silent uninstall (/S) answers No to every question.
;
; Not exercised on the development machine (no installer was run): see docs/status/9E-installers.md.

; Evaluated here, while this file is being included (inside a macro __FILEDIR__ would be the generated installer folder).
!define INDIE_HOOKS_DIR "${__FILEDIR__}"

!macro NSIS_HOOK_POSTINSTALL
  ; The helper stays in the install folder so the uninstaller can use it too.
  File "/oname=$INSTDIR\indie-path.ps1" "${INDIE_HOOKS_DIR}\indie-path.ps1"
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Add the indie command-line tool to your PATH, so you can run it from any terminal?$\r$\n$\r$\nOnly your own user account is changed, and your old PATH is saved first. Uninstalling removes the entry again." /SD IDNO IDNO indie_path_done
  Push $0
  Push $1
  nsExec::ExecToStack 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\indie-path.ps1" add "$INSTDIR"'
  Pop $0
  Pop $1
  StrCpy $1 $1 5
  ${If} $0 = 0
    ${If} $1 == "added"
      WriteRegDWORD HKCU "Software\IndieSilicon" "PathAdded" 1
      System::Call 'user32::SendMessageTimeoutW(i 0xffff, i 0x1A, i 0, w "Environment", i 2, i 5000, *i .r0)'
    ${EndIf}
  ${Else}
    MessageBox MB_OK|MB_ICONINFORMATION "Your PATH could not be changed automatically, so it was left alone.$\r$\n$\r$\nTo use indie from a terminal, add this folder to PATH yourself:$\r$\n$INSTDIR"
  ${EndIf}
  Pop $1
  Pop $0
  indie_path_done:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Push $0
  Push $1
  ReadRegDWORD $0 HKCU "Software\IndieSilicon" "PathAdded"
  ${If} $0 = 1
    IfFileExists "$INSTDIR\indie-path.ps1" 0 indie_path_cleanup_done
    nsExec::ExecToStack 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\indie-path.ps1" remove "$INSTDIR"'
    Pop $0
    Pop $1
    ${If} $0 = 0
      DeleteRegValue HKCU "Software\IndieSilicon" "PathAdded"
      System::Call 'user32::SendMessageTimeoutW(i 0xffff, i 0x1A, i 0, w "Environment", i 2, i 5000, *i .r0)'
    ${EndIf}
    indie_path_cleanup_done:
  ${EndIf}

  IfFileExists "$INSTDIR\indie.exe" 0 indie_cleanup_done
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also remove the tools IndieSilicon downloaded (the OSS CAD Suite, about 2 GB)?$\r$\n$\r$\nYour projects are never deleted." /SD IDNO IDNO indie_skip_tools
  nsExec::ExecToLog '"$INSTDIR\indie.exe" engine uninstall-data --tools --yes'
  Pop $0
  indie_skip_tools:
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also remove the IndieSilicon engine from WSL (the distros named indie-engine-*)?$\r$\n$\r$\nYour other WSL distros are not touched, and neither are your projects." /SD IDNO IDNO indie_skip_wsl
  nsExec::ExecToLog '"$INSTDIR\indie.exe" engine uninstall-data --wsl --yes'
  Pop $0
  indie_skip_wsl:
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also remove the IndieSilicon engine image from Docker?$\r$\n$\r$\nOther Docker images and volumes are not touched, and neither are your projects." /SD IDNO IDNO indie_skip_docker
  nsExec::ExecToLog '"$INSTDIR\indie.exe" engine uninstall-data --docker --yes'
  Pop $0
  indie_skip_docker:
  indie_cleanup_done:
  Pop $1
  Pop $0
!macroend
