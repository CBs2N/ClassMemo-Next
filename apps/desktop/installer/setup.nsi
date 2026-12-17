; 班级平台桌面端安装程序（NSIS / MUI2）
; 编译：makensis.exe setup.nsi （由 build-desktop.ps1 调用）

!include "MUI2.nsh"

!define APPNAME "班级平台"
!define APPVERSION "3.6.33"
!define APPEXE "ClassMemo.exe"
!define REGAPP "Software\ClassMemo"
!define REGUNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\ClassMemo"
!define APPDATA_DIR "com.cbs2n.classmemo.desktop"

Name "${APPNAME} ${APPVERSION}"
OutFile "..\dist\ClassMemo-Setup-${APPVERSION}.exe"
InstallDir "$LOCALAPPDATA\Programs\ClassMemo"
InstallDirRegKey HKCU "${REGAPP}" "InstallDir"
RequestExecutionLevel user
Unicode true
SetCompressor zlib

!define MUI_ABORTWARNING
!define MUI_ICON "..\src-tauri\icons\icon.ico"
!define MUI_UNICON "..\src-tauri\icons\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APPEXE}"
!define MUI_FINISHPAGE_RUN_TEXT "立即运行班级平台"
!define MUI_COMPONENTSPAGE_NODESC

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"

Var OldInstallDir

Function RemoveOldInstallation
  StrCpy $OldInstallDir ""
  ReadRegStr $R0 HKCU "${REGAPP}" "InstallDir"
  StrCmp $R0 "" 0 +2
  ReadRegStr $R0 HKCU "${REGUNINST}" "InstallLocation"
  StrCmp $R0 "" +2
  StrCpy $OldInstallDir $R0
  StrCmp $OldInstallDir "" default_dir
  Goto old_dir_ready

default_dir:
  StrCpy $OldInstallDir "$LOCALAPPDATA\Programs\ClassMemo"

old_dir_ready:
  IfFileExists "$OldInstallDir\${APPEXE}" 0 skip_process_kill
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /T /IM ${APPEXE}'
  Pop $R1
  Sleep 800

skip_process_kill:
  Delete "$OldInstallDir\${APPEXE}"
  Delete "$OldInstallDir\WebView2Loader.dll"
  Delete "$OldInstallDir\libgcc_s_seh-1.dll"
  Delete "$OldInstallDir\libquadmath-0.dll"
  Delete "$OldInstallDir\libssp-0.dll"
  Delete "$OldInstallDir\libstdc++-6.dll"
  Delete "$OldInstallDir\libwinpthread-1.dll"
  Delete "$OldInstallDir\Uninstall.exe"
  Delete "$OldInstallDir\config.json"
  Delete "$OldInstallDir\desktop.log"
  RMDir "$OldInstallDir"

  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "ClassMemo"
  Delete "$DESKTOP\${APPNAME}.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\卸载班级平台.lnk"
  RMDir "$SMPROGRAMS\${APPNAME}"
  DeleteRegKey HKCU "${REGUNINST}"
  DeleteRegKey HKCU "${REGAPP}"

  ; 覆盖安装不能删 WebView2 数据目录：Cookie（登录态）和 config.json 都在这里。
  ; 只在卸载时清理，见 Uninstall 段。
FunctionEnd

Function .onInit
  SetShellVarContext current
  Call RemoveOldInstallation
FunctionEnd

Section "班级平台主程序（必需）" SEC_APP
  SectionIn RO
  SetOutPath "$INSTDIR"
  File /r "..\dist\ClassMemo-Desktop-${APPVERSION}\*.*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "${REGAPP}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${REGUNINST}" "DisplayName" "${APPNAME} ${APPVERSION}"
  WriteRegStr HKCU "${REGUNINST}" "DisplayVersion" "${APPVERSION}"
  WriteRegStr HKCU "${REGUNINST}" "Publisher" "CBs2N"
  WriteRegStr HKCU "${REGUNINST}" "DisplayIcon" "$INSTDIR\${APPEXE}"
  WriteRegStr HKCU "${REGUNINST}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${REGUNINST}" "InstallLocation" "$INSTDIR"
  WriteRegDWORD HKCU "${REGUNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${REGUNINST}" "NoRepair" 1
SectionEnd

Section "桌面快捷方式" SEC_DESKTOP
  CreateShortCut "$DESKTOP\${APPNAME}.lnk" "$INSTDIR\${APPEXE}" "" "$INSTDIR\${APPEXE}" 0
SectionEnd

Section "开始菜单快捷方式" SEC_STARTMENU
  CreateDirectory "$SMPROGRAMS\${APPNAME}"
  CreateShortCut "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk" "$INSTDIR\${APPEXE}" "" "$INSTDIR\${APPEXE}" 0
  CreateShortCut "$SMPROGRAMS\${APPNAME}\卸载班级平台.lnk" "$INSTDIR\Uninstall.exe"
SectionEnd

Section /o "开机自动启动班级平台" SEC_AUTOSTART
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "ClassMemo" '"$INSTDIR\${APPEXE}"'
SectionEnd

Section "Uninstall"
  IfSilent un_silent
  MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "卸载前请先退出「班级平台」（托盘图标 → 退出）。$\r$\n$\r$\n点「确定」继续，点「取消」中止卸载。" IDOK un_go
  Abort

un_go:
un_silent:
  IfFileExists "$INSTDIR\${APPEXE}" 0 skip_process_kill
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /T /IM ${APPEXE}'
  Pop $R1
  Sleep 800

skip_process_kill:
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "ClassMemo"
  Delete "$DESKTOP\${APPNAME}.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\卸载班级平台.lnk"
  RMDir "$SMPROGRAMS\${APPNAME}"

  Delete "$INSTDIR\${APPEXE}"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\libgcc_s_seh-1.dll"
  Delete "$INSTDIR\libquadmath-0.dll"
  Delete "$INSTDIR\libssp-0.dll"
  Delete "$INSTDIR\libstdc++-6.dll"
  Delete "$INSTDIR\libwinpthread-1.dll"
  Delete "$INSTDIR\config.json"
  Delete "$INSTDIR\desktop.log"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  RMDir /r "$APPDATA\${APPDATA_DIR}"
  RMDir /r "$LOCALAPPDATA\${APPDATA_DIR}"
  DeleteRegKey HKCU "${REGUNINST}"
  DeleteRegKey HKCU "${REGAPP}"

  IfSilent un_done
  MessageBox MB_OK|MB_ICONINFORMATION "卸载完成，程序配置、日志与浏览器缓存已清理。"
un_done:
SectionEnd
