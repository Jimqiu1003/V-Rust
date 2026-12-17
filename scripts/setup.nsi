Unicode True
!include "MUI2.nsh"
!include "x64.nsh"
!ifndef VERSION
  !error "Pass /DVERSION=<version>"
!endif
!define NAME "V-Rust ${VERSION}"
!define APP "V-Rust-${VERSION}.exe"
!define BIN "..\dist\V-Rust-${VERSION}-win64"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\V-Rust-${VERSION}"
Name "${NAME}"
OutFile "..\dist\V-Rust-${VERSION}-Setup-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\V-Rust\${VERSION}"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 32
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "V-Rust"
VIAddVersionKey FileDescription "V-Rust Studio Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright "V-Rust contributors"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Windows x64 required"
    Abort
  ${EndIf}
  SetRegView 64
  IfFileExists "$INSTDIR\*.*" 0 +3
    MessageBox MB_ICONSTOP "V-Rust ${VERSION} 安装目录已存在。请先卸载此版本或保留原目录后重试。" /SD IDOK
    Abort
FunctionEnd

Section
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  SetOverwrite off
  File "${BIN}\${APP}"
  File "${BIN}\ffmpeg.exe"
  File "${BIN}\ffprobe.exe"
  File "${BIN}\FFmpeg-LICENSE.txt"
  File "${BIN}\README.md"
  File "${BIN}\CHANGELOG.md"
  File "${BIN}\LICENSE-MIT"
  File "${BIN}\LICENSE-APACHE"
  File "${BIN}\THIRD_PARTY_NOTICES.md"
  File /r "${BIN}\docs"
  File "${BIN}\SHA256SUMS.txt"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${APP}"
  WriteRegStr HKCU "${ARP}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" "$INSTDIR\${APP}"
  WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  ClearErrors
  Delete "$INSTDIR\${APP}"
  IfErrors 0 +3
    MessageBox MB_ICONSTOP "请关闭 V-Rust 后重试。" /SD IDOK
    Abort
  Delete "$INSTDIR\ffmpeg.exe"
  Delete "$INSTDIR\ffprobe.exe"
  Delete "$INSTDIR\FFmpeg-LICENSE.txt"
  Delete "$INSTDIR\CHANGELOG.md"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE-MIT"
  Delete "$INSTDIR\LICENSE-APACHE"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
  RMDir /r "$INSTDIR\docs"
  Delete "$INSTDIR\SHA256SUMS.txt"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  DeleteRegKey HKCU "${ARP}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
