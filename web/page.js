/* The flowchart and dashboard pages: the shared theme cycle (system → light → dark, kept under `ccm-theme`,
 * the same key as the simulator) and the kit's inline icons. The Rust application on each page reads the
 * design tokens and repaints on the `ccm-theme` event. */
import { renderIcons } from "./kit/icons.js";
import { createTheme } from "./kit/shell.js";

renderIcons();
const theme = createTheme({
  key: "ccm-theme",
  button: document.getElementById("themeToggle"),
  onChange: () => window.dispatchEvent(new Event("ccm-theme")),
});
theme.apply(theme.current, false);
document.addEventListener("keydown", (e) => {
  if (e.key.toLowerCase() === "t" && !e.ctrlKey && !e.metaKey && !e.altKey && !e.target.closest?.("input, select, textarea")) theme.cycle();
});
