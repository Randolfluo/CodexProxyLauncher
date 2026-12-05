!macro NSIS_HOOK_POSTINSTALL
  Push $0
  ClearErrors
  ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --migrate-startup' $0
  ${If} ${Errors}
    StrCpy $0 2
  ${EndIf}
  ${If} $0 != 0
    DetailPrint "The launcher was installed, but its Windows sign-in entry could not be switched."
    IfSilent +2
      MessageBox MB_OK|MB_ICONEXCLAMATION "The launcher was installed. Open the new version and check Windows sign-in in Settings."
    SetErrorLevel $0
  ${EndIf}
  Pop $0
!macroend
