; Extra steps for the IndieSilicon NSIS installer (Tauri `installerHooks`).
;
; Before install: an earlier build in the install folder is uninstalled quietly (update mode), so
;   old and new files never mix.
; Install (per user, no administrator): offer to add the `indie` command to the user's PATH.
;   Only HKCU is written, by indie-path.ps1 (PowerShell, so there is no length limit; NSIS strings are
;   cut at about 1000 characters). The old PATH is saved first to HKCU\Software\IndieSilicon\PathBackup.
; Uninstall: remove exactly the entry the installer added, then ask, one question each and
;   "No" by default, before removing the downloaded tools, the downloaded PDKs, the engine WSL distros (only the
;   ones this app created, named indie-engine-*) and the engine Docker images. Projects are
;   never deleted. A silent uninstall (/S) answers No to every question.
;
; Not exercised on the development machine (no installer was run): see docs/status/9E-installers.md.

; Evaluated here, while this file is being included (inside a macro __FILEDIR__ would be the generated installer folder).
!define INDIE_HOOKS_DIR "${__FILEDIR__}"

!macro NSIS_HOOK_PREINSTALL
  ; An earlier build in this folder is uninstalled first, quietly and in update mode: its files go,
  ; while shortcuts, the PATH entry, downloaded tools, the engine and settings stay.
  ; The app must be closed first (the template checks only after this hook).
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  Push $0
  Push $1
  ; Where the earlier build is (registry, written quoted), else this install folder.
  ReadRegStr $0 SHCTX "${UNINSTKEY}" "InstallLocation"
  StrCpy $1 $0 1
  ${If} $1 == '"'
    StrCpy $0 $0 "" 1
    StrCpy $0 $0 -1
  ${EndIf}
  ${If} $0 == ""
    StrCpy $0 $INSTDIR
  ${EndIf}
  IfFileExists "$0\uninstall.exe" 0 indie_preinstall_done
  ExecWait '"$0\uninstall.exe" /S /UPDATE _?=$0'
  indie_preinstall_done:
  Pop $1
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; The helper stays in the install folder so the uninstaller can use it too.
  File "/oname=$INSTDIR\indie-path.ps1" "${INDIE_HOOKS_DIR}\indie-path.ps1"
  ; Already on PATH from an earlier build: do not ask again.
  Push $0
  ReadRegDWORD $0 HKCU "Software\IndieSilicon" "PathAdded"
  ${If} $0 = 1
    Pop $0
    Goto indie_path_done
  ${EndIf}
  Pop $0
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
  ; Replaced by a newer build (/UPDATE): keep the PATH entry and every download; ask nothing.
  ${If} $UpdateMode = 1
    Goto indie_cleanup_done
  ${EndIf}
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
  IfFileExists "$LOCALAPPDATA\indie\pdks\*.*" 0 indie_skip_pdks
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also remove the PDKs IndieSilicon downloaded (in $LOCALAPPDATA\indie\pdks, often several GB)?$\r$\n$\r$\nKeep them if you may install IndieSilicon again: a new install uses them without downloading. Your projects are never deleted." /SD IDNO IDNO indie_skip_pdks
  nsExec::ExecToLog '"$INSTDIR\indie.exe" engine uninstall-data --pdks --yes'
  Pop $0
  indie_skip_pdks:
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also remove the IndieSilicon engine from WSL (the distros named indie-engine-*, with any PDKs installed inside them)?$\r$\n$\r$\nYour other WSL distros are not touched, and neither are your projects." /SD IDNO IDNO indie_skip_wsl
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
