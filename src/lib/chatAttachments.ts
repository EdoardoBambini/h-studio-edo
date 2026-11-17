/** Original paths stay in the desktop UI; never sent to models or remote clients. */
const originalPaths = new WeakMap<File, string>();
const currentPlatform = () => typeof navigator === "undefined" ? "" : navigator.platform;
export function isFileRevealClick(event: {metaKey: boolean; ctrlKey: boolean}, platform = currentPlatform()) {
  return platform.startsWith("Mac") ? event.metaKey : event.ctrlKey;
}
export function fileManagerLabel(platform = currentPlatform()) {
  return platform.startsWith("Mac") ? "Show in Finder" : platform.startsWith("Win") ? "Show in File Explorer" : "Show in file manager";
}
export function rememberAttachmentPath(file: File, path: string) { originalPaths.set(file, path); }
export function attachmentPath(file: File) { return originalPaths.get(file); }
export function attachmentType(name: string, mime = "") {
  const extension = name.match(/\.([a-z0-9]{1,12})$/i)?.[1]?.toUpperCase();
  if (extension) return extension === "JPEG" ? "JPG" : extension;
  return ({"application/pdf": "PDF", "image/jpeg": "JPG", "image/png": "PNG", "text/plain": "TXT"} as Record<string, string>)[mime] || "File";
}
export function attachmentPreviewKind(mime: string, name: string): "image" | "pdf" | "text" | "file" {
  // SVG/HTML are never embedded as active documents.
  if (["image/png", "image/jpeg", "image/webp", "image/gif", "image/avif", "image/bmp", "image/heic", "image/heif", "image/tiff"].includes(mime)
    || (!mime || mime === "application/octet-stream") && /\.(png|jpe?g|webp|gif|avif|bmp|heic|heif|tiff?)$/i.test(name)) return "image";
  if (mime === "application/pdf" || /\.pdf$/i.test(name)) return "pdf";
  if (mime.startsWith("text/") || /\.(txt|md|csv|json|jsonl|log|ya?ml|toml|rs|py|tsx?|jsx?|css|html?|svg|sh|ps1|xml)$/i.test(name)) return "text";
  return "file";
}
export function artifactDataFile(value: {mimeType: string; dataBase64: string; fileName: string}) {
  const decoded = atob(value.dataBase64);
  const bytes = Uint8Array.from(decoded, character => character.charCodeAt(0));
  return new File([bytes], value.fileName, {type: value.mimeType});
}
