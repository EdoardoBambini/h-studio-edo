export function initializeFieldCaptions() {
  document.addEventListener("click", event => {
    const target = event.target;
    if (!(target instanceof Element) || target.closest("a[href], button, input, select, textarea")) return;
    const label = target.closest<HTMLLabelElement>("label[for]");
    const control = label?.control;
    if (!control || label.contains(control)) return;
    // Keep the accessible label association and cancel only forwarded activation.
    if (control.matches("input:not([type=checkbox]):not([type=radio]), textarea, select, [role=combobox]")) {
      event.preventDefault();
    }
  });
}
