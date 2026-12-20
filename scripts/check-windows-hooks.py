#!/usr/bin/env python3
"""Compile installer and uninstaller hooks with the system NSIS, without a Windows build.

The stand-in template below keeps the order of Tauri's own (installer.nsi in tauri-bundler, used by
@tauri-apps/cli 2.13): the hooks are included near the top, before the template declares its
variables and defines SetContext and its other macros. Then come the pages, with the
NSIS_HOOK_PREFINISHPAGE hook between them, then .onInit and un.onInit, then the sections. A hook
that only compiles in another order, such as one that replaces a template macro at the top level,
fails here as it fails in the real build.
"""
from pathlib import Path
import subprocess
import tempfile

hooks = Path(__file__).resolve().parents[1] / "src-tauri/windows/hooks.nsh"
with tempfile.TemporaryDirectory(prefix="writan-nsis-") as directory:
    root = Path(directory)
    source = root / "hooks.nsi"
    # CheckIfAppIsRunning and SetLnkAppUserModelId belong to Tauri's template, not our hooks. Their
    # test substitutes let makensis check our hook code without Tauri's Windows DLLs.
    source.write_text(r'''
Unicode true
!include MUI2.nsh
!include FileFunc.nsh
!include x64.nsh
!include WordFunc.nsh
!include Win\RestartManager.nsh
!include StrFunc.nsh
!define MAINBINARYNAME "writan"
!include "''' + str(hooks) + r'''"
!define INSTALLMODE "currentUser"
!define ARCH "x64"
!define MANUKEY "Software\eliroizman"
!define ERROR_MORE_DATA 234
Var PassiveMode
Var UpdateMode
!macro SetContext
  SetShellVarContext current
!macroend
!macro CheckIfAppIsRunning path name
  DetailPrint "Checking ${path} (${name})"
!macroend
!macro SetLnkAppUserModelId path
  DetailPrint "App ID for ${path}"
!macroend
Name "Writan hook compile check"
OutFile "hooks.exe"
RequestExecutionLevel user
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!ifmacrodef NSIS_HOOK_PREFINISHPAGE
  !insertmacro NSIS_HOOK_PREFINISHPAGE
!endif
!insertmacro MUI_PAGE_FINISH
!define MUI_PAGE_CUSTOMFUNCTION_PRE un.SkipIfPassive
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
Function .onInit
  ${GetParameters} $0
  ${GetOptions} $0 "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  !insertmacro SetContext
FunctionEnd
Section
  StrCpy $UpdateMode 1
  !insertmacro NSIS_HOOK_PREINSTALL
  WriteUninstaller "$INSTDIR\uninstall.exe"
  !insertmacro NSIS_HOOK_POSTINSTALL
SectionEnd
Function un.onInit
  !insertmacro SetContext
FunctionEnd
Section "Uninstall"
  !insertmacro NSIS_HOOK_PREUNINSTALL
  !insertmacro NSIS_HOOK_POSTUNINSTALL
SectionEnd
Function SkipIfPassive
  ${IfThen} $PassiveMode = 1 ${|} Abort ${|}
FunctionEnd
Function un.SkipIfPassive
  ${IfThen} $PassiveMode = 1 ${|} Abort ${|}
FunctionEnd
''')
    subprocess.run(["makensis", "-V2", "-WX", str(source)], cwd=root, check=True)
print("Installer and uninstaller hooks compile.")
