; Windows installer of Jabberwrite, for the current user only.
;
; A template for cargo-packager, which fills in the placeholders and runs makensis (see
; [package.metadata.packager] in Cargo.toml). Based on the default template of cargo-packager
; (Apache-2.0 OR MIT, Copyright Tauri Programme and CrabNebula Ltd.), reduced to what
; Jabberwrite needs. Registry keys and folders are those of the installers up to 0.1.x, so that
; this one updates their installations.
;
; Options:
;   /S       silent
;   /P       passive: shows the progress, asks nothing
;   /R       start Jabberwrite afterwards (with /S or /P)
;   /NS      create no shortcuts (with /S or /P)
;   /UPDATE  started by Jabberwrite's own updater: wait until it has ended, keep the shortcuts

Unicode true
SetCompressor /SOLID lzma
ManifestDPIAware true

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh

!define PRODUCT "{{product_name}}"
!define VERSION "{{version}}"
!define PUBLISHER "{{manufacturer}}"
!define COPYRIGHT "{{copyright}}"
!define EXE "{{main_binary_name}}.exe"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
; "github" comes from the identifier; the installers up to 0.1.x used it as the publisher.
!define PRODUCT_KEY "Software\github\${PRODUCT}"
; Written by "Start Jabberwrite when I log in" (src/autostart.rs).
!define AUTOSTART_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define APPROVED_KEY "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"

Name "${PRODUCT}"
BrandingText "${COPYRIGHT}"
OutFile "{{out_file}}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\${PRODUCT}"
InstallDirRegKey HKCU "${PRODUCT_KEY}" ""

VIProductVersion "{{version_with_build}}"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "{{short_description}}"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

{{#if additional_plugins_path}}
!addplugindir "{{additional_plugins_path}}"
{{/if}}

Var Passive ; 1 with /P
Var Update ; 1 with /UPDATE

!define MUI_ICON "{{installer_icon}}"
!define MUI_UNICON "{{installer_icon}}"

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_LICENSE "{{license}}"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_NOAUTOCLOSE
; The "readme" check box of the page.
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateDesktopShortcut
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Sets VAR to 1 if FLAG was given, else to 0.
!macro ReadFlag FLAG VAR
  ClearErrors
  ${GetOptions} $CMDLINE "${FLAG}" ${VAR}
  ${If} ${Errors}
    StrCpy ${VAR} 0
  ${Else}
    StrCpy ${VAR} 1
  ${EndIf}
!macroend

Function .onInit
  !insertmacro ReadFlag "/P" $Passive
  !insertmacro ReadFlag "/UPDATE" $Update
FunctionEnd

Function SkipIfPassive
  ${If} $Passive = 1
    Abort
  ${EndIf}
FunctionEnd

; Close Jabberwrite, which keeps its files locked. Asks first, unless silent or passive.
!macro CloseApp
  nsis_tauri_utils::FindProcess "${EXE}"
  Pop $R0
  ${If} $R0 = 0
    ${IfNot} ${Silent}
    ${AndIf} $Passive <> 1
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "${PRODUCT} is running. Click OK to close it." IDOK +2
        Abort "${PRODUCT} is running. Please close it and try again."
    ${EndIf}
    nsis_tauri_utils::KillProcess "${EXE}"
    Pop $R0
    Sleep 500
    ${If} $R0 <> 0
      SetErrorLevel 1
      Abort "${PRODUCT} could not be closed. Please close it and try again."
    ${EndIf}
  ${EndIf}
!macroend

Section Install
  ; The updater starts this installer and then ends Jabberwrite, which may still be shutting
  ; down. A process that is already ending cannot be killed, so wait (up to 10 s) until its
  ; file is no longer locked.
  ${If} $Update = 1
  ${AndIf} ${FileExists} "$INSTDIR\${EXE}"
    ${ForEach} $R9 1 40 + 1
      ClearErrors
      FileOpen $R8 "$INSTDIR\${EXE}" a
      ${IfNot} ${Errors}
        FileClose $R8
        ${ExitFor}
      ${EndIf}
      Sleep 250
    ${Next}
  ${EndIf}
  !insertmacro CloseApp

  SetOutPath $INSTDIR
  File "/oname=${EXE}" "{{main_binary_path}}"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${PRODUCT_KEY}" "" $INSTDIR
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$\"$INSTDIR\${EXE}$\""
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" "$\"$INSTDIR\uninstall.exe$\" /S"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" {{estimated_size}}

  !insertmacro ReadFlag "/NS" $R0
  ${If} $Update <> 1
  ${AndIf} $R0 <> 1
    Call CreateStartMenuShortcut
    ; Otherwise the last page offers it.
    ${If} ${Silent}
    ${OrIf} $Passive = 1
      Call CreateDesktopShortcut
    ${EndIf}
  ${EndIf}

  ${If} $Passive = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

Function .onInstSuccess
  !insertmacro ReadFlag "/R" $R0
  ${If} $R0 = 1
    ${If} ${Silent}
    ${OrIf} $Passive = 1
      Exec '"$INSTDIR\${EXE}"'
    ${EndIf}
  ${EndIf}
FunctionEnd

Function CreateDesktopShortcut
  CreateShortcut "$DESKTOP\${PRODUCT}.lnk" "$INSTDIR\${EXE}"
FunctionEnd

Function CreateStartMenuShortcut
  CreateShortcut "$SMPROGRAMS\${PRODUCT}.lnk" "$INSTDIR\${EXE}"
FunctionEnd

Section Uninstall
  !insertmacro CloseApp

  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$DESKTOP\${PRODUCT}.lnk"
  Delete "$SMPROGRAMS\${PRODUCT}.lnk"
  ; Where older installers may have put it.
  Delete "$SMPROGRAMS\${PRODUCT}\${PRODUCT}.lnk"
  RMDir "$SMPROGRAMS\${PRODUCT}"

  DeleteRegValue HKCU "${AUTOSTART_KEY}" "${PRODUCT}"
  DeleteRegValue HKCU "${APPROVED_KEY}" "${PRODUCT}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${PRODUCT_KEY}"
  DeleteRegKey /ifempty HKCU "Software\github"
SectionEnd
