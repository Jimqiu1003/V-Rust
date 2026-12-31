Unicode True
!include "MUI2.nsh"
!include "x64.nsh"
!ifndef VERSION
  !error "Pass /DVERSION=<version>"
!endif
!define NAME "V-Rust ${VERSION}"
!define APP "V-Rust-${VERSION}.exe"
!ifndef DIST_DIR
  !define DIST_DIR "..\dist"
!endif
!define BIN "${DIST_DIR}\V-Rust-${VERSION}-win64"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\V-Rust-${VERSION}"
Name "${NAME}"
OutFile "${DIST_DIR}\V-Rust-${VERSION}-Setup-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\V-Rust\${VERSION}"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 32
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "V-Rust"
VIAddVersionKey FileDescription "V-Rust Studio Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright "V-Rust contributors"
!define MUI_ICON "..\docs\assets\vrust.ico"
!define MUI_UNICON "..\docs\assets\vrust.ico"
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE CheckFolder
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(DesktopLink)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopShortcut
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

LangString DesktopLink ${LANG_SIMPCHINESE} "创建桌面快捷方式"
LangString DesktopLink ${LANG_ENGLISH} "Create a desktop shortcut"
LangString Used ${LANG_SIMPCHINESE} "请选择一个新的或空的文件夹。"
LangString Used ${LANG_ENGLISH} "Choose a new or empty folder."

Function DesktopShortcut
  SetShellVarContext current
  CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${APP}" "" "$INSTDIR\${APP}" 0
FunctionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Windows x64 required"
    Abort
  ${EndIf}
  SetRegView 64
  ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
  StrCmp $0 "" +4
  IfFileExists "$0\${APP}" 0 +3
    MessageBox MB_ICONSTOP "${NAME} → $0\Uninstall.exe" /SD IDOK
    Abort
FunctionEnd

Function CheckFolder
  ClearErrors
  FindFirst $0 $1 "$INSTDIR\*"
  IfErrors empty
  loop:
    StrCmp $1 "" done
    StrCmp $1 "." next
    StrCmp $1 ".." next
    FindClose $0
    MessageBox MB_ICONSTOP "$(Used)" /SD IDOK
    Abort
  next:
    FindNext $0 $1
    Goto loop
  done:
    FindClose $0
  empty:
    ClearErrors
FunctionEnd

Section
  Call CheckFolder
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  IfErrors 0 +3
    MessageBox MB_ICONSTOP "$INSTDIR" /SD IDOK
    Abort
  SetOverwrite off
  File "${BIN}\${APP}"
  File "${BIN}\ffmpeg.exe"
  File "${BIN}\ffprobe.exe"
!ifdef SHARED_MEDIA
  File "${BIN}\avcodec-63.dll"
  File "${BIN}\avdevice-63.dll"
  File "${BIN}\avfilter-12.dll"
  File "${BIN}\avformat-63.dll"
  File "${BIN}\avutil-61.dll"
  File "${BIN}\swresample-7.dll"
  File "${BIN}\swscale-10.dll"
!endif
  File "${BIN}\FFmpeg-LICENSE.txt"
  File "${BIN}\README.md"
  File "${BIN}\README.en.md"
  File "${BIN}\CONTRIBUTING.md"
  File "${BIN}\SECURITY.md"
  File "${BIN}\CHANGELOG.md"
  File "${BIN}\LICENSE-MIT"
  File "${BIN}\LICENSE-APACHE"
  File "${BIN}\THIRD_PARTY_NOTICES.md"
  File /r "${BIN}\docs"
  File "${BIN}\SHA256SUMS.txt"
  IfErrors 0 +2
    Abort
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
!ifdef SHARED_MEDIA
  Delete "$INSTDIR\avcodec-63.dll"
  Delete "$INSTDIR\avdevice-63.dll"
  Delete "$INSTDIR\avfilter-12.dll"
  Delete "$INSTDIR\avformat-63.dll"
  Delete "$INSTDIR\avutil-61.dll"
  Delete "$INSTDIR\swresample-7.dll"
  Delete "$INSTDIR\swscale-10.dll"
!endif
  Delete "$INSTDIR\FFmpeg-LICENSE.txt"
  Delete "$INSTDIR\CHANGELOG.md"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\README.en.md"
  Delete "$INSTDIR\CONTRIBUTING.md"
  Delete "$INSTDIR\SECURITY.md"
  Delete "$INSTDIR\LICENSE-MIT"
  Delete "$INSTDIR\LICENSE-APACHE"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
  Delete "$INSTDIR\docs\HALL.md"
  Delete "$INSTDIR\docs\ARCHITECTURE.md"
  Delete "$INSTDIR\docs\LITE.md"
  Delete "$INSTDIR\docs\ROADMAP.md"
  Delete "$INSTDIR\docs\Live-Show.html"
  Delete "$INSTDIR\docs\OPERATOR.md"
  Delete "$INSTDIR\docs\PRESENTATIONS.md"
  Delete "$INSTDIR\docs\COMPARISON.md"
  Delete "$INSTDIR\docs\TESTING.md"
  Delete "$INSTDIR\docs\releases\0.18.9.md"
  Delete "$INSTDIR\docs\releases\0.19.0.md"
  Delete "$INSTDIR\docs\releases\0.19.1.md"
  Delete "$INSTDIR\docs\PROJECTS.md"
  Delete "$INSTDIR\docs\project-v1.schema.json"
  Delete "$INSTDIR\docs\releases\${VERSION}.md"
  Delete "$INSTDIR\docs\assets\screenshot.png"
  Delete "$INSTDIR\docs\assets\console-en.png"
  Delete "$INSTDIR\docs\assets\controls-zh.png"
  Delete "$INSTDIR\docs\assets\controls-en.png"
  Delete "$INSTDIR\docs\assets\banner.svg"
  RMDir "$INSTDIR\docs\assets"
  RMDir "$INSTDIR\docs\releases"
  RMDir "$INSTDIR\docs"
  Delete "$DESKTOP\${NAME}.lnk"
  Delete "$INSTDIR\SHA256SUMS.txt"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  DeleteRegKey HKCU "${ARP}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
