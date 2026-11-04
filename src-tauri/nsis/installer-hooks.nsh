; The universal runtime exceeds NSIS's 31-bit temporary solid-data mapping.
; Compress each file separately, while keeping the final installer below 2 GiB.
; This include runs before Tauri adds any payload or installer plug-in data.
SetCompressor /FINAL zlib
SetCompressionLevel 6
