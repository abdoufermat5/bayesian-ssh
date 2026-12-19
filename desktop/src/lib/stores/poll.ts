/** True when the window is in the background and background polls should wait. */
export function isUiHidden(): boolean {
  return typeof document !== "undefined" && document.visibilityState === "hidden";
}
