; Windows locks the file of a running program, so the daemon is stopped before its files
; are replaced or removed. Sessions run from a copy of their own and carry on; the app
; starts the new daemon, which picks them up.
!macro STOP_MUSTERD
  ${If} ${FileExists} "$INSTDIR\musterd.exe"
    nsExec::Exec '"$INSTDIR\musterd.exe" stop'
    Pop $0
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro STOP_MUSTERD
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro STOP_MUSTERD
!macroend
