; Extra steps for the IndieSilicon NSIS installer (Tauri `installerHooks`).
;
; Install (per user, no administrator): offer to add the `indie` command to the user's PATH.
;   Only HKCU is written. A PATH longer than 900 characters is left alone (NSIS strings are
;   cut at a fixed length, and a cut PATH would break the user's setup).
; Uninstall: remove exactly the entry the installer added, then ask, one question each and
;   "No" by default, before removing the downloaded tools, the engine WSL distros (only the
;   ones this app created, named indie-engine-*) and the engine Docker images. Projects are
;   never deleted. A silent uninstall (/S) answers No to every question.
;
; Not exercised on the development machine (no installer was run): see docs/status/9E-installers.md.

!include "WordFunc.nsh"

!macro NSIS_HOOK_POSTINSTALL
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Add the indie command-line tool to your PATH, so you can run it from any terminal?$\r$\n$\r$\nOnly your own user account is changed. Uninstalling removes the entry again." /SD IDNO IDNO indie_path_done
  Push $0
  Push $1
  Push $2
  ReadRegStr $0 HKCU "Environment" "Path"
  StrLen $1 $0
  ${If} $1 > 900
    MessageBox MB_OK|MB_ICONINFORMATION "Your PATH is too long to change safely, so it was left alone.$\r$\n$\r$\nTo use indie from a terminal, add this folder to PATH yourself:$\r$\n$INSTDIR"
  ${Else}
    ${WordFind} ";$0;" ";$INSTDIR;" "#" $2
    ${If} $2 < 2
      ${If} $0 == ""
        StrCpy $0 "$INSTDIR"
      ${Else}
        StrCpy $0 "$0;$INSTDIR"
      ${EndIf}
      WriteRegExpandStr HKCU "Environment" "Path" "$0"
      WriteRegDWORD HKCU "Software\IndieSilicon" "PathAdded" 1
      System::Call 'user32::SendMessageTimeoutW(i 0xffff, i 0x1A, i 0, w "Environment", i 2, i 5000, *i .r0)'
    ${EndIf}
  ${EndIf}
  Pop $2
  Pop $1
  Pop $0
  indie_path_done:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Push $0
  Push $1
  Push $2
  ReadRegDWORD $0 HKCU "Software\IndieSilicon" "PathAdded"
  ${If} $0 = 1
    ReadRegStr $1 HKCU "Environment" "Path"
    ${WordReplace} ";$1;" ";$INSTDIR;" ";" "+" $2
    StrCpy $2 $2 -1
    StrCpy $2 $2 "" 1
    WriteRegExpandStr HKCU "Environment" "Path" "$2"
    DeleteRegValue HKCU "Software\IndieSilicon" "PathAdded"
    System::Call 'user32::SendMessageTimeoutW(i 0xffff, i 0x1A, i 0, w "Environment", i 2, i 5000, *i .r0)'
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
  Pop $2
  Pop $1
  Pop $0
!macroend
