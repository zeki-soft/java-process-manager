LangString daemonStopFailed 1041 "常駐プロセス（java-managerd.exe）を停止できません。$\n$\n管理者のターミナルで起動した場合は、同じターミナルで「java-manager.exe daemon stop」を実行してから、「再試行」を押してください。「無視」を押すと、停止しないまま続けます。"
LangString daemonStopFailed 1033 "The background process (java-managerd.exe) could not be stopped.$\n$\nIf you started it from an administrator terminal, run $\"java-manager.exe daemon stop$\" there, and then choose Retry. Choose Ignore to continue without stopping it."

; 動いたままだと実行ファイルを置き換えられない。サイレント実行では中断し、終了コードで知らせる。
!macro STOP_DAEMON
  Push $R0
  ${Do}
    ${IfNot} ${FileExists} "$INSTDIR\java-manager.exe"
      ${ExitDo}
    ${EndIf}
    nsExec::ExecToLog '"$INSTDIR\java-manager.exe" daemon stop --json'
    Pop $R0
    ${If} $R0 == "0"
      ${ExitDo}
    ${EndIf}
    MessageBox MB_ABORTRETRYIGNORE|MB_ICONEXCLAMATION "$(daemonStopFailed)" /SD IDABORT IDRETRY +3 IDIGNORE +2
      Abort
    ${ExitDo}
  ${Loop}
  Pop $R0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro STOP_DAEMON
  ; MCPクライアントが使っている間は上書きできない。名前を変えて退避し、同じ場所に写しを置く。
  Delete "$INSTDIR\java-manager.exe.old-*"
  ${If} ${FileExists} "$INSTDIR\java-manager.exe"
    Push $R0
    ClearErrors
    FileOpen $R0 "$INSTDIR\java-manager.exe" a
    ${If} ${Errors}
      System::Call 'kernel32::GetTickCount() i .R0'
      Rename "$INSTDIR\java-manager.exe" "$INSTDIR\java-manager.exe.old-$R0"
      CopyFiles /SILENT "$INSTDIR\java-manager.exe.old-$R0" "$INSTDIR\java-manager.exe"
    ${Else}
      FileClose $R0
    ${EndIf}
    ClearErrors
    Pop $R0
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro STOP_DAEMON
  Delete "$INSTDIR\java-manager.exe.old-*"
  ; 更新のために旧版を消すときは、利用者の設定を残す。
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Java Process Manager"
  ${EndIf}
!macroend
