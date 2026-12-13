// Project colors are stored as the light-theme steps of the validated palette
// (src-tauri/src/db.rs PROJECT_COLORS). In dark mode each one is shown with its
// own dark step, validated against the dark surface (not an automatic flip).
import { useEffect, useState } from "react";

const DARK_STEP: Record<string, string> = {
  "#257de0": "#338ced", // blue
  "#f47230": "#e76624", // orange
  "#00b894": "#00a888", // aqua
  "#f2a600": "#d28e05", // yellow
  "#ee7fac": "#e24d8b", // magenta
  "#008a17": "#0aac23", // green
  "#6a4ce2": "#9887ef", // violet
  "#ec4647": "#eb6263", // red
};

const query = () => window.matchMedia("(prefers-color-scheme: dark)");

export function useDarkMode(): boolean {
  const [dark, setDark] = useState(() => query().matches);
  useEffect(() => {
    const q = query();
    const on = () => setDark(q.matches);
    q.addEventListener("change", on);
    return () => q.removeEventListener("change", on);
  }, []);
  return dark;
}

/** Returns a function giving the on-screen color of a stored project color. */
export function useProjectTone(): (hex: string | undefined) => string {
  const dark = useDarkMode();
  return (hex) => {
    if (!hex) return "var(--faint)";
    return dark ? (DARK_STEP[hex.toLowerCase()] ?? hex) : hex;
  };
}
