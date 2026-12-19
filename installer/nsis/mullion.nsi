; Mullion installer (NSIS).
;
; Per-user by design: everything lands under %LOCALAPPDATA% and HKCU, so
; installing, enabling autostart and uninstalling all work without a UAC
; prompt. A tray utility isn't worth an elevation dialog, and a per-user
; install keeps two accounts on one machine from fighting over one copy.
;
; Build with installer/build-installer.sh, which cross-compiles the release
; exe and then runs makensis with the right -D values.

Unicode true

!ifndef VERSION
  !define VERSION "0.3.0"
!endif
!ifndef SOURCE_EXE
  !define SOURCE_EXE "..\..\target\x86_64-pc-windows-gnu\release\mullion.exe"
!endif
!ifndef ICON_FILE
  !define ICON_FILE "..\..\assets\mullion.ico"
!endif
!ifndef OUTFILE
  !define OUTFILE "..\..\dist\Mullion-Setup.exe"
!endif

!define APP_NAME "Mullion"
!define APP_EXE "mullion.exe"
!define PUBLISHER "Mullion"
; Must match autostart::RUN_VALUE_NAME in core/src/autostart.rs - the app's
; Settings checkbox and this installer write the same value, so a mismatch
; would leave two competing autostart entries.
!define RUN_VALUE_NAME "Mullion"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${APP_NAME}"
OutFile "${OUTFILE}"
; Per-user: no elevation, and no "do you want to allow this app to make
; changes" on a utility that only writes to the user's own profile.
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "Software\${APP_NAME}" "InstallDir"
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUnInstDetails show

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "${APP_NAME} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "MIT licensed"

!include "MUI2.nsh"
!include "FileFunc.nsh"

!define MUI_ICON "${ICON_FILE}"
!define MUI_UNICON "${ICON_FILE}"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES

!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Start ${APP_NAME} now"
!define MUI_FINISHPAGE_TEXT "${APP_NAME} lives in the notification area. Click its tray icon to open the panel."
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Stops the running copy so its exe can be replaced. Graceful first: the
; app has no unsaved state, but a clean exit still lets it release its
; single-instance mutex and remove its own tray icon instead of leaving a
; ghost behind until the next taskbar refresh.
!macro CloseRunningApp
  DetailPrint "Closing any running ${APP_NAME}..."
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /IM "${APP_EXE}"'
  Pop $0
  Sleep 1500
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /IM "${APP_EXE}"'
  Pop $0
  Sleep 500
!macroend

Section "${APP_NAME} (required)" SEC_APP
  SectionIn RO

  !insertmacro CloseRunningApp

  SetOutPath "$INSTDIR"
  File "${SOURCE_EXE}"
  File "${ICON_FILE}"

  WriteRegStr HKCU "Software\${APP_NAME}" "InstallDir" "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  ; Add/Remove Programs entry, under HKCU to match the per-user install.
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Start Menu shortcut" SEC_STARTMENU
  CreateShortCut "$SMPROGRAMS\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
SectionEnd

Section "Start automatically when I sign in" SEC_AUTOSTART
  ; Quoted so a path containing a space still launches. The app's Settings
  ; checkbox reads and rewrites this exact value.
  WriteRegStr HKCU "${RUN_KEY}" "${RUN_VALUE_NAME}" '"$INSTDIR\${APP_EXE}"'
SectionEnd

LangString DESC_SEC_APP ${LANG_ENGLISH} "The ${APP_NAME} application. Installs for the current user only, so no administrator prompt is needed."
LangString DESC_SEC_STARTMENU ${LANG_ENGLISH} "Adds ${APP_NAME} to the Start Menu."
LangString DESC_SEC_AUTOSTART ${LANG_ENGLISH} "Launches ${APP_NAME} at sign-in. You can change this later in ${APP_NAME}'s Settings."

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_APP} $(DESC_SEC_APP)
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_STARTMENU} $(DESC_SEC_STARTMENU)
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_AUTOSTART} $(DESC_SEC_AUTOSTART)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  !insertmacro CloseRunningApp

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\mullion.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\${APP_NAME}.lnk"

  DeleteRegValue HKCU "${RUN_KEY}" "${RUN_VALUE_NAME}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "Software\${APP_NAME}"

  ; %APPDATA%\Mullion\config.toml is deliberately left in place - it is the
  ; user's own settings, and a reinstall should find them again. Removing
  ; user data on uninstall without asking is the kind of thing that makes
  ; people distrust an uninstaller.
SectionEnd
