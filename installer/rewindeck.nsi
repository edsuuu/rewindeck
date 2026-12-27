; Instalador do Rewindeck. Pede administrador uma vez: é ele que deixa o programa abrir como administrador, com o Windows ou
; pelo ícone, sem perguntar de novo. Por isso o programa fica em Arquivos de Programas, onde só um administrador o troca.
; Uma versão maior entra por cima da instalada; ajustes e vídeos ficam em outras pastas e não são tocados.
; Quem compila é installer\build.ps1, que passa a versão do Cargo.toml em /DVERSION.

Unicode true
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "WordFunc.nsh"
!include "WinMessages.nsh"

!ifndef VERSION
  !error "Compile por installer\build.ps1: falta /DVERSION"
!endif
!define ROOT "${__FILEDIR__}\.."
!ifndef OUT
  !define OUT "${ROOT}\target\Rewindeck-setup-${VERSION}.exe"
!endif
!define APP       "Rewindeck"
!define EXE       "rewindeck.exe"
; O nome da janela principal, que existe até escondida. É o TITLE de crates\app\src\overlay.rs.
!define WINDOW    "Rewindeck, sobreposição"
!define RUNKEY    "Software\Microsoft\Windows\CurrentVersion\Run"
!define ICON      "${ROOT}\assets\icons\rewindeck.ico"
!define REGKEY    "Software\${APP}"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"

Name "${APP}"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\${APP}"
RequestExecutionLevel admin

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
!insertmacro MUI_PAGE_INSTFILES
; Pelo Explorer, o programa abre como abriria pelo ícone.
!define MUI_FINISHPAGE_RUN "$WINDIR\explorer.exe"
!define MUI_FINISHPAGE_RUN_PARAMETERS "$\"$INSTDIR\${EXE}$\""
!define MUI_FINISHPAGE_RUN_TEXT "Abrir o ${APP}"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW HideRun
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "PortugueseBR"

Var Installed
; Até a versão 0.8 cada pessoa tinha a cópia dela, na pasta dela.
Var OldDir
; "1": o programa estava aberto, e fomos nós que o fechamos.
Var Closed

; O Windows não deixa trocar um programa aberto. Fechar a janela principal é como Sair no ícone: ele termina a gravação em curso
; e guarda como estava antes de acabar. Nunca o derrubamos.
!macro WaitForExit prefix
  ; Recebe a pasta do programa em $1.
  Function ${prefix}WaitForExit
    StrCpy $3 0
    retry:
      IfFileExists "$1\${EXE}" 0 free
      ClearErrors
      FileOpen $0 "$1\${EXE}" a
      IfErrors busy
      FileClose $0
      Goto free
    busy:
      ; Até 60 segundos: uma gravação longa leva um pouco para ficar inteira no disco. Sem a janela, ele já está acabando: 10.
      IntCmp $3 0 0 wait wait
        FindWindow $2 "" "${WINDOW}"
        StrCmp $2 0 0 +3
          StrCpy $3 500
          Goto wait
        System::Call 'user32::PostMessageW(p r2, i ${WM_CLOSE}, p 0, p 0)'
        StrCpy $Closed 1
      wait:
      IntOp $3 $3 + 1
      IntCmp $3 600 ask 0 ask
      Sleep 100
      Goto retry
    ask:
      StrCpy $3 0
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

; Volta para onde estava: quem estava na bandeja fica na bandeja, e a janela aberta abre na mesma página.
Function Reopen
  StrCmp $Closed 1 0 done
  StrCpy $Closed 2
  Exec '"$INSTDIR\${EXE}" --from-task'
  done:
FunctionEnd

Function .onInstFailed
  Call Reopen
FunctionEnd

; Com o programa já aberto de novo, não há o que oferecer.
Function HideRun
  StrCmp $Closed 2 0 done
  SendMessage $mui.FinishPage.Run ${BM_SETCHECK} ${BST_UNCHECKED} 0
  ShowWindow $mui.FinishPage.Run ${SW_HIDE}
  done:
FunctionEnd

Function .onInit
  SetRegView 64
  ReadRegStr $OldDir HKCU "${REGKEY}" "InstallDir"
  ReadRegStr $Installed HKLM "${REGKEY}" "Version"
  StrCmp $Installed "" 0 +2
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

Function un.onInit
  SetRegView 64
FunctionEnd

; Tira a cópia antiga. Ajustes e vídeos ficam em outras pastas, e continuam valendo.
Function RemoveOld
  StrCmp $OldDir "" done
  StrCmp $OldDir "$INSTDIR" keys
  Delete "$OldDir\${EXE}"
  Delete "$OldDir\uninstall.exe"
  RMDir "$OldDir"
  keys:
  DeleteRegValue HKCU "${RUNKEY}" "${APP}"
  DeleteRegKey HKCU "${UNINSTKEY}"
  DeleteRegKey HKCU "${REGKEY}"
  done:
FunctionEnd

Section
  StrCpy $1 "$INSTDIR"
  Call WaitForExit
  StrCmp $OldDir "" +3
    StrCpy $1 "$OldDir"
    Call WaitForExit
  SetOutPath "$INSTDIR"
  File "${ROOT}\target\release\${EXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}"
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\${EXE}"

  ; Abre com o Windows, direto na bandeja e como administrador. Quem desligou isso nas Preferências continua com ele desligado.
  ExecWait '"$INSTDIR\${EXE}" startup-install' $0
  StrCmp $0 0 +3
    MessageBox MB_OK|MB_ICONEXCLAMATION \
      "O ${APP} foi instalado, mas o Windows não deixou ele abrir sozinho como administrador." /SD IDOK
    SetErrorLevel 4
  Call RemoveOld

  WriteRegStr HKLM "${REGKEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "${REGKEY}" "Version" "${VERSION}"
  WriteRegStr HKLM "${UNINSTKEY}" "DisplayName" "${APP}"
  WriteRegStr HKLM "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTKEY}" "Publisher" "${APP}"
  WriteRegStr HKLM "${UNINSTKEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKLM "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINSTKEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTKEY}" "NoRepair" 1
  Call Reopen
SectionEnd

Section "Uninstall"
  StrCpy $1 "$INSTDIR"
  Call un.WaitForExit
  ExecWait '"$INSTDIR\${EXE}" startup-remove'
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\uninstall.exe"
  ; Onde o programa baixa as versões novas.
  RMDir /r "$INSTDIR\update"
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${REGKEY}"
  DeleteRegKey HKLM "${UNINSTKEY}"
SectionEnd
