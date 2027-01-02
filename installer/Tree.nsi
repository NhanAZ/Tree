Unicode true
RequestExecutionLevel user
Name "Tree"
!ifndef DISTDIR
  !define DISTDIR "..\dist"
!endif
OutFile "${DISTDIR}\Tree-Setup-Windows-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\Tree"
Caption "Tree Setup"
ManifestDPIAware true
SetCompressor /SOLID lzma
BrandingText "Tree · Disk usage explorer"
!include "MUI2.nsh"
!include "x64.nsh"
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\TreeStorageExplorer"
!define RUNKEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUNNAME "TreeStorageExplorer"
!define MUI_ICON "..\assets\tree.ico"
!define MUI_UNICON "..\assets\tree.ico"
!define MUI_TEXTCOLOR "171717"
!define MUI_BGCOLOR "FFFFFF"
!include "nsDialogs.nsh"
!insertmacro MUI_PAGE_INIT
!insertmacro MUI_PAGE_FUNCTION_FULLWINDOW
Page custom Choices ApplyChoices
!define MUI_PAGE_HEADER_TEXT "Installing Tree"
!define MUI_PAGE_HEADER_SUBTEXT "Adding Tree to your Start menu."
!insertmacro MUI_PAGE_INSTFILES
Page custom Complete Launch
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var Dialog
Var AppIcon
Var Heading
Var Body
Var Bold
Var DesktopBox
Var TrayBox
Var StartupBox
Var LaunchBox
Var UseDesktop
Var UseTray
Var UseStartup

!macro Text x y width height font color text
  ${NSD_CreateLabel} ${x}u ${y}u ${width}u ${height}u "${text}"
  Pop $0
  SetCtlColors $0 "${color}" FFFFFF
  SendMessage $0 ${WM_SETFONT} ${font} 1
!macroend

!macro Begin title subtitle
  nsDialogs::Create 1044
  Pop $Dialog
  ${If} $Dialog == error
    Abort
  ${EndIf}
  SetCtlColors $Dialog 171717 FFFFFF
  ${NSD_CreateIcon} 17u 16u 26u 26u ""
  Pop $0
  ${NSD_SetIconFromInstaller} $0 $AppIcon
  !insertmacro Text 48 10 248 19 $Heading 171717 "${title}"
  !insertmacro Text 49 31 248 14 $Body 626262 "${subtitle}"
!macroend

!macro Option control y hintY title hint
  ${NSD_CreateCheckbox} 18u ${y}u 264u 14u "${title}"
  Pop ${control}
  SetCtlColors ${control} 171717 FFFFFF
  SendMessage ${control} ${WM_SETFONT} $Bold 1
  !insertmacro Text 31 ${hintY} 265 14 $Body 626262 "${hint}"
!macroend

Function DisplayPage
  Call muiPageLoadFullWindow
  nsDialogs::Show
  Call muiPageUnloadFullWindow
  ${NSD_FreeIcon} $AppIcon
FunctionEnd

Function Choices
  !insertmacro Begin "Install Tree" "Version ${APPVERSION}   ·   Windows x64   ·   For your account"
  !insertmacro Option $DesktopBox 55 70 "Desktop shortcut" "Open Tree from the desktop as well as the Start menu."
  !insertmacro Option $TrayBox 91 106 "Close to system tray" "Keep the current index available when the window closes."
  !insertmacro Option $StartupBox 127 142 "Start with Windows" "Launch quietly in the tray when you sign in."
  ${If} $UseDesktop == 1
    ${NSD_Check} $DesktopBox
  ${EndIf}
  ${If} $UseTray == 1
    ${NSD_Check} $TrayBox
  ${EndIf}
  ${If} $UseStartup == 1
    ${NSD_Check} $StartupBox
  ${EndIf}
  ${NSD_OnClick} $StartupBox SyncTray
  ${NSD_OnClick} $TrayBox SyncStartup
  Call DisplayPage
FunctionEnd

Function SyncTray
  Pop $0
  ${NSD_GetState} $StartupBox $0
  ${If} $0 == 1
    ${NSD_Check} $TrayBox
  ${EndIf}
FunctionEnd

Function SyncStartup
  Pop $0
  ${NSD_GetState} $TrayBox $0
  ${If} $0 == 0
    ${NSD_Uncheck} $StartupBox
  ${EndIf}
FunctionEnd

Function ApplyChoices
  ${NSD_GetState} $DesktopBox $UseDesktop
  ${NSD_GetState} $TrayBox $UseTray
  ${NSD_GetState} $StartupBox $UseStartup
FunctionEnd

Function Complete
  !insertmacro Begin "Tree is ready" "Find Tree in your Start menu."
  !insertmacro Text 18 64 273 16 $Bold 171717 "Your first scan"
  !insertmacro Text 18 82 270 34 $Body 626262 "Tree starts with your system drive. On NTFS, it can use the change journal to update a saved index when you return."
  ${NSD_CreateCheckbox} 18u 132u 260u 16u "Open Tree"
  Pop $LaunchBox
  SetCtlColors $LaunchBox 171717 FFFFFF
  SendMessage $LaunchBox ${WM_SETFONT} $Bold 1
  Call DisplayPage
FunctionEnd

Function Launch
  ${NSD_GetState} $LaunchBox $0
  ${If} $0 == 1
    Exec '"$INSTDIR\tree.exe"'
  ${EndIf}
FunctionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Tree requires 64-bit Windows."
    Abort
  ${EndIf}
  CreateFont $Heading "Segoe UI" 15 650
  CreateFont $Bold "Segoe UI" 10 600
  CreateFont $Body "Segoe UI" 9 400
  StrCpy $UseDesktop 0
  StrCpy $UseTray 0
  StrCpy $UseStartup 0
  ReadRegDWORD $0 HKCU "${UNKEY}" "DesktopShortcut"
  ${If} $0 == 1
    StrCpy $UseDesktop 1
  ${EndIf}
  ReadRegDWORD $0 HKCU "Software\Tree\Preferences" "Tray"
  ${If} $0 == 1
    StrCpy $UseTray 1
  ${EndIf}
  ReadRegStr $0 HKCU "${RUNKEY}" "${RUNNAME}"
  ${If} $0 == '"$INSTDIR\tree.exe" --tray'
    StrCpy $UseStartup 1
    StrCpy $UseTray 1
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
  ${If} $UseDesktop == 1
    CreateShortcut "$DESKTOP\Tree.lnk" "$INSTDIR\tree.exe"
    WriteRegDWORD HKCU "${UNKEY}" "DesktopShortcut" 1
  ${Else}
    ReadRegDWORD $0 HKCU "${UNKEY}" "DesktopShortcut"
    ${If} $0 == 1
      Delete "$DESKTOP\Tree.lnk"
      DeleteRegValue HKCU "${UNKEY}" "DesktopShortcut"
    ${EndIf}
  ${EndIf}
  WriteRegDWORD HKCU "Software\Tree\Preferences" "Tray" $UseTray
  ${If} $UseStartup == 1
    WriteRegStr HKCU "${RUNKEY}" "${RUNNAME}" '"$INSTDIR\tree.exe" --tray'
  ${Else}
    ReadRegStr $0 HKCU "${RUNKEY}" "${RUNNAME}"
    ${If} $0 == '"$INSTDIR\tree.exe" --tray'
      DeleteRegValue HKCU "${RUNKEY}" "${RUNNAME}"
    ${EndIf}
  ${EndIf}
SectionEnd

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
