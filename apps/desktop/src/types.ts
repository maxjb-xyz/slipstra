/** Shape of the agent's scan report (crates/scan ScanReport). */
export interface FoundApp {
  name: string;
  version: string | null;
  source: string;
}
export interface Extension {
  id: string;
  name: string;
}
export interface BrowserProfile {
  browser: string;
  dir: string;
  name: string;
  extensions: Extension[];
  bookmarks: number | null;
}
export interface SteamGame {
  appId: number;
  name: string;
  sizeBytes: number;
}
export interface Font {
  file: string;
  path: string;
  sizeBytes: number;
}
export interface ScanReport {
  os: "windows" | "macos" | "linux";
  apps: FoundApp[];
  browsers: BrowserProfile[];
  steam: { root: string; games: SteamGame[] } | null;
  fonts: Font[];
  look: { darkMode: boolean | null; wallpaper: string | null };
  dev: {
    shell: string | null;
    dotfiles: string[];
    gitName: string | null;
    gitEmail: string | null;
    tools: string[];
  };
}

export function formatBytes(n: number): string {
  if (n <= 0) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.min(Math.floor(Math.log(n) / Math.log(1000)), units.length - 1);
  return `${(n / 1000 ** i).toFixed(i >= 3 ? 1 : 0)} ${units[i]}`;
}
