Unicode true
RequestExecutionLevel user
Name "Tree"
OutFile "..\dist\Tree-Setup-Windows-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\Tree"
Icon "..\assets\tree.ico"
UninstallIcon "..\assets\tree.ico"
SetCompressor /SOLID lzma
BrandingText "Tree · Disk usage explorer"
!include "MUI2.nsh"
!include "x64.nsh"
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\TreeStorageExplorer"
!define RUNKEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUNNAME "TreeStorageExplorer"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_SMALLDESC
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\tree.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Tree requires 64-bit Windows."
    Abort
  ${EndIf}
FunctionEnd

Section "Tree for this user" App
  SectionIn RO
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File "..\target\bundle\tree.exe"
  File "..\target\bundle\GUIDE.md"
  File "..\target\bundle\SECURITY.md"
  File "..\target\bundle\LICENSE"
  File "..\target\bundle\NOTICE.md"
  File "..\target\bundle\THIRD-PARTY-NOTICES.txt"
  SetOutPath "$INSTDIR\licenses"
  File "..\target\bundle\licenses\LICENSE-APACHE"
  File "..\target\bundle\licenses\LICENSE-LUCIDE"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Tree.lnk" "$INSTDIR\tree.exe"
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "Tree"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\tree.exe"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${APPVERSION}"
  WriteRegStr HKCU "${UNKEY}" "Publisher" "NhanAZ"
  WriteRegStr HKCU "${UNKEY}" "URLInfoAbout" "https://github.com/NhanAZ/Tree"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
SectionEnd

Section /o "Desktop shortcut" Desktop
  CreateShortcut "$DESKTOP\Tree.lnk" "$INSTDIR\tree.exe"
  WriteRegDWORD HKCU "${UNKEY}" "DesktopShortcut" 1
SectionEnd

Section /o "Close to system tray" Tray
  WriteRegDWORD HKCU "Software\Tree\Preferences" "Tray" 1
SectionEnd

Section /o "Start in tray when I sign in" Startup
  WriteRegDWORD HKCU "Software\Tree\Preferences" "Tray" 1
  WriteRegStr HKCU "${RUNKEY}" "${RUNNAME}" '"$INSTDIR\tree.exe" --tray'
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${App} "Install Tree and a Start menu shortcut in your account. Exit any running installed copy before updating."
  !insertmacro MUI_DESCRIPTION_TEXT ${Desktop} "Add a shortcut to your desktop."
  !insertmacro MUI_DESCRIPTION_TEXT ${Tray} "Keep the current index in memory after closing the window. Right-click the tray icon to exit."
  !insertmacro MUI_DESCRIPTION_TEXT ${Startup} "Open Tree in the background at Windows sign-in. This also enables close to tray. You can turn both off in Preferences."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  SetShellVarContext current
  ClearErrors
  Delete "$INSTDIR\tree.exe"
  IfErrors 0 done
  MessageBox MB_ICONSTOP "Exit Tree from the system tray or close the window and retry."
  Abort
  done:
  ReadRegStr $0 HKCU "${RUNKEY}" "${RUNNAME}"
  StrCmp $0 '"$INSTDIR\tree.exe" --tray' 0 +2
  DeleteRegValue HKCU "${RUNKEY}" "${RUNNAME}"
  ReadRegDWORD $1 HKCU "${UNKEY}" "DesktopShortcut"
  DeleteRegKey HKCU "${UNKEY}"
  Delete "$INSTDIR\GUIDE.md"
  Delete "$INSTDIR\SECURITY.md"
  Delete "$INSTDIR\NOTICE.md"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\licenses\LICENSE-APACHE"
  Delete "$INSTDIR\licenses\LICENSE-LUCIDE"
  RMDir "$INSTDIR\licenses"
  Delete "$SMPROGRAMS\Tree.lnk"
  StrCmp $1 1 0 +2
  Delete "$DESKTOP\Tree.lnk"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$LOCALAPPDATA\Tree\Index\*.idx"
  RMDir "$LOCALAPPDATA\Tree\Index"
  RMDir "$LOCALAPPDATA\Tree"
SectionEnd
