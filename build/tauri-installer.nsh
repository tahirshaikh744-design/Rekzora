; ============================================================
; Rekzora — NSIS installer hooks (Tauri v2 bundler)
; Brand: NEURON TS LABS · Author: Mohd Tahir Shaikh
; ============================================================

!macro NSIS_HOOK_PREINSTALL
  ; Per-user install — recordings folder in Videos stays untouched on upgrades.
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Post-install hook reserved for future shortcut/association customization.
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Recordings in user Videos/Rekzora Recordings are never deleted on uninstall.
!macroend
