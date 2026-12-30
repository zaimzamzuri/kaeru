; The installer for Windows. pack.mjs calls it with VERSION, FROM (the folder with the finished programs), HERE and OUT.
; It installs for this user only and never asks for administrator rights.
Unicode true
ManifestDPIAware true
ManifestSupportedOS all
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include LogicLib.nsh
!include WinVer.nsh
!include x64.nsh
!include FileFunc.nsh

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Kaeru"

Name "Kaeru"
OutFile "${OUT}"
BrandingText "Kaeru ${VERSION}"
InstallDir "$LOCALAPPDATA\Programs\Kaeru"
; A newer one goes where the older one is.
InstallDirRegKey HKCU "${KEY}" "InstallLocation"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Kaeru"
VIAddVersionKey "FileDescription" "Installs Kaeru"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "zaimzamzuri"

!define MUI_ICON "${HERE}\..\..\apps\desktop\src-tauri\icons\icon.ico"
!define MUI_UNICON "${HERE}\..\..\apps\desktop\src-tauri\icons\icon.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${HERE}\pond.bmp"
!define MUI_WELCOMEFINISHPAGE_BITMAP_STRETCH AspectFitHeight
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "${HERE}\pond.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP_STRETCH AspectFitHeight
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_RIGHT
!define MUI_HEADERIMAGE_BITMAP "${HERE}\frog.bmp"
!define MUI_HEADERIMAGE_BITMAP_STRETCH AspectFitHeight
!define MUI_HEADERIMAGE_UNBITMAP "${HERE}\frog.bmp"
!define MUI_HEADERIMAGE_UNBITMAP_STRETCH AspectFitHeight
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_SMALLDESC

!define MUI_WELCOMEPAGE_TITLE "Kaeru ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Copies that go on after a crash, backups you can open like a folder, and the same folders on all your computers.$\r$\n$\r$\nIt is installed only for you and needs no administrator rights. Everything that talks to the network or starts by itself is off until you turn it on.$\r$\n$\r$\nIf Kaeru is open, it closes first. A copy that is at work goes on afterwards where it was."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "The frog is in"
!define MUI_FINISHPAGE_TEXT "Kaeru is in the start menu."
!define MUI_FINISHPAGE_RUN "$INSTDIR\Kaeru.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open Kaeru"
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Put an icon on the desktop"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION OnTheDesktop
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_COMPONENTS
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${AtLeastWin10}
  ${OrIfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONINFORMATION "Kaeru needs Windows 10 or 11 with 64 bits." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
FunctionEnd

Function OnTheDesktop
  CreateShortcut "$DESKTOP\Kaeru.lnk" "$INSTDIR\Kaeru.exe"
FunctionEnd

; The window and the service end, and every copy notes how far it is.
!macro EndIt un
Function ${un}EndIt
  ${If} ${FileExists} "$INSTDIR\Kaeru.exe"
    DetailPrint "Kaeru is asked to end"
    ExecWait '"$INSTDIR\Kaeru.exe" --quit' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      SetErrorLevel 2
      Abort "Kaeru is still open. Close it at the frog beside the clock and try again."
    ${EndIf}
  ${EndIf}
FunctionEnd
!macroend
!insertmacro EndIt ""
!insertmacro EndIt "un."

Section "Kaeru"
  Call EndIt
  SetOutPath "$INSTDIR\bin"
  File "${FROM}\bin\kaeru.exe"
  SetOutPath "$INSTDIR"
  File "${FROM}\Kaeru.exe"
  File "${FROM}\kaeru-service.exe"
  File "${FROM}\WebView2Loader.dll"
  File "/oname=License.txt" "${HERE}\..\..\LICENSE"
  File "/oname=Licences.txt" "${HERE}\..\licences.txt"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Kaeru.lnk" "$INSTDIR\Kaeru.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "Kaeru"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\Kaeru.exe"
  WriteRegStr HKCU "${KEY}" "Publisher" "zaimzamzuri"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" $0
SectionEnd

Section "un.Kaeru" UnKaeru
  SectionIn RO
  ; Takes its entries out of Windows, and shows the folders again that it has hidden.
  ${If} ${FileExists} "$INSTDIR\Kaeru.exe"
    ExecWait '"$INSTDIR\Kaeru.exe" --clean-up'
  ${EndIf}
  Call un.EndIt
  Delete "$INSTDIR\bin\kaeru.exe"
  RMDir "$INSTDIR\bin"
  Delete "$INSTDIR\Kaeru.exe"
  Delete "$INSTDIR\kaeru-service.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\License.txt"
  Delete "$INSTDIR\Licences.txt"
  Delete "$INSTDIR\Uninstall.exe"
  ; Only if nothing else is in it.
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Kaeru.lnk"
  Delete "$DESKTOP\Kaeru.lnk"
  DeleteRegKey HKCU "${KEY}"
SectionEnd

Section /o "un.What it remembers" UnNotes
  RMDir /r "$LOCALAPPDATA\Kaeru"
SectionEnd

!insertmacro MUI_UNFUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${UnKaeru} "The program. Folders that it has hidden are shown again."
  !insertmacro MUI_DESCRIPTION_TEXT ${UnNotes} "Settings, history, the clipboard list and the connections to your other computers. Your files, backups and vaults stay."
!insertmacro MUI_UNFUNCTION_DESCRIPTION_END
