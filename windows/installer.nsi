; The installer for Windows, for one user and without administrator rights. The release workflow builds it, on Linux:
; makensis -DVERSION=0.1.0 -DFILES=/folder/with/Heartwood.exe -DOUT=/folder/Heartwood-setup.exe windows/installer.nsi
; It turns to the folder of this file, so the two paths have to be absolute.

Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma
Name "Heartwood"
OutFile "${OUT}"
; always here, because src/extension.js looks here
InstallDir "$LOCALAPPDATA\Programs\Heartwood"
BrandingText "Heartwood ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "Heartwood"
VIAddVersionKey FileDescription "Installs Heartwood"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright "aegis-dev"

!include MUI2.nsh
!define MUI_ICON "../icons/icon.ico"
!define MUI_UNICON "../icons/icon.ico"
!define MUI_WELCOMEPAGE_TEXT "This installs Heartwood ${VERSION} for you, in $INSTDIR, and adds it to the Start menu. An older version is replaced. Your family trees and settings stay as they are."
!define MUI_FINISHPAGE_RUN "$INSTDIR\Heartwood.exe"
!define MUI_FINISHPAGE_TEXT "Heartwood is installed. If it was open, or an AI app such as Claude was using it, close them completely and start them again to work with this version."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Heartwood"

Section
  SetOutPath "$INSTDIR"
  ; Windows does not replace a program that is running, which the Claude app keeps it doing, but it can be renamed.
  ; It goes away with the next update.
  Delete "$INSTDIR\*.old"
  GetTempFileName $0 "$INSTDIR"
  Delete "$0"
  Rename "$INSTDIR\Heartwood.exe" "$0.old"
  Delete "$0.old"
  File "${FILES}/Heartwood.exe"
  File "${FILES}/LICENSE.txt"
  File "${FILES}/LICENSES.txt"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Heartwood.lnk" "$INSTDIR\Heartwood.exe"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Heartwood"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\Heartwood.exe"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "aegis-dev"
  WriteRegStr HKCU "${UNINSTALL}" "URLInfoAbout" "https://github.com/aegis-dev/heartwood"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  SectionGetSize 0 $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

; Trees, settings and the local data stay
Section Uninstall
  again:
  ClearErrors
  Delete "$INSTDIR\*.old"
  Delete "$INSTDIR\Heartwood.exe"
  IfErrors 0 free
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Heartwood is still running. Close it, and quit AI apps that use it, such as Claude. Then try again." /SD IDCANCEL IDRETRY again
  SetErrorLevel 1
  Abort "Heartwood is still running."
  free:
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\LICENSES.txt"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "$SMPROGRAMS\Heartwood.lnk"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINSTALL}"
SectionEnd
