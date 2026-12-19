; Grumpy CAT — installer script (NSIS 3)
; Per-user install: no admin rights required.

Unicode true
ManifestDPIAware true

!define APPNAME "Grumpy CAT"
!define COMPANY "cat-rust"
!define VERSION "0.1.0"
!define UNINSTKEY "GrumpyCAT"

Name "${APPNAME}"
OutFile "..\dist\GrumpyCAT-${VERSION}-setup.exe"
InstallDir "$LOCALAPPDATA\${APPNAME}"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\cat-app.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Запустить Grumpy CAT после установки"
!define MUI_PAGE_CUSTOMFUNCTION_PRE FinishPre
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

Function FinishPre
  ; default: unchecked — launch only when the user opts in
  WriteINIStr "$PLUGINSDIR\ioSpecial.ini" "Field 3" "State" "0"
FunctionEnd
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

Section "Install"
  ; close a running Grumpy CAT — otherwise Windows locks cat-app.exe and
  ; file overwrite fails with "Error opening file for writing"
  DetailPrint "Закрытие запущенного Grumpy CAT (если запущен)..."
  ExecWait 'taskkill /IM cat-app.exe /F /T' ; result ignored — ok if not running
  Sleep 700

  ; --- writability check: any user-chosen path must either be writable
  ; --- by the current user, or the installer relaunches elevated (UAC)
  CreateDirectory "$INSTDIR"
  ClearErrors
  FileOpen $0 "$INSTDIR\.write-probe" w
  IfErrors 0 write_ok
    IfSilent 0 w_ask
      ; silent mode: relaunch elevated without asking
      ExecShellWait "runas" "$EXEPATH" "/S /D=$INSTDIR"
      Quit
    w_ask:
      MessageBox MB_YESNO|MB_ICONQUESTION "Выбранная папка требует прав администратора:$\n$INSTDIR$\n$\nЗапустить установку от имени администратора?" IDYES w_elev IDNO w_abort
    w_elev:
      ExecShellWait "runas" "$EXEPATH" "/D=$INSTDIR"
      Quit
    w_abort:
      Abort "Установка отменена: нет прав на запись в выбранную папку."
  write_ok:
  FileClose $0
  Delete "$INSTDIR\.write-probe"

  SetOutPath "$INSTDIR"

  File "..\app\src-tauri\target\release\cat-app.exe"
  ; required next to cat-app.exe: WebView2 is loaded from this DLL
  File "..\app\src-tauri\target\release\WebView2Loader.dll"
  File "..\engine\target\release\cattool.exe"
  File "..\docs\manual.html"
  File "..\README.md"

  ; data directory placeholder
  CreateDirectory "$INSTDIR\data"

  ; Start Menu shortcuts
  CreateDirectory "$SMPROGRAMS\${APPNAME}"
  CreateShortCut "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk" "$INSTDIR\cat-app.exe"
  CreateShortCut "$SMPROGRAMS\${APPNAME}\Руководство.lnk" "$INSTDIR\manual.html"
  CreateShortCut "$SMPROGRAMS\${APPNAME}\Удалить ${APPNAME}.lnk" "$INSTDIR\uninstall.exe"

  ; Desktop shortcut
  CreateShortCut "$DESKTOP\${APPNAME}.lnk" "$INSTDIR\cat-app.exe"

  ; Uninstaller
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Add/Remove Programs entry (HKCU — per-user)
  ; file associations (per-user): open sdlxliff/xlf/catdb/packages with Grumpy CAT
  WriteRegStr HKCU "Software\Classes\.sdlxliff\shell\open\command" "" '"$INSTDIR\cat-app.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\.xlf\shell\open\command" "" '"$INSTDIR\cat-app.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\.xliff\shell\open\command" "" '"$INSTDIR\cat-app.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\.catdb\shell\open\command" "" '"$INSTDIR\cat-app.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\.sdlppx\shell\open\command" "" '"$INSTDIR\cat-app.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\.mqxlz\shell\open\command" "" '"$INSTDIR\cat-app.exe" "%1"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTKEY}" "DisplayName" "${APPNAME}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTKEY}" "Publisher" "${COMPANY}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTKEY}" "DisplayIcon" "$INSTDIR\cat-app.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTKEY}" "UninstallString" "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTKEY}" "QuietUninstallString" "$INSTDIR\uninstall.exe /S"
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTKEY}" "NoRepair" 1

  WriteRegStr HKCU "Software\${COMPANY}\${APPNAME}" "InstallDir" "$INSTDIR"
SectionEnd

Section "Uninstall"
  ; close the app first — otherwise its exe is locked
  ExecWait 'taskkill /IM cat-app.exe /F /T' ; result ignored
  Sleep 500

  ; --- writability check: uninstalling from a protected path (e.g.
  ; --- Program Files) needs elevation; relaunch elevated via UAC
  ClearErrors
  FileOpen $0 "$INSTDIR\.write-probe" w
  IfErrors 0 u_write_ok
    IfSilent 0 u_ask
      ExecShellWait "runas" "$INSTDIR\uninstall.exe" "/S"
      Quit
    u_ask:
      MessageBox MB_YESNO|MB_ICONQUESTION "Для удаления из выбранной папки нужны права администратора. Запустить удаление от имени администратора?" IDYES u_elev IDNO u_abort
    u_elev:
      ExecShellWait "runas" "$INSTDIR\uninstall.exe" "/S"
      Quit
    u_abort:
      Abort "Удаление отменено: нет прав на запись в папку программы."
  u_write_ok:
  FileClose $0
  Delete "$INSTDIR\.write-probe"

  Delete "$INSTDIR\cat-app.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\cattool.exe"
  Delete "$INSTDIR\manual.html"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR\data"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\Руководство.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\Удалить ${APPNAME}.lnk"
  RMDir "$SMPROGRAMS\${APPNAME}"
  Delete "$DESKTOP\${APPNAME}.lnk"

  DeleteRegKey HKCU "Software\Classes\.sdlxliff\shell\open"
  DeleteRegKey HKCU "Software\Classes\.xlf\shell\open"
  DeleteRegKey HKCU "Software\Classes\.xliff\shell\open"
  DeleteRegKey HKCU "Software\Classes\.catdb\shell\open"
  DeleteRegKey HKCU "Software\Classes\.sdlppx\shell\open"
  DeleteRegKey HKCU "Software\Classes\.mqxlz\shell\open"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTKEY}"
  DeleteRegKey HKCU "Software\${COMPANY}\${APPNAME}"
SectionEnd
