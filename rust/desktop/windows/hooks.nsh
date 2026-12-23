; Ask versions that support the single-instance shutdown command to clear
; Discord and exit normally. Older installations retain Tauri's built-in
; process check and can be closed manually if Restart Manager cannot do it.
!macro ReelSignalRequestExit
  Push $R8
  Push $9
  ReadRegDWORD $R8 SHCTX "${UNINSTKEY}" "ReelSignalGracefulUpgrade"
  ${If} $R8 = 1
    IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" 0 reelsignal_exit_done
    ; Opening an executable for write fails while its image is mapped.
    ; No data is written. Avoid launching the app when it is already closed.
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\${MAINBINARYNAME}.exe", i 0x40000000, i 7, p 0, i 3, i 0x80, p 0) p.r9'
    ${If} $9 == -1
      Exec '"$INSTDIR\${MAINBINARYNAME}.exe" --quit-for-update'
      StrCpy $R8 0
      ${Do}
        Sleep 250
        System::Call 'kernel32::CreateFileW(w "$INSTDIR\${MAINBINARYNAME}.exe", i 0x40000000, i 7, p 0, i 3, i 0x80, p 0) p.r9'
        ${If} $9 != -1
          System::Call 'kernel32::CloseHandle(p r9)'
          ${ExitDo}
        ${EndIf}
        IntOp $R8 $R8 + 1
      ${LoopWhile} $R8 < 60
    ${Else}
      System::Call 'kernel32::CloseHandle(p r9)'
    ${EndIf}
  ${EndIf}
  reelsignal_exit_done:
  Pop $9
  Pop $R8
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro ReelSignalRequestExit
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro ReelSignalRequestExit
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Only opt in once a build containing the shutdown command is installed.
  WriteRegDWORD SHCTX "${UNINSTKEY}" "ReelSignalGracefulUpgrade" 1
!macroend
