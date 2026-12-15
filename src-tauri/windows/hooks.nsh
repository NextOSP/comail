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

Var OldComailRun
Var OldComailUninstaller
Var OldComailDir

!macro NSIS_HOOK_PREINSTALL
  StrCpy $OldComailRun ""
  StrCpy $OldComailUninstaller ""
  StrCpy $OldComailDir ""
  ReadRegStr $OldComailUninstaller HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Comail" "UninstallString"
  ReadRegStr $OldComailDir HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Comail" "InstallLocation"
  ${If} $OldComailUninstaller != ""
    ReadRegStr $OldComailRun HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Comail"
    ; Both values are stored in quotes.
    ${WordReplace} $OldComailUninstaller '"' '' '+' $OldComailUninstaller
    ${WordReplace} $OldComailDir '"' '' '+' $OldComailDir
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
!macroend
