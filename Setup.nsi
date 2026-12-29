Unicode true
!include "MUI2.nsh"
Name "JARVIS Desktop ${EDITION} Beta"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\JARVIS Desktop Beta\${EDITION}"
RequestExecutionLevel user
SetCompressor /SOLID lzma
!define MUI_FINISHPAGE_RUN "$INSTDIR\JARVIS Beta.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  StrCpy $1 0
  retry:
    System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Local\SnowfallStudios.JARVIS.PublicBeta") p.r0'
    StrCmp $0 0 done
    System::Call 'kernel32::CloseHandle(p r0)'
    IntOp $1 $1 + 1
    IntCmp $1 20 busy wait busy
  wait:
    Sleep 250
    Goto retry
  busy:
    MessageBox MB_OK|MB_ICONEXCLAMATION "Exit JARVIS from the tray, then run Setup again." /SD IDOK
    SetErrorLevel 1
    Abort
  done:
FunctionEnd

Section "JARVIS Desktop ${EDITION}"
  SectionIn RO
  SetOutPath "$INSTDIR"
  File "${PAYLOAD}\JARVIS Beta.exe"
  File "${PAYLOAD}\System Check.exe"
  File "${PAYLOAD}\START HERE.txt"
  File "${PAYLOAD}\*notices.txt"
  File "${PAYLOAD}\MediaPipe*.txt"
  SetOutPath "$INSTDIR\Data"
  File "${PAYLOAD}\Data\libmediapipe.dll"
  File "${PAYLOAD}\Data\face-encoder.exe"
  File "${PAYLOAD}\Data\checksums.txt"
  File "${PAYLOAD}\Data\edition.txt"
  File "${PAYLOAD}\Data\update-repo.txt"
  SetOverwrite off
  File "${PAYLOAD}\Data\camera.txt"
  File "${PAYLOAD}\Data\chat.txt"
  SetOverwrite on
  SetOutPath "$INSTDIR\Data\models"
  File "${PAYLOAD}\Data\models\*.task"
  File "${PAYLOAD}\Data\models\*.onnx"
  SetOutPath "$INSTDIR"
  CreateDirectory "$SMPROGRAMS\JARVIS Desktop Beta"
  CreateShortcut "$SMPROGRAMS\JARVIS Desktop Beta\JARVIS ${EDITION}.lnk" "$INSTDIR\JARVIS Beta.exe"
  CreateShortcut "$SMPROGRAMS\JARVIS Desktop Beta\System Check ${EDITION}.lnk" "$INSTDIR\System Check.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snowfall.JARVIS.Beta.${EDITION}" "DisplayName" "JARVIS Desktop ${EDITION} Beta"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snowfall.JARVIS.Beta.${EDITION}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snowfall.JARVIS.Beta.${EDITION}" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
SectionEnd

Section /o "Download available updates automatically"
  CreateDirectory "$LOCALAPPDATA\JARVIS Desktop Beta"
  FileOpen $0 "$LOCALAPPDATA\JARVIS Desktop Beta\online-updates.txt" w
  IfErrors done
  FileWrite $0 "on"
  FileClose $0
  done:
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\JARVIS Desktop Beta\JARVIS ${EDITION}.lnk"
  Delete "$SMPROGRAMS\JARVIS Desktop Beta\System Check ${EDITION}.lnk"
  RMDir "$SMPROGRAMS\JARVIS Desktop Beta"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snowfall.JARVIS.Beta.${EDITION}"
  Delete "$INSTDIR\JARVIS Beta.exe"
  Delete "$INSTDIR\System Check.exe"
  Delete "$INSTDIR\START HERE.txt"
  Delete "$INSTDIR\Notices.txt"
  Delete "$INSTDIR\Rust notices.txt"
  Delete "$INSTDIR\MediaPipe LICENSE.txt"
  Delete "$INSTDIR\MediaPipe NOTICE.txt"
  Delete "$INSTDIR\Data\libmediapipe.dll"
  Delete "$INSTDIR\Data\face-encoder.exe"
  Delete "$INSTDIR\Data\checksums.txt"
  Delete "$INSTDIR\Data\edition.txt"
  Delete "$INSTDIR\Data\update-repo.txt"
  Delete "$INSTDIR\Data\chat.txt"
  Delete "$INSTDIR\Data\camera.txt"
  Delete "$INSTDIR\Data\models\face_landmarker.task"
  Delete "$INSTDIR\Data\models\hand_landmarker.task"
  Delete "$INSTDIR\Data\models\face_recognition_sface_2021dec.onnx"
  RMDir "$INSTDIR\Data\models"
  RMDir "$INSTDIR\Data"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
