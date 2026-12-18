Unicode true
!include LogicLib.nsh
!include FileFunc.nsh
!include Win\RestartManager.nsh
!include x64.nsh
!define ERROR_MORE_DATA 234
!define MAINBINARYNAME "writan"
!define MANUKEY "Software\eliroizman"
!define INSTALLMODE "currentUser"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Writan"
Name "Writan"
OutFile "${OUTPUT}"
Icon "..\icons\icon.ico"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Writan"
InstallDirRegKey HKCU "${MANUKEY}\Writan" ""
SetCompressor /SOLID lzma
AutoCloseWindow true
Var UpdateMode
Var PassiveMode
Var Restart
!macro CheckIfAppIsRunning path name
  ClearErrors
  FileOpen $0 "${path}" a
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONSTOP "Please close ${name} and run the installer again." /SD IDOK
    Abort
  ${EndIf}
  FileClose $0
!macroend
!macro SetContext
!macroend
!include hooks.nsh
Function .onInit
  !insertmacro SetContext
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/R" $1
  ${IfNot} ${Errors}
    StrCpy $Restart 1
  ${EndIf}
FunctionEnd
Function un.onInit
  !insertmacro SetContext
FunctionEnd
Section
  SetOutPath "$INSTDIR"
  !insertmacro NSIS_HOOK_PREINSTALL
  ${If} ${FileExists} "$INSTDIR\writan.exe"
    !insertmacro CheckIfAppIsRunning "$INSTDIR\writan.exe" "Writan"
  ${EndIf}
  File "/oname=writan.exe" "${BINARY}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${MANUKEY}\Writan" "" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Writan"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\writan.exe"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  ; The rest of what the Tauri installer wrote, which Settings › Apps shows.
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "eliroizman"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${UNINSTALL}" "MainBinaryName" "${MAINBINARYNAME}.exe"
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" "$0"
  ${If} $UpdateMode <> 1
    CreateShortcut "$SMPROGRAMS\Writan.lnk" "$INSTDIR\writan.exe"
    CreateShortcut "$DESKTOP\Writan.lnk" "$INSTDIR\writan.exe"
  ${EndIf}
  !insertmacro NSIS_HOOK_POSTINSTALL
  ${If} $Restart = 1
    Exec '"$INSTDIR\writan.exe"'
  ${EndIf}
SectionEnd
Section "Uninstall"
  !insertmacro NSIS_HOOK_PREUNINSTALL
  !insertmacro NSIS_HOOK_POSTUNINSTALL
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "${MANUKEY}\Writan"
  Delete "$SMPROGRAMS\Writan.lnk"
  Delete "$DESKTOP\Writan.lnk"
  Delete "$INSTDIR\writan.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
