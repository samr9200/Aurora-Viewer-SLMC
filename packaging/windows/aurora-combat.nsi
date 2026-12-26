Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"

Name "Aurora Combat"
Caption "Aurora Combat Setup"
OutFile "${SETUP}"
InstallDir "$LOCALAPPDATA\Programs\Aurora Combat"
InstallDirRegKey HKCU "Software\Aurora Combat\Install" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "Aurora Combat"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${PAYLOAD}\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Aurora Combat"
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File /r "${PAYLOAD}\*"

  ; A disposable installer verification checks the payload without touching
  ; the current user's registry or shortcuts.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/VERIFY" $1
  IfErrors integrate done

  integrate:
    ; Earlier Combat installers used aurora-viewer.exe. Remove only the
    ; old executable belonging to the registered Combat installation.
    ReadRegStr $2 HKCU "Software\Aurora Combat\Install" "InstallDir"
    StrCmp $2 "$INSTDIR" 0 shortcuts
    IfFileExists "$INSTDIR\aurora-viewer.exe" legacy_retry shortcuts
  legacy_retry:
    ClearErrors
    Delete "$INSTDIR\aurora-viewer.exe"
    IfErrors 0 shortcuts
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Close the previous Aurora Combat viewer and retry removing its former executable. Cancel keeps that file, but the new shortcut will launch the updated viewer." /SD IDCANCEL IDRETRY legacy_retry
  shortcuts:
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateDirectory "$SMPROGRAMS\Aurora Combat"
    CreateShortcut "$SMPROGRAMS\Aurora Combat\Aurora Combat.lnk" "$INSTDIR\aurora-combat.exe" "--packaged"
    CreateShortcut "$SMPROGRAMS\Aurora Combat\Uninstall.lnk" "$INSTDIR\Uninstall.exe"
    WriteRegStr HKCU "Software\Aurora Combat\Install" "InstallDir" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AuroraCombat" "DisplayName" "Aurora Combat"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AuroraCombat" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AuroraCombat" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AuroraCombat" "DisplayIcon" "$INSTDIR\aurora-combat.exe"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AuroraCombat" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AuroraCombat" "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AuroraCombat" "NoRepair" 1
  done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  !include "${UNINSTALL_FILES}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Aurora Combat\Aurora Combat.lnk"
  Delete "$SMPROGRAMS\Aurora Combat\Uninstall.lnk"
  RMDir "$SMPROGRAMS\Aurora Combat"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AuroraCombat"
  DeleteRegKey HKCU "Software\Aurora Combat\Install"
SectionEnd
