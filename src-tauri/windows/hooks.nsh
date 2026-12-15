; Installer hooks (bundle.windows.nsis.installerHooks in tauri.conf.json).
;
; Comail was renamed Slim Email. Windows tracks an install by its product
; name, so an update from Comail would otherwise leave the old "Comail"
; install (its files, shortcuts and Apps list entry) beside the new one.
; Before installing, run the old uninstaller silently. It removes only the
; program files, shortcuts and registry entries: mail, accounts and settings
; live in %APPDATA% and %LOCALAPPDATA%\com.deanoss.comail, which it deletes
; only when someone ticks "Delete the application data" in its window, and a
; silent run shows no window.
;
; It also deletes the "Start at sign-in" entry, which the app still stores
; under the name "Comail" (see lib.rs), so put that back afterwards, pointing
; at the new install.
;
; And it deletes the Comail shortcuts, while an update (/UPDATE, how the app
; installs its updates) creates none: Tauri's installer expects them to be
; there already. So after installing, add the Start menu shortcut when it's
; missing (Windows also needs it to show the app's notifications), and the
; desktop one when Comail had it. Updates from 0.2.68, which removed the
; Comail shortcut without adding one, get theirs back too.

Var OldComailRun
Var OldComailUninstaller
Var OldComailDir
Var OldComailDesktop

!macro NSIS_HOOK_PREINSTALL
  StrCpy $OldComailRun ""
  StrCpy $OldComailUninstaller ""
  StrCpy $OldComailDir ""
  StrCpy $OldComailDesktop ""
  ReadRegStr $OldComailUninstaller HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Comail" "UninstallString"
  ReadRegStr $OldComailDir HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Comail" "InstallLocation"
  ${If} $OldComailUninstaller != ""
    ReadRegStr $OldComailRun HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Comail"
    ; Both values are stored in quotes.
    ${WordReplace} $OldComailUninstaller '"' '' '+' $OldComailUninstaller
    ${WordReplace} $OldComailDir '"' '' '+' $OldComailDir
    ${If} ${FileExists} "$DESKTOP\Comail.lnk"
      StrCpy $OldComailDesktop "1"
    ${EndIf}
    ${If} ${FileExists} $OldComailUninstaller
      DetailPrint "Removing the old Comail install from $OldComailDir"
      ; _?= runs it in place and waits for it to finish.
      ExecWait '"$OldComailUninstaller" /S _?=$OldComailDir'
      Delete $OldComailUninstaller
      RMDir $OldComailDir
    ${EndIf}
    ; In case the uninstaller was missing or left them behind.
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Comail"
    DeleteRegKey HKCU "${MANUKEY}\Comail"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ${If} $OldComailRun != ""
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Comail" '"$INSTDIR\${MAINBINARYNAME}.exe" --autostart'
  ${EndIf}

  ${If} $NoShortcutMode <> 1
    !if "${STARTMENUFOLDER}" != ""
      ${IfNot} ${FileExists} "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
        CreateDirectory "$SMPROGRAMS\$AppStartMenuFolder"
        CreateShortcut "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
        !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      ${EndIf}
    !else
      ${IfNot} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}.lnk"
        CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
        !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      ${EndIf}
    !endif
    ${If} $OldComailDesktop == "1"
    ${AndIfNot} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
      CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}
!macroend
