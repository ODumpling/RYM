export const isMac = navigator.userAgent.includes("Macintosh");

/** Mirrors `computer!` in src/lib.rs. */
export const computer = isMac ? "this Mac" : "this computer";

export const tray = isMac ? "menu bar" : "tray";

document.documentElement.dataset.system = isMac ? "mac" : "other";
