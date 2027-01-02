/** What these pages say in other words on a Mac, and what only a Mac has. */
export const isMac = navigator.userAgent.includes("Macintosh");

/** Mirrors `computer!` in src/lib.rs. */
export const computer = isMac ? "this Mac" : "this computer";

/** Where the icon of RYM is. */
export const tray = isMac ? "menu bar" : "tray";

document.documentElement.dataset.system = isMac ? "mac" : "other";
