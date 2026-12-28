!macro NSIS_HOOK_PREINSTALL
  IfFileExists "$INSTDIR\java-manager.exe" 0 +2
    nsExec::ExecToLog '"$INSTDIR\java-manager.exe" daemon stop --json'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  IfFileExists "$INSTDIR\java-manager.exe" 0 +2
    nsExec::ExecToLog '"$INSTDIR\java-manager.exe" daemon stop --json'
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Java Process Manager"
!macroend
