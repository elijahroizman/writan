; The Windows installer and uninstaller both stop if they cannot close Writan.
; Tauri's template asks Restart Manager to shut down whatever has
; $INSTDIR\${MAINBINARYNAME}.exe open, and aborts when that call fails:
; "Failed to kill Writan. Please close it first then try again".
;
; An update starts this installer and then exits the running app with
; process::exit. Restart Manager cannot shut down a process that is already
; exiting, so the update aborts. The same check aborts an uninstall while
; Writan is open. See tauri-apps/tauri#16277 and #12309.
;
; Wait until that file is free. If it is still in use, end the process that
; has it open and wait again. A normal install, with Writan open and no
; update in progress, still asks before closing it.

!macro StopInstalledWorkspace
  ; The path is passed through the environment so a quote or space in the
  ; user name cannot break the PowerShell command.
  System::Call 'kernel32::SetEnvironmentVariable(t "WORKSPACE_INSTALL_EXE", t "$INSTDIR\${MAINBINARYNAME}.exe")'
  System::Call 'kernel32::SetEnvironmentVariable(t "WORKSPACE_LEGACY_EXE", t "$INSTDIR\Workspace.exe")'
  nsExec::Exec '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -WindowStyle Hidden -Command "Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -eq $$env:WORKSPACE_INSTALL_EXE -or $$_.ExecutablePath -eq $$env:WORKSPACE_LEGACY_EXE } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"'
  Pop $1
  System::Call 'kernel32::SetEnvironmentVariable(t "WORKSPACE_INSTALL_EXE", p0)'
  System::Call 'kernel32::SetEnvironmentVariable(t "WORKSPACE_LEGACY_EXE", p0)'
!macroend

; mode "grace": an update. Give the app a moment to finish exiting, then end it.
; mode "now": an uninstall. End it on the first check.
!macro CloseInstalledWorkspace unique mode message
  Push $0
  Push $1
  Push $2
  Push $3
  Push $R7
  Push $R8
  Push $R9
  StrCpy $R9 0
  StrCpy $R7 0
  ws_wait_${unique}:
    StrCpy $0 0
    !insertmacro RestartManager_StartSession $R8
    ${If} $R8 == ""
      ${If} $R7 = 0
        DetailPrint "${message}"
        StrCpy $R7 1
        !insertmacro StopInstalledWorkspace
      ${EndIf}
      Goto ws_done_${unique}
    ${EndIf}
    ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro RestartManager_RegisterFile $R8 "$INSTDIR\${MAINBINARYNAME}.exe"
    ${EndIf}
    ${If} ${FileExists} "$INSTDIR\Workspace.exe"
      !insertmacro RestartManager_RegisterFile $R8 "$INSTDIR\Workspace.exe"
    ${EndIf}
    ${If} $0 = 0
      ; ERROR_MORE_DATA means some process still has the installed exe open.
      System::Call 'RSTRTMGR::RmGetList(p R8, *i .r1, *i .r2, p 0, *i .r3) i .r0'
    ${EndIf}
    !insertmacro RestartManager_EndSession $R8
    ${If} $0 != ${ERROR_MORE_DATA}
      Goto ws_done_${unique}
    ${EndIf}
    ${If} $R9 >= 80
      Goto ws_done_${unique}
    ${EndIf}
    ${If} $R9 = 0
      DetailPrint "${message}"
    ${EndIf}
    IntOp $0 $R9 % 8
    ${If} $0 = 0
      !if "${mode}" == "grace"
        ${If} $R9 > 0
          !insertmacro StopInstalledWorkspace
        ${EndIf}
      !else
        !insertmacro StopInstalledWorkspace
      !endif
    ${EndIf}
    Sleep 250
    IntOp $R9 $R9 + 1
    Goto ws_wait_${unique}
  ws_done_${unique}:
  Pop $R9
  Pop $R8
  Pop $R7
  Pop $3
  Pop $2
  Pop $1
  Pop $0
!macroend

;; The `writan` command (src-tauri/src/command.rs): bin\writan.cmd runs the
; executable. The folder holds only the script, so `writan` in a terminal finds
; it and not the executable, which a terminal wouldn't wait for. The script
; waits for subcommands, which print to the terminal, and doesn't wait for the
; app it opens.
!macro WriteWritanCommand
  CreateDirectory "$INSTDIR\bin"
  FileOpen $0 "$INSTDIR\bin\writan.cmd" w
  FileWrite $0 "@echo off$\r$\n"
  FileWrite $0 "rem Installed by Writan. Runs Writan's writan command.$\r$\n"
  FileWrite $0 "set $\"WRITAN_EXE=%~dp0..\${MAINBINARYNAME}.exe$\"$\r$\n"
  FileWrite $0 "for %%c in (mcp status serve pair check render -h --help -v --version) do if $\"%~1$\"==$\"%%c$\" goto wait$\r$\n"
  FileWrite $0 "start $\"$\" $\"%WRITAN_EXE%$\" %*$\r$\n"
  FileWrite $0 "exit /b$\r$\n"
  FileWrite $0 ":wait$\r$\n"
  FileWrite $0 "$\"%WRITAN_EXE%$\" %*$\r$\n"
  FileWrite $0 "exit /b %errorlevel%$\r$\n"
  FileClose $0
  ; Add the folder to the user's PATH once. The registry value keeps its
  ; unexpanded entries, like %USERPROFILE%.
  System::Call 'kernel32::SetEnvironmentVariable(t "WRITAN_BIN_DIR", t "$INSTDIR\bin")'
  nsExec::Exec '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -WindowStyle Hidden -Command "$$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey(\"Environment\"); $$p = [string]$$k.GetValue(\"Path\", \"\", \"DoNotExpandEnvironmentNames\"); $$kind = if ($$p) { $$k.GetValueKind(\"Path\") } else { \"ExpandString\" }; $$parts = $$p -split \";\"; if ($$parts -notcontains $$env:WRITAN_BIN_DIR) { $$k.SetValue(\"Path\", ($$p.TrimEnd(\";\") + \";\" + $$env:WRITAN_BIN_DIR).TrimStart(\";\"), $$kind); exit 3 }"'
  Pop $1
  ; 3: the folder wasn't on the PATH, and now is.
  ${If} $1 == 3
    WriteRegStr HKCU "Software\Writan" "AddedToPath" "$INSTDIR\bin"
  ${EndIf}
  System::Call 'kernel32::SetEnvironmentVariable(t "WRITAN_BIN_DIR", p0)'
  ; New terminals pick up the PATH.
  SendMessage 0xFFFF 0x001A 0 "STR:Environment" /TIMEOUT=5000
!macroend

!macro RemoveWritanCommand
  ; Only an entry the installer added, so a PATH entry the person made stays.
  ReadRegStr $2 HKCU "Software\Writan" "AddedToPath"
  ${If} $2 == "$INSTDIR\bin"
  System::Call 'kernel32::SetEnvironmentVariable(t "WRITAN_BIN_DIR", t "$INSTDIR\bin")'
  nsExec::Exec '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -WindowStyle Hidden -Command "$$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey(\"Environment\"); $$p = [string]$$k.GetValue(\"Path\", \"\", \"DoNotExpandEnvironmentNames\"); $$kind = if ($$p) { $$k.GetValueKind(\"Path\") } else { \"ExpandString\" }; $$parts = $$p -split \";\"; if ($$parts -contains $$env:WRITAN_BIN_DIR) { $$k.SetValue(\"Path\", (@($$parts | Where-Object { $$_ -ne $$env:WRITAN_BIN_DIR })) -join \";\", $$kind) }"'
  Pop $1
  System::Call 'kernel32::SetEnvironmentVariable(t "WRITAN_BIN_DIR", p0)'
  DeleteRegValue HKCU "Software\Writan" "AddedToPath"
  SendMessage 0xFFFF 0x001A 0 "STR:Environment" /TIMEOUT=5000
  ${EndIf}
  Delete "$INSTDIR\bin\writan.cmd"
  RMDir "$INSTDIR\bin"
!macroend

;; File Explorer's right-click menu (src-tauri/src/services.rs): Open in Writan on the file types
; Writan opens and on folders, and Open as Word document in Writan on a PDF. Windows 11 lists them
; under Show more options. Each runs the executable, which hands the file to the running copy or
; starts Writan. The verbs sit under SystemFileAssociations, so they stay whichever app opens the
; type by default.
!define WRITAN_VERBS "Software\Classes\SystemFileAssociations"

!macro WritanTypes macro
  !insertmacro ${macro} ".docx"
  !insertmacro ${macro} ".docm"
  !insertmacro ${macro} ".dotx"
  !insertmacro ${macro} ".dotm"
  !insertmacro ${macro} ".doc"
  !insertmacro ${macro} ".rtf"
  !insertmacro ${macro} ".odt"
  !insertmacro ${macro} ".pptx"
  !insertmacro ${macro} ".ppt"
  !insertmacro ${macro} ".pptm"
  !insertmacro ${macro} ".ppsx"
  !insertmacro ${macro} ".ppsm"
  !insertmacro ${macro} ".potx"
  !insertmacro ${macro} ".potm"
  !insertmacro ${macro} ".odp"
  !insertmacro ${macro} ".xlsx"
  !insertmacro ${macro} ".xlsm"
  !insertmacro ${macro} ".xltx"
  !insertmacro ${macro} ".xltm"
  !insertmacro ${macro} ".xls"
  !insertmacro ${macro} ".xlsb"
  !insertmacro ${macro} ".ods"
  !insertmacro ${macro} ".csv"
  !insertmacro ${macro} ".tsv"
  !insertmacro ${macro} ".pdf"
  !insertmacro ${macro} ".md"
  !insertmacro ${macro} ".markdown"
  !insertmacro ${macro} ".txt"
  !insertmacro ${macro} ".tex"
  !insertmacro ${macro} ".png"
  !insertmacro ${macro} ".jpg"
  !insertmacro ${macro} ".jpeg"
  !insertmacro ${macro} ".heic"
  !insertmacro ${macro} ".heif"
  !insertmacro ${macro} ".webp"
  !insertmacro ${macro} ".avif"
  !insertmacro ${macro} ".gif"
  !insertmacro ${macro} ".bmp"
  !insertmacro ${macro} ".tif"
  !insertmacro ${macro} ".tiff"
  !insertmacro ${macro} ".ico"
  !insertmacro ${macro} ".svg"
  !insertmacro ${macro} ".emf"
  !insertmacro ${macro} ".wmf"
!macroend

!macro WriteWritanVerb key label args
  WriteRegStr HKCU "${key}" "MUIVerb" "${label}"
  WriteRegStr HKCU "${key}" "Icon" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "${key}\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" ${args}'
!macroend

!macro WriteWritanOpenVerb ext
  !insertmacro WriteWritanVerb "${WRITAN_VERBS}\${ext}\shell\Writan.Open" "Open in Writan" '-- "%1"'
!macroend

!macro RemoveWritanOpenVerb ext
  DeleteRegKey HKCU "${WRITAN_VERBS}\${ext}\shell\Writan.Open"
!macroend

!macro WriteWritanMenus
  !insertmacro WritanTypes WriteWritanOpenVerb
  !insertmacro WriteWritanVerb "${WRITAN_VERBS}\.pdf\shell\Writan.OpenAsWord" "Open as Word document in Writan" '--as docx -- "%1"'
  !insertmacro WriteWritanVerb "Software\Classes\Directory\shell\Writan.Open" "Open in Writan" '-- "%1"'
  ; Right-clicking the empty part of a folder's window opens that folder.
  !insertmacro WriteWritanVerb "Software\Classes\Directory\Background\shell\Writan.Open" "Open in Writan" '-- "%V"'
!macroend

!macro RemoveWritanMenus
  !insertmacro WritanTypes RemoveWritanOpenVerb
  DeleteRegKey HKCU "${WRITAN_VERBS}\.pdf\shell\Writan.OpenAsWord"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\Writan.Open"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\Writan.Open"
!macroend

; One click, as in other apps' installers: opening the installer installs Writan
; with only a progress window and then opens it. Tauri's template has this as
; its passive mode, /P, which the updater uses, and reads /P into $PassiveMode in
; .onInit. The template includes this file before it declares $PassiveMode or
; defines its own macros, so this can't replace one of them. MUI2 calls
; WritanOneClick from .onGUIInit instead, after .onInit and before the first
; page, and it makes every install passive. A silent install has no GUI and stays
; silent. The uninstaller has its own GUI init, so a manual uninstall keeps its
; pages.
!define MUI_CUSTOMFUNCTION_GUIINIT WritanOneClick

; The template inserts this hook between its pages, after it declares
; $PassiveMode, which WritanOneClick sets.
!macro NSIS_HOOK_PREFINISHPAGE
  Function WritanOneClick
    StrCpy $PassiveMode 1
  FunctionEnd
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; 0.9.x used a product-name registry key. Keep that install's directory,
  ; including custom locations. Reset the output path too: Tauri set it before
  ; calling this hook. Do not run the old uninstaller or touch WebView/app data.
  ReadRegStr $0 HKCU "${MANUKEY}\Workspace" ""
  ${If} $0 != ""
  ${AndIf} ${FileExists} "$0\Workspace.exe"
    StrCpy $INSTDIR $0
    SetOutPath $INSTDIR
  ${EndIf}
  ; Every install but a silent one is passive (WritanOneClick above), with no
  ; "close it?" question: it closes Writan and opens it again at the end.
  ${If} $UpdateMode = 1
  ${OrIf} $PassiveMode = 1
  ${OrIf} ${Silent}
    !insertmacro CloseInstalledWorkspace "inst" "grace" "Waiting for Writan to close..."
  ${EndIf}
  ; The template checks the new executable after this hook. Check the old
  ; executable too, after the update's exit grace period, so a process that
  ; could not be stopped cannot leave a live legacy binary behind.
  ${If} ${FileExists} "$INSTDIR\Workspace.exe"
    !insertmacro CheckIfAppIsRunning "$INSTDIR\Workspace.exe" "Writan"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Only retire the old registration after the new executable, uninstaller and
  ; Writan registration have been written successfully in the same directory.
  ReadRegStr $0 HKCU "${MANUKEY}\Workspace" ""
  ${If} $0 == $INSTDIR
    Delete "$INSTDIR\Workspace.exe"
    ; Tauri skips creating shortcuts under /UPDATE. Replace each legacy
    ; shortcut explicitly, while respecting a user who removed theirs.
    ${If} ${FileExists} "$SMPROGRAMS\Workspace.lnk"
      CreateShortcut "$SMPROGRAMS\Writan.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\Writan.lnk"
    ${EndIf}
    ${If} ${FileExists} "$DESKTOP\Workspace.lnk"
      CreateShortcut "$DESKTOP\Writan.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$DESKTOP\Writan.lnk"
    ${EndIf}
    Delete "$SMPROGRAMS\Workspace.lnk"
    Delete "$DESKTOP\Workspace.lnk"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Workspace"
    DeleteRegKey HKCU "${MANUKEY}\Workspace"
  ${EndIf}
  ; Publish the new Default Apps page immediately, including for existing users.
  WriteRegStr HKCU "Software\Writan\Capabilities" "ApplicationName" "Writan"
  WriteRegStr HKCU "Software\Writan\Capabilities" "ApplicationDescription" "Word, PowerPoint, Excel, PDF, Markdown and text files in one tabbed window"
  ; The ProgIDs are the unchanged file-association names, not the product name.
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".docx" "Word Document"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".docm" "Word Macro-Enabled Document"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".dotx" "Word Template"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".dotm" "Word Macro-Enabled Template"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".doc" "Word 97-2003 Document"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".rtf" "Rich Text Document"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".odt" "OpenDocument Text"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".pptx" "PowerPoint Presentation"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".ppt" "PowerPoint Presentation"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".pptm" "PowerPoint Macro-Enabled Presentation"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".ppsx" "PowerPoint Slide Show"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".ppsm" "PowerPoint Macro-Enabled Slide Show"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".potx" "PowerPoint Template"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".potm" "PowerPoint Macro-Enabled Template"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".odp" "OpenDocument Presentation"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".xlsx" "Excel Workbook"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".xlsm" "Excel Macro-Enabled Workbook"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".xltx" "Excel Template"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".xltm" "Excel Macro-Enabled Template"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".xls" "Excel 97-2003 Workbook"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".xlsb" "Excel Binary Workbook"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".ods" "OpenDocument Spreadsheet"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".csv" "CSV File"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".pdf" "PDF Document"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".md" "Markdown Document"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".markdown" "Markdown Document"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".txt" "Plain Text Document"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".tex" "LaTeX Document"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".png" "PNG Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".jpg" "JPEG Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".jpeg" "JPEG Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".heic" "HEIC Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".heif" "HEIF Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".webp" "WebP Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".avif" "AVIF Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".gif" "GIF Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".bmp" "BMP Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".tif" "TIFF Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".tiff" "TIFF Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".ico" "Icon"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".svg" "SVG Image"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".emf" "EMF Drawing"
  WriteRegStr HKCU "Software\Writan\Capabilities\FileAssociations" ".wmf" "WMF Drawing"
  WriteRegStr HKCU "Software\RegisteredApplications" "Writan" "Software\Writan\Capabilities"
  DeleteRegValue HKCU "Software\RegisteredApplications" "Workspace"
  DeleteRegKey HKCU "Software\Workspace\Capabilities"
  !insertmacro WriteWritanCommand
  !insertmacro WriteWritanMenus
  ; Restore only services allowed to run while Writan is closed.
  Exec '"$INSTDIR\${MAINBINARYNAME}.exe" mcp --login'
  ; A one-click install opens Writan when it's done. An update reopens it
  ; itself (/R), and a silent install leaves it closed.
  ${IfNot} ${Silent}
  ${AndIf} $UpdateMode <> 1
    Exec '"$INSTDIR\${MAINBINARYNAME}.exe"'
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro CloseInstalledWorkspace "uninst" "now" "Closing Writan..."
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  !insertmacro RemoveWritanCommand
  !insertmacro RemoveWritanMenus
  DeleteRegValue HKCU "Software\RegisteredApplications" "Writan"
  DeleteRegKey HKCU "Software\Writan\Capabilities"
!macroend
