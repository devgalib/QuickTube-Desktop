; For the signed-in user only: no administrator rights. Packed by scripts/package-windows.sh.
Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
SetCompressorDictSize 64
!include MUI2.nsh
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\QuickTube Desktop"
!define SCHEME "Software\Classes\quicktube"
Name "QuickTube Desktop"
OutFile "${OUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\QuickTube Desktop"
InstallDirRegKey HKCU "${KEY}" "InstallLocation"
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "QuickTube Desktop"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey FileDescription "QuickTube Desktop installer"
VIAddVersionKey LegalCopyright "GPL-3.0-or-later, edureminder.com"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\quicktube-desktop.exe"
!insertmacro MUI_PAGE_LICENSE "${FILES}\licences\LICENSE.txt"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; A running program can't be replaced: ask to close it instead of leaving half an update.
!macro WAIT_CLOSED UN
Function ${UN}WaitClosed
  again:
  IfFileExists "$INSTDIR\quicktube-desktop.exe" 0 done
  ClearErrors
  FileOpen $0 "$INSTDIR\quicktube-desktop.exe" a
  IfErrors 0 close
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Please close QuickTube Desktop first." /SD IDCANCEL IDRETRY again
  SetErrorLevel 2
  Quit
  close:
  FileClose $0
  done:
FunctionEnd
!macroend
!insertmacro WAIT_CLOSED ""
!insertmacro WAIT_CLOSED "un."

Section "QuickTube Desktop"
  SectionIn RO
  Call WaitClosed
  ; An update starts clean: files a new version no longer has don't stay behind.
  IfFileExists "$INSTDIR\uninstall.exe" 0 +2
  ExecWait '"$INSTDIR\uninstall.exe" /S _?=$INSTDIR'
  SetOutPath "$INSTDIR"
  File /r "${FILES}\*.*"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\QuickTube Desktop.lnk" "$INSTDIR\quicktube-desktop.exe"
  WriteRegStr HKCU "${SCHEME}" "" "URL:QuickTube"
  WriteRegStr HKCU "${SCHEME}" "URL Protocol" ""
  WriteRegStr HKCU "${SCHEME}\DefaultIcon" "" '"$INSTDIR\quicktube-desktop.exe",0'
  WriteRegStr HKCU "${SCHEME}\shell\open\command" "" '"$INSTDIR\quicktube-desktop.exe" "%1"'
  WriteRegStr HKCU "${KEY}" "DisplayName" "QuickTube Desktop"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\quicktube-desktop.exe"
  WriteRegStr HKCU "${KEY}" "Publisher" "edureminder.com"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" ${KBYTES}
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

Section "Desktop shortcut"
  CreateShortcut "$DESKTOP\QuickTube Desktop.lnk" "$INSTDIR\quicktube-desktop.exe"
SectionEnd

; Only what was installed: downloads and settings stay.
Section "Uninstall"
  Call un.WaitClosed
  !include "${REMOVE}"
  ; The copy that runs may be quicker than the original's exit.
  StrCpy $1 0
  again:
  ClearErrors
  Delete "$INSTDIR\uninstall.exe"
  IfErrors 0 gone
  Sleep 250
  IntOp $1 $1 + 1
  IntCmp $1 20 gone again
  gone:
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\QuickTube Desktop.lnk"
  Delete "$DESKTOP\QuickTube Desktop.lnk"
  ; Another program may have taken the links over since.
  ReadRegStr $0 HKCU "${SCHEME}\shell\open\command" ""
  StrCmp $0 '"$INSTDIR\quicktube-desktop.exe" "%1"' 0 +2
  DeleteRegKey HKCU "${SCHEME}"
  DeleteRegKey HKCU "${KEY}"
SectionEnd
