Unicode true
Name "Player 2 NPC"
OutFile "..\dist\HorizonCompanion-Setup-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\Player 2 NPC"
RequestExecutionLevel user
Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "Install"
  SetOutPath "$INSTDIR"
  File "..\target\release\player2_npc.exe"
  File "..\LICENSE"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Player 2 NPC.lnk" "$INSTDIR\player2_npc.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Player 2 NPC" "DisplayName" "Player 2 NPC"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Player 2 NPC" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\Player 2 NPC.lnk"
  Delete "$INSTDIR\player2_npc.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\Uninstall.exe"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Player 2 NPC"
  RMDir "$INSTDIR"
SectionEnd
