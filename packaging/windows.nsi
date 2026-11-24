Unicode true
Name "Horizon Companion"
OutFile "..\dist\HorizonCompanion-Setup-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\Horizon Companion"
RequestExecutionLevel user
Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "Install"
  SetOutPath "$INSTDIR"
  File "..\target\release\horizon-companion.exe"
  File "..\LICENSE"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Horizon Companion.lnk" "$INSTDIR\horizon-companion.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Horizon Companion" "DisplayName" "Horizon Companion"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Horizon Companion" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\Horizon Companion.lnk"
  Delete "$INSTDIR\horizon-companion.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\Uninstall.exe"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Horizon Companion"
  RMDir "$INSTDIR"
SectionEnd
