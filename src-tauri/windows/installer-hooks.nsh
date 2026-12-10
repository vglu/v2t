; Card 117: NSIS hooks of the Standard installer (src-tauri/tauri.bundle.conf.json).
;
; The uninstaller of Tauri 2 shows one checkbox, "Delete the application data", and when it is
; ticked removes %APPDATA%\com.v2t.app and %LOCALAPPDATA%\com.v2t.app. In v2t that folder holds the
; settings, the downloaded components and the speech models (app_data_dir/models), so the text says
; so. Tauri has no setting for this one string; its other way is `customLanguageFiles`, which
; replaces the whole language file. Here only the one string is set again, with the numeric
; LANGID of English (1033) so it does not depend on where Tauri includes this file.
;
; Not verified by a build yet (card 124): if makensis includes this file before its own English
; strings, theirs win and the old text stays (makensis only warns that the string is set twice).

LangString deleteAppData 1033 "Delete app data: settings, downloaded components and speech models"

!macro NSIS_HOOK_PREINSTALL
!macroend

!macro NSIS_HOOK_POSTINSTALL
!macroend

!macro NSIS_HOOK_PREUNINSTALL
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
!macroend
