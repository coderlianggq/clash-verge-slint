; NSIS 3 Unicode. Compile with makensis from scripts/ or use -DPAYLOAD and -DOUTPUT.
; The installer is a standard NSIS bootstrapper carrying five x64 executables.
Unicode true
RequestExecutionLevel user
ManifestDPIAware true
ManifestSupportedOS all
SetCompressor /SOLID lzma
SetCompressorDictSize 16
CRCCheck force
AllowSkipFiles off
ShowInstDetails show
ShowUninstDetails show

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
!include "Win\COM.nsh"

Var DesktopSelected
Var DesktopOption
!define APP_LINK "$SMPROGRAMS\Clash Verge Slint\Clash Verge Slint.lnk"
!define DESKTOP_LINK "$DESKTOP\Clash Verge Slint.lnk"
!define RUN_EN "Launch Clash Verge Slint"
!define RUN_ZH "启动 Clash Verge Slint"
!define REMOVE_EN "Uninstall Clash Verge Slint"
!define REMOVE_ZH "卸载 Clash Verge Slint"
!define OLD_DESKTOP_LINK "$DESKTOP\Verge Slint.lnk"

!define PRODUCT "Clash Verge Slint"
!define VERSION "0.1.3"
!define SERVICE "clash_verge_service_slint"
!define CORE_SHA256 "c9fd94ddd922bbf0151d046f3b3db4f4be02da9f8bfc32cf288acde0cd507f27"
; Preserve the local preview install path and logon key when upgrading.
!define APPDIR "$LOCALAPPDATA\Programs\Verge Slint"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\io.vergeslint.desktop"
!define STARTUP "Software\Microsoft\Windows\CurrentVersion\Run"
!ifndef PAYLOAD
  !define PAYLOAD "..\dist\Clash Verge Slint"
!endif
!ifndef OUTPUT
  !define OUTPUT "..\dist\Clash-Verge-Slint-${VERSION}-Windows-x64-Setup.exe"
!endif

Name "${PRODUCT}"
OutFile "${OUTPUT}"
InstallDir "${APPDIR}"
BrandingText "Clash Verge Slint  ${VERSION}  |  Windows x64"
VIProductVersion "${VERSION}.0"
!macro VersionInfo language description
  VIAddVersionKey /LANG=${language} "ProductName" "${PRODUCT}"
  VIAddVersionKey /LANG=${language} "FileDescription" "${description}"
  VIAddVersionKey /LANG=${language} "FileVersion" "${VERSION}.0"
  VIAddVersionKey /LANG=${language} "ProductVersion" "${VERSION}"
  VIAddVersionKey /LANG=${language} "LegalCopyright" "GPL-3.0 · Clash Verge Slint / Clash Verge Rev contributors"
!macroend
!insertmacro VersionInfo 1033 "Clash Verge Slint Setup"
!insertmacro VersionInfo 2052 "Clash Verge Slint 安装程序"

; Show both choices even on non-Chinese Windows. On repair, preselect the last
; choice. Silent setup and uninstall never display a language selection dialog.
!define MUI_LANGDLL_WINDOWTITLE "Clash Verge Slint"
!define MUI_LANGDLL_INFO "Select a language  /  请选择语言"
!define MUI_LANGDLL_ALLLANGUAGES
!define MUI_LANGDLL_ALWAYSSHOW
!define MUI_LANGDLL_REGISTRY_ROOT HKCU
!define MUI_LANGDLL_REGISTRY_KEY "${ARP}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "InstallerLanguage"
!insertmacro MUI_RESERVEFILE_LANGDLL

!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "$(InstallTitle)"
!define MUI_WELCOMEPAGE_TEXT "$(InstallWelcome)"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW ShowDesktopOption
!insertmacro MUI_PAGE_WELCOME
!define MUI_LICENSEPAGE_BUTTON "$(InstallButton)"
!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\verge-slint.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(RunApp)"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!define MUI_FINISHPAGE_TEXT "$(InstallDone)"
!insertmacro MUI_PAGE_FINISH

!define MUI_WELCOMEPAGE_TITLE "$(UninstallTitle)"
!define MUI_WELCOMEPAGE_TEXT "$(UninstallWelcome)"
!insertmacro MUI_UNPAGE_WELCOME
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "$(UninstallDone)"
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

; Use one translation pair per string, including errors shared by both programs.
!macro Text id en zh
  LangString ${id} ${LANG_ENGLISH} "${en}"
  LangString ${id} ${LANG_SIMPCHINESE} "${zh}"
!macroend
!insertmacro Text InstallTitle "Install Clash Verge Slint ${VERSION}" "安装 Clash Verge Slint ${VERSION}"
!insertmacro Text InstallWelcome \
  "Install location$\r$\n$INSTDIR$\r$\n$\r$\nApprove the administrator prompt with your current Windows account. This grants the account permission to start the TUN service.$\r$\n$\r$\nThe service starts only when you enable TUN." \
  "安装位置$\r$\n$INSTDIR$\r$\n$\r$\n注册虚拟网卡服务需要一次管理员授权。请使用当前 Windows 管理员账号批准，服务启动权限将授予该账号。$\r$\n$\r$\n服务仅在开启虚拟网卡时启动。"
!insertmacro Text DesktopOption "Create a desktop shortcut" "创建桌面快捷方式"
!insertmacro Text InstallButton "Install" "安装"
!insertmacro Text RunApp "${RUN_EN}" "${RUN_ZH}"
!insertmacro Text InstallDone \
  "Setup is complete. The TUN service is registered and stopped. You can open Clash Verge Slint from the Start menu." \
  "安装完成。虚拟网卡服务已注册，当前保持停止。可以从开始菜单打开 Clash Verge Slint。"
!insertmacro Text UninstallTitle "${REMOVE_EN}" "${REMOVE_ZH}"
!insertmacro Text UninstallWelcome \
  "Turn off the system proxy and TUN in Clash Verge Slint, then quit the app from the system tray.$\r$\n$\r$\nRemoving the TUN service requires administrator approval. Your subscriptions, settings and profiles will be kept." \
  "卸载前，请关闭 Clash Verge Slint 的系统代理和虚拟网卡，然后从托盘退出程序。$\r$\n$\r$\n移除虚拟网卡服务需要一次管理员授权。卸载会保留订阅、设置及个人配置文件。"
!insertmacro Text UninstallDone \
  "Clash Verge Slint has been removed. Your settings and subscriptions remain in the local data folder." \
  "Clash Verge Slint 已卸载。您的设置和订阅仍保存在本地数据目录中。"

!insertmacro Text FileBusy \
  "Cannot update $R3. Quit Clash Verge Slint from the system tray, then retry. If the issue persists, check file permissions." \
  "无法更新 $R3。请从托盘退出 Clash Verge Slint 后重试，或检查文件访问权限。"
!insertmacro Text UnknownToolResult "Could not verify the service tool result." "无法确认服务工具的运行结果。"
!insertmacro Text ElevationCanceled "Administrator approval was canceled." "已取消管理员授权。"
!insertmacro Text ToolLaunchFailed "Could not launch the service tool. Windows error $8." "无法启动服务工具，Windows 错误码 $8。"
!insertmacro Text ToolFailed "The service tool failed with exit code $8." "服务工具运行失败，退出码 $8。"
!insertmacro Text NoServicePermission "Could not verify that this account can start the TUN service on demand." "无法确认当前帐号有权按需启动虚拟网卡服务。"
!insertmacro Text ServiceStateUnknown \
  "Could not verify that the TUN service is stopped and set to manual startup." \
  "无法确认虚拟网卡服务处于手动启动、已停止状态。"
!insertmacro Text WrongSystem "Setup requires 64-bit Windows 10 or later." "请在 Windows 10 或更高版本的 64 位系统上安装。"
!insertmacro Text OccupiedDirectory \
  "The installation folder already contains other files. Move it to a safe location and try again.$\r$\n$INSTDIR" \
  "安装位置已存在其他文件。为保护已有文件，请先移动该目录后再试。$\r$\n$INSTDIR"
!insertmacro Text ShortcutFailed \
  "Could not create shortcuts or register the uninstaller. Check file permissions and run setup again." \
  "创建快捷方式或卸载入口失败，请检查文件权限并重新运行安装程序。"
!insertmacro Text DesktopCreated "Created the desktop shortcut." "已创建桌面快捷方式。"
!insertmacro Text DesktopKept "Kept the existing desktop shortcut." "已保留桌面上的同名快捷方式。"
!insertmacro Text DesktopFailed \
  "Could not create the desktop shortcut (Windows error $1). You can open Clash Verge Slint from the Start menu." \
  "无法创建桌面快捷方式（Windows 错误码 $1）。可以从开始菜单打开 Clash Verge Slint。"
!insertmacro Text SaveServiceStateFailed \
  "Could not save the service installation state. Check permissions and run setup again." \
  "无法保存服务安装状态，请检查权限后重新运行安装程序。"
!insertmacro Text InstallingService "Registering the TUN service ${SERVICE} for this account…" "正在为当前帐号注册虚拟网卡服务 ${SERVICE}…"
!insertmacro Text InstallServiceWarning \
  "$R0$\r$\nThe TUN service setup is incomplete. You can still use the regular proxy from the Start menu. To repair TUN, run setup again and approve the prompt with your current Windows administrator account." \
  "$R0$\r$\n虚拟网卡服务安装未完成。普通代理功能仍可从开始菜单使用。请重新运行此安装程序，并使用当前具备管理员权限的 Windows 帐号批准以修复。"
!insertmacro Text InstallServiceFailed "TUN service setup is incomplete. $R0" "虚拟网卡服务安装未完成。$R0"
!insertmacro Text ServiceReady "The TUN service is registered and stopped." "虚拟网卡服务已注册，当前已停止。"
!insertmacro Text UninstallLocationError \
  "The installation folder differs from the registered location. Uninstall canceled." \
  "安装位置与注册信息不符，已取消卸载。"
!insertmacro Text RemovingService "Removing the TUN service ${SERVICE}…" "正在移除虚拟网卡服务 ${SERVICE}…"
!insertmacro Text RemoveServiceWarning \
  "$R0$\r$\nUninstall could not finish. The app and uninstaller are still available. Run the uninstaller again and approve the administrator prompt, or reinstall the app to repair it first." \
  "$R0$\r$\n卸载未完成，已保留程序文件和卸载入口。请重新运行卸载程序并批准管理员授权，或先重新安装以修复。"
!insertmacro Text RemoveServiceFailed "TUN service removal is incomplete. $R0" "虚拟网卡服务卸载未完成。$R0"
!insertmacro Text DeleteFailed \
  "Could not remove the app files. Quit Clash Verge Slint completely and try again." \
  "无法删除程序文件，请完全退出 Clash Verge Slint 后重试。"

; The standard MUI welcome text ends at 175u. Keep the selection on Back.
Function ShowDesktopOption
  ${NSD_CreateCheckbox} 120u 176u 195u 13u "$(DesktopOption)"
  Pop $DesktopOption
  SetCtlColors $DesktopOption "${MUI_TEXTCOLOR}" "${MUI_BGCOLOR}"
  ${NSD_SetState} $DesktopOption $DesktopSelected
  ${NSD_OnClick} $DesktopOption DesktopOptionChanged
FunctionEnd

Function DesktopOptionChanged
  Pop $DesktopOption
  ${NSD_GetState} $DesktopOption $DesktopSelected
FunctionEnd

; Ask the user to close only this installation. Never kill a process by name.
!macro RequireIdle filename
  ${If} ${FileExists} "$INSTDIR\${filename}"
    ${Do}
      ClearErrors
      FileOpen $0 "$INSTDIR\${filename}" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      StrCpy $R3 "${filename}"
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(FileBusy)" /SD IDCANCEL IDRETRY +2
      Abort
    ${Loop}
  ${EndIf}
!macroend

; NSIS 3.13 ExecShellWait discards the process exit code. Use the same
; ShellExecuteExW "runas" verb directly and keep hProcess for a checked wait.
; $0 is an absolute bundled executable path, $1 the fixed argument list.
; $R0 is empty only on exit code 0. $R1 is 1 only if launch was refused.
!macro RunServiceTool
  StrCpy $R0 "$(UnknownToolResult)"
  StrCpy $R1 0
  ; Keep each Unicode buffer alive until ShellExecuteExW has returned.
  System::Call '*(&w6 "runas")p.r2'
  System::Call '*(&w${NSIS_MAX_STRLEN} r0)p.r3'
  System::Call '*(&w${NSIS_MAX_STRLEN} r1)p.r4'
  System::Call '*(&w${NSIS_MAX_STRLEN} o)p.r5'
  ; SHELLEXECUTEINFOW in the stock x86 Unicode bootstrapper (60 bytes).
  ; NOCLOSEPROCESS | NOASYNC | FLAG_NO_UI. SW_HIDE only hides the console.
  System::Call '*(&l4,i 0x540,p $HWNDPARENT,p r2,p r3,p r4,p r5,i 0,p 0,p 0,p 0,p 0,i 0,p 0,p 0)p.r6'
  System::Call 'shell32::ShellExecuteExW(p r6)i.r7 ?e'
  Pop $8
  System::Call '*$6(&v56,p .r9)'
  System::Free $6
  System::Free $5
  System::Free $4
  System::Free $3
  System::Free $2
  ${If} $7 == 0
    StrCpy $R1 1
    ${If} $8 == 1223
      StrCpy $R0 "$(ElevationCanceled)"
    ${Else}
      StrCpy $R0 "$(ToolLaunchFailed)"
    ${EndIf}
  ${ElseIf} $9 != 0
    System::Call 'kernel32::WaitForSingleObject(p r9,i -1)i.r7'
    ${If} $7 == 0
      System::Call 'kernel32::GetExitCodeProcess(p r9,*i .r8)i.r7'
      ${If} $7 != 0
        ${If} $8 == 0
          StrCpy $R0 ""
        ${Else}
          StrCpy $R0 "$(ToolFailed)"
        ${EndIf}
      ${EndIf}
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r9)'
  ${EndIf}
!macroend

; Check from the unelevated user context. Do not start or reconfigure anything.
Function CheckService
  StrCpy $R0 "$(NoServicePermission)"
  System::Call 'advapi32::OpenSCManagerW(p 0,p 0,i 1)p.r0'
  ${If} $0 == 0
    Return
  ${EndIf}
  ; QUERY_CONFIG | QUERY_STATUS | START, matching the installer's SID grant.
  System::Call 'advapi32::OpenServiceW(p r0,w "${SERVICE}",i 0x15)p.r1'
  System::Call 'advapi32::CloseServiceHandle(p r0)'
  ${If} $1 == 0
    Return
  ${EndIf}
  StrCpy $R0 "$(ServiceStateUnknown)"
  System::Alloc 8192
  Pop $2
  System::Call 'advapi32::QueryServiceConfigW(p r1,p r2,i 8192,*i .r3)i.r4'
  ${If} $4 != 0
    System::Call '*$2(i,i .r5)'
    System::Call 'advapi32::QueryServiceStatus(p r1,p r2)i.r4'
    ${If} $4 != 0
      System::Call '*$2(i,i .r6)'
      ${If} $5 == 3
      ${AndIf} $6 == 1
        StrCpy $R0 ""
      ${EndIf}
    ${EndIf}
  ${EndIf}
  System::Free $2
  System::Call 'advapi32::CloseServiceHandle(p r1)'
FunctionEnd

Function .onInit
  StrCpy $DesktopSelected ${BST_CHECKED}
  SetShellVarContext current
  SetRegView 64
  ; Map every Chinese UI locale to Simplified Chinese, otherwise use English.
  System::Call 'kernel32::GetUserDefaultUILanguage() i.r0'
  IntOp $0 $0 & 0x3ff
  StrCpy $LANGUAGE ${LANG_ENGLISH}
  ${If} $0 == 4
    StrCpy $LANGUAGE ${LANG_SIMPCHINESE}
  ${EndIf}
  !insertmacro MUI_LANGDLL_DISPLAY
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "$(WrongSystem)" /SD IDOK
    Abort
  ${EndIf}
  ; The reserved application folder is separate from the user's data and
  ; cannot be redirected using /D to an existing Clash Verge installation.
  StrCpy $INSTDIR "${APPDIR}"
  ${If} ${FileExists} "$INSTDIR\*.*"
    ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
    ${If} $0 != "$INSTDIR"
      MessageBox MB_OK|MB_ICONSTOP "$(OccupiedDirectory)" /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
FunctionEnd

!macro RemoveOwnedLink FN LINK TARGET DESCRIPTION
Function ${FN}
  ${IfNot} ${FileExists} "${LINK}"
    Return
  ${EndIf}

  ; Preserve links that have since been replaced or retargeted.
  StrCpy $9 0
  System::Call 'ole32::CoInitialize(p 0)i.r8'
  StrCpy $0 0
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    StrCpy $1 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("${LINK}",0).r2'
      ${If} $2 == 0
        ${IShellLink::GetPath} $0 '(.r3,${NSIS_MAX_STRLEN},0,0).r2'
        ${IShellLink::GetArguments} $0 '(.r5,${NSIS_MAX_STRLEN}).r4'
        ${IShellLink::GetDescription} $0 '(.r7,${NSIS_MAX_STRLEN}).r6'
        ${If} $2 == 0
        ${AndIf} $3 == "$INSTDIR\${TARGET}"
        ${AndIf} $4 == 0
        ${AndIf} $5 == ""
        ${AndIf} $6 == 0
          ${If} $7 == "${DESCRIPTION}"
          !if "${FN}" == "un.RemoveDesktopShortcut"
            ; Existing desktop links may come from a different installer locale.
            ${OrIf} $7 == "${RUN_EN}"
          !endif
            StrCpy $9 1
          ${EndIf}
        ${EndIf}
      ${EndIf}
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
  ${If} $8 == 0
  ${OrIf} $8 == 1
    System::Call 'ole32::CoUninitialize()'
  ${EndIf}
  ${If} $9 == 1
    Delete "${LINK}"
  ${EndIf}
FunctionEnd
!macroend
!insertmacro RemoveOwnedLink un.RemoveDesktopShortcut "${DESKTOP_LINK}" "verge-slint.exe" "${RUN_ZH}"
!insertmacro RemoveOwnedLink RemoveEnglishUninstall "$SMPROGRAMS\Clash Verge Slint\${REMOVE_EN}.lnk" "Uninstall.exe" ""
!insertmacro RemoveOwnedLink RemoveChineseUninstall "$SMPROGRAMS\Clash Verge Slint\${REMOVE_ZH}.lnk" "Uninstall.exe" ""
!insertmacro RemoveOwnedLink RemoveOldDesktop "${OLD_DESKTOP_LINK}" "verge-slint.exe" "启动 Verge Slint"
!insertmacro RemoveOwnedLink un.RemoveOldDesktop "${OLD_DESKTOP_LINK}" "verge-slint.exe" "启动 Verge Slint"
!insertmacro RemoveOwnedLink RemoveOldMenu "$SMPROGRAMS\Verge Slint\Verge Slint.lnk" "verge-slint.exe" "启动 Verge Slint"
!insertmacro RemoveOwnedLink RemoveOldUninstall "$SMPROGRAMS\Verge Slint\卸载 Verge Slint.lnk" "Uninstall.exe" ""

; Keep extraction and removal on the same explicit file list. Other files,
; including browser-created metadata, belong to the user.
!macro ExtensionFile action folder filename
  !if "${action}" == "install"
    SetOutPath "$INSTDIR\extensions\${folder}"
    File "${PAYLOAD}\extensions\${folder}\${filename}"
  !else
    Delete "$INSTDIR\extensions\${folder}\${filename}"
  !endif
!macroend
!macro BrowserExtension action browser script
  !insertmacro ExtensionFile ${action} ${browser} manifest.json
  !insertmacro ExtensionFile ${action} ${browser} ${script}
  !insertmacro ExtensionFile ${action} ${browser} worker.js
  !insertmacro ExtensionFile ${action} ${browser} popup.js
  !insertmacro ExtensionFile ${action} ${browser} popup.css
  !insertmacro ExtensionFile ${action} ${browser} popup.html
  !insertmacro ExtensionFile ${action} ${browser} 32x32.png
  !insertmacro ExtensionFile ${action} ${browser} 128x128.png
  !insertmacro ExtensionFile ${action} "${browser}\_locales\en" messages.json
  !insertmacro ExtensionFile ${action} "${browser}\_locales\zh_CN" messages.json
  !if "${action}" == "remove"
    RMDir "$INSTDIR\extensions\${browser}\_locales\en"
    RMDir "$INSTDIR\extensions\${browser}\_locales\zh_CN"
    RMDir "$INSTDIR\extensions\${browser}\_locales"
    RMDir "$INSTDIR\extensions\${browser}"
  !endif
!macroend

Section "Clash Verge Slint" SEC_MAIN
  !insertmacro RequireIdle "verge-slint.exe"
  !insertmacro RequireIdle "verge-mihomo.exe"
  !insertmacro RequireIdle "service\clash-verge-service.exe"
  !insertmacro RequireIdle "service\clash-verge-service-install.exe"
  !insertmacro RequireIdle "service\clash-verge-service-uninstall.exe"
  SetOutPath "$INSTDIR"
  File "${PAYLOAD}\verge-slint.exe"
  File "${PAYLOAD}\verge-mihomo.exe"
  SetOutPath "$INSTDIR\service"
  File "${PAYLOAD}\clash-verge-service.exe"
  File "${PAYLOAD}\clash-verge-service-install.exe"
  File "${PAYLOAD}\clash-verge-service-uninstall.exe"
  SetOutPath "$INSTDIR"
  File "..\assets\icon.ico"
  File "..\LICENSE"
  File "..\README.md"
  File "..\README.zh-CN.md"
  File "..\VALIDATION.md"
  SetOutPath "$INSTDIR\examples"
  File "..\examples\local.yaml"
  SetOutPath "$INSTDIR\preview"
  File "..\preview\04-live.png"
  File "..\preview\06-nodes.png"
  File "..\preview\13-dark.png"
  File "..\preview\17-services.png"
  ; Store both copies of shared files so 7-Zip can verify both subtrees.
  SetDatablockOptimize off
  !insertmacro BrowserExtension install Chromium chromium.js
  !insertmacro BrowserExtension install Firefox firefox.js
  SetDatablockOptimize on
  SetOutPath "$INSTDIR"

  ClearErrors
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateDirectory "$SMPROGRAMS\Clash Verge Slint"
  CreateShortcut "${APP_LINK}" "$INSTDIR\verge-slint.exe" "" "$INSTDIR\icon.ico" 0 SW_SHOWNORMAL "" "$(RunApp)"
  CreateShortcut "$SMPROGRAMS\Clash Verge Slint\$(UninstallTitle).lnk" "$INSTDIR\Uninstall.exe"
  ; Persist even during silent installs or if the service prompt is declined.
  WriteRegStr HKCU "${ARP}" "${MUI_LANGDLL_REGISTRY_VALUENAME}" $LANGUAGE
  WriteRegStr HKCU "${ARP}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${ARP}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
  SectionGetSize ${SEC_MAIN} $0
  WriteRegDWORD HKCU "${ARP}" "EstimatedSize" $0
  ${If} ${Errors}
    Abort "$(ShortcutFailed)"
  ${EndIf}

  ${If} $DesktopSelected == ${BST_CHECKED}
    ; Copy the launch shortcut with fail-if-exists. Never replace a user's link.
    System::Call 'kernel32::CopyFileW(w "${APP_LINK}", w "${DESKTOP_LINK}", i 1)i.r0 ?e'
    Pop $1
    ${If} $0 != 0
      WriteRegDWORD HKCU "${ARP}" "ClashDesktopShortcut" 1
      DetailPrint "$(DesktopCreated)"
      ReadRegDWORD $0 HKCU "${ARP}" "DesktopShortcut"
      ${If} $0 == 1
        Call RemoveOldDesktop
      ${EndIf}
    ${ElseIf} $1 == 80
    ${OrIf} $1 == 183
      DetailPrint "$(DesktopKept)"
    ${Else}
      MessageBox MB_OK|MB_ICONEXCLAMATION "$(DesktopFailed)" /SD IDOK
    ${EndIf}
    ClearErrors
  ${EndIf}

  ; On a language change, clean up only an owned link in the other language.
  ${If} $LANGUAGE == ${LANG_SIMPCHINESE}
    Call RemoveEnglishUninstall
  ${Else}
    Call RemoveChineseUninstall
  ${EndIf}
  Call RemoveOldMenu
  Call RemoveOldUninstall
  RMDir "$SMPROGRAMS\Verge Slint"
  ClearErrors
  ; Use freshly extracted helpers from the self-contained installer for UAC.
  ; Never elevate a previously installed file, URL, shell or user command.
  InitPluginsDir
  SetOutPath "$PLUGINSDIR\service"
  File "${PAYLOAD}\clash-verge-service.exe"
  File "${PAYLOAD}\clash-verge-service-install.exe"
  ReadRegDWORD $R2 HKCU "${ARP}" "ServiceCleanupRequired"
  ClearErrors
  WriteRegDWORD HKCU "${ARP}" "ServiceCleanupRequired" 1
  ${If} ${Errors}
    Abort "$(SaveServiceStateFailed)"
  ${EndIf}
  DetailPrint "$(InstallingService)"
  StrCpy $0 "$PLUGINSDIR\service\clash-verge-service-install.exe"
  StrCpy $1 '--install-service --install-core "$INSTDIR\verge-mihomo.exe" --sha256 ${CORE_SHA256}'
  !insertmacro RunServiceTool
  SetOutPath "$INSTDIR"
  ${If} $R1 == 1
  ${AndIf} $R2 != 1
    ; A first-time refusal leaves only a per-user install. Preserve any
    ; previous cleanup obligation when a repair prompt was declined.
    WriteRegDWORD HKCU "${ARP}" "ServiceCleanupRequired" 0
  ${EndIf}
  ${If} $R0 == ""
    Call CheckService
  ${EndIf}
  ${If} $R0 != ""
    SetErrorLevel 2
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(InstallServiceWarning)" /SD IDOK
    Abort "$(InstallServiceFailed)"
  ${EndIf}
  DetailPrint "$(ServiceReady)"
SectionEnd

Function un.onInit
  SetShellVarContext current
  SetRegView 64
  !insertmacro MUI_UNGETLANGUAGE
  ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
  ${If} $INSTDIR != "${APPDIR}"
  ${OrIf} $0 != "$INSTDIR"
    MessageBox MB_OK|MB_ICONSTOP "$(UninstallLocationError)" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section "Uninstall"
  !insertmacro RequireIdle "verge-slint.exe"
  !insertmacro RequireIdle "verge-mihomo.exe"
  !insertmacro RequireIdle "service\clash-verge-service.exe"
  !insertmacro RequireIdle "service\clash-verge-service-install.exe"
  !insertmacro RequireIdle "service\clash-verge-service-uninstall.exe"
  ; Wait for a successful cleanup before touching any installed files,
  ; startup entry or uninstall registration. Missing marker => try cleanup.
  ReadRegDWORD $R2 HKCU "${ARP}" "ServiceCleanupRequired"
  ${If} $R2 != "0"
    DetailPrint "$(RemovingService)"
    InitPluginsDir
    SetOutPath "$PLUGINSDIR\service"
    File "${PAYLOAD}\clash-verge-service-uninstall.exe"
    StrCpy $0 "$PLUGINSDIR\service\clash-verge-service-uninstall.exe"
    StrCpy $1 ""
    !insertmacro RunServiceTool
    SetOutPath "$TEMP"
    ${If} $R0 != ""
      SetErrorLevel 2
      MessageBox MB_OK|MB_ICONEXCLAMATION "$(RemoveServiceWarning)" /SD IDOK
      Abort "$(RemoveServiceFailed)"
    ${EndIf}
    WriteRegDWORD HKCU "${ARP}" "ServiceCleanupRequired" 0
  ${EndIf}

  ; Remove only this installed copy's login command, preserving portable copies.
  ReadRegStr $0 HKCU "${STARTUP}" "Verge Slint"
  StrCpy $1 $0 -16
  ${If} $1 == '"$INSTDIR\verge-slint.exe" --login='
    StrCpy $2 $0 "" -16
    System::Call 'shlwapi::StrSpnW(w r2, w "0123456789abcdef")i.r3'
    ${If} $3 == 16
      DeleteRegValue HKCU "${STARTUP}" "Verge Slint"
    ${EndIf}
  ${EndIf}

  ReadRegDWORD $0 HKCU "${ARP}" "ClashDesktopShortcut"
  ${If} $0 == 1
    Call un.RemoveDesktopShortcut
  ${EndIf}
  ReadRegDWORD $0 HKCU "${ARP}" "DesktopShortcut"
  ${If} $0 == 1
    Call un.RemoveOldDesktop
  ${EndIf}
  ClearErrors
  Delete "$INSTDIR\verge-slint.exe"
  Delete "$INSTDIR\verge-mihomo.exe"
  Delete "$INSTDIR\service\clash-verge-service.exe"
  Delete "$INSTDIR\service\clash-verge-service-install.exe"
  Delete "$INSTDIR\service\clash-verge-service-uninstall.exe"
  ${If} ${Errors}
    Abort "$(DeleteFailed)"
  ${EndIf}
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\README.zh-CN.md"
  Delete "$INSTDIR\VALIDATION.md"
  Delete "$INSTDIR\examples\local.yaml"
  Delete "$INSTDIR\preview\04-live.png"
  Delete "$INSTDIR\preview\06-nodes.png"
  Delete "$INSTDIR\preview\13-dark.png"
  Delete "$INSTDIR\preview\17-services.png"
  !insertmacro BrowserExtension remove Chromium chromium.js
  !insertmacro BrowserExtension remove Firefox firefox.js
  RMDir "$INSTDIR\extensions"
  RMDir "$INSTDIR\service"
  RMDir "$INSTDIR\examples"
  RMDir "$INSTDIR\preview"
  Delete "${APP_LINK}"
  Delete "$SMPROGRAMS\Clash Verge Slint\$(UninstallTitle).lnk"
  RMDir "$SMPROGRAMS\Clash Verge Slint"
  DeleteRegKey HKCU "${ARP}"
  Delete "$INSTDIR\Uninstall.exe"
  SetOutPath "$TEMP"
  ; No recursive removal. Leave all extra files and the separate data tree intact.
  RMDir "$INSTDIR"
SectionEnd
