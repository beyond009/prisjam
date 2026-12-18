; The CUDA pack copies ONNX Runtime's CUDA provider next to the app (src/gpu_pack.rs). The
; installer didn't put it there, so uninstalling would leave it behind: remove it here. The pack's
; other files are in the app's local data, which the uninstaller already offers to delete. After
; an update the app copies the provider back from there at its next start.
!macro NSIS_HOOK_POSTUNINSTALL
  Delete "$INSTDIR\onnxruntime_providers_cuda.dll"
  Delete "$INSTDIR\onnxruntime_providers_shared.dll"
  RMDir "$INSTDIR"
!macroend
