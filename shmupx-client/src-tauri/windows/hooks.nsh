; Ganchos do instalador NSIS do ShmupX Client (tauri.conf.json › bundle.windows.nsis.installerHooks).

; Pastas do jogador ao lado do app (os recursos ficam em bin):
;   roms        ROMs (.zip) e o roms.json
;   recordings  vídeos das runs gravadas
;   user-data   configurações, logs e dados do app
; O Client é instalado só para quem instala (pasta dele): outra conta do Windows instala em outra pasta.
!macro SHMUPX_LIMPAR_LAYOUT_ANTIGO
  RMDir /r "$INSTDIR\engine"
  RMDir /r "$INSTDIR\validator"
  RMDir /r "$INSTDIR\games"
  RMDir /r "$INSTDIR\ffmpeg"
  RMDir /r "$INSTDIR\ytdlp"
  RMDir /r "$INSTDIR\webview2"
  Delete "$INSTDIR\msvcp140.dll"
  Delete "$INSTDIR\msvcp140_1.dll"
  Delete "$INSTDIR\vcruntime140.dll"
  Delete "$INSTDIR\vcruntime140_1.dll"
  Delete "$INSTDIR\DirectML.dll"
!macroend

!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $0 HKLM "${UNINSTKEY}" "UninstallString"
  ${If} $0 != ""
    StrCpy $1 $0 "" 1
    StrCpy $1 $1 -1
    ClearErrors
    ExecShellWait "runas" "$1" "/S"
    ${If} ${Errors}
      MessageBox MB_OK|MB_ICONINFORMATION "$(shmupxVersaoAntiga)" /SD IDOK
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro SHMUPX_LIMPAR_LAYOUT_ANTIGO
  CreateDirectory "$INSTDIR\roms"
  CreateDirectory "$INSTDIR\recordings"
  CreateDirectory "$INSTDIR\user-data"
!macroend

; Desinstalar: roms e recordings ficam; user-data sai só com "Apagar os dados do aplicativo" marcado
; (nunca numa atualização).
Var ShmupxApagarDados

!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $ShmupxApagarDados 0
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    StrCpy $ShmupxApagarDados 1
  ${EndIf}
  StrCpy $DeleteAppDataCheckboxState 0
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $ShmupxApagarDados = 1
    RMDir /r "$INSTDIR\user-data"
    DeleteRegKey SHCTX "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty SHCTX "${MANUKEY}"
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" "Installer Language"
    DeleteRegKey /ifempty HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
  ${EndIf}
!macroend
