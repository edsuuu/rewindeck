; Instalador do Rewindeck. Instala só para a pessoa atual, sem pedir administrador.
; Uma versão maior entra por cima da instalada; ajustes e vídeos ficam em outras pastas e não são tocados.
; Quem compila é installer\build.ps1, que passa a versão do Cargo.toml em /DVERSION.

Unicode true
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "WordFunc.nsh"

!ifndef VERSION
  !error "Compile por installer\build.ps1: falta /DVERSION"
!endif
!define ROOT "${__FILEDIR__}\.."
!ifndef OUT
  !define OUT "${ROOT}\target\Rewindeck-setup-${VERSION}.exe"
!endif
!define APP       "Rewindeck"
!define EXE       "rewindeck.exe"
!define RUNKEY    "Software\Microsoft\Windows\CurrentVersion\Run"
!define ICON      "${ROOT}\assets\icons\rewindeck.ico"
!define REGKEY    "Software\${APP}"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"

Name "${APP}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "${REGKEY}" "InstallDir"
RequestExecutionLevel user

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName"     "${APP}"
VIAddVersionKey "FileDescription" "Instalador do ${APP}"
VIAddVersionKey "FileVersion"     "${VERSION}"
VIAddVersionKey "ProductVersion"  "${VERSION}"
VIAddVersionKey "LegalCopyright"  "Apache-2.0"

!define MUI_ICON   "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
; Numa atualização a pasta já está escolhida. Trocá-la deixaria a cópia antiga para trás.
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenInstalled
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Abrir o ${APP}"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "PortugueseBR"

Var Installed

; O Windows não deixa trocar um programa aberto. Não o fechamos à força: pode haver gravação em andamento.
!macro WaitForExit prefix
  Function ${prefix}WaitForExit
    retry:
      IfFileExists "$INSTDIR\${EXE}" 0 free
      ClearErrors
      FileOpen $0 "$INSTDIR\${EXE}" a
      IfErrors busy
      FileClose $0
      Goto free
    busy:
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION \
        "O ${APP} está aberto. Feche pelo ícone perto do relógio (botão direito, Sair) e tente de novo." \
        /SD IDCANCEL IDRETRY retry
      SetErrorLevel 2
      Abort
    free:
  FunctionEnd
!macroend
!insertmacro WaitForExit ""
!insertmacro WaitForExit "un."

Function .onInit
  ReadRegStr $Installed HKCU "${REGKEY}" "Version"
  StrCmp $Installed "" done
  ${VersionCompare} "$Installed" "${VERSION}" $0
  StrCmp $0 1 0 done
    MessageBox MB_YESNO|MB_ICONEXCLAMATION \
      "Já está instalada uma versão mais nova ($Installed). Voltar para a ${VERSION}?" \
      /SD IDNO IDYES done
    SetErrorLevel 3
    Abort
  done:
FunctionEnd

Function SkipWhenInstalled
  StrCmp $Installed "" +2
    Abort
FunctionEnd

Section
  Call WaitForExit
  SetOutPath "$INSTDIR"
  File "${ROOT}\target\release\${EXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}"
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\${EXE}"

  ; Abre com o Windows, direto na bandeja. Quem desligar no Gerenciador de Tarefas continua com ele desligado.
  WriteRegStr HKCU "${RUNKEY}" "${APP}" '"$INSTDIR\${EXE}"'

  WriteRegStr HKCU "${REGKEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${REGKEY}" "Version" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${APP}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTKEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Call un.WaitForExit
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  RMDir "$INSTDIR"
  DeleteRegValue HKCU "${RUNKEY}" "${APP}"
  DeleteRegKey HKCU "${REGKEY}"
  DeleteRegKey HKCU "${UNINSTKEY}"
SectionEnd
