export function preventFileDropNavigation() {
  // Keep file drops outside the composer from replacing the app with a file URL.
  document.addEventListener("drop", event => {
    if (event.dataTransfer?.types.includes("Files")) event.preventDefault();
  });
}
