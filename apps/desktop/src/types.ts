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
  look: {
    darkMode: boolean | null;
    wallpaper: string | null;
    accent: string | null;
    idleMinutes: number | null;
  };
  settings: { id: string; on: boolean }[];
  saves: { game: string; name: string; path: string; files: number; sizeBytes: number }[];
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

export type Outcome =
  | { status: "done" | "not_run" | "restored" }
  | { status: "skipped"; reason: string }
  | { status: "failed" | "restore_failed"; error: string };

export interface TimelineStep {
  item: { id: string; category: string };
  action: "add" | "update" | "remove";
  description: string;
  outcome: Outcome;
}

export interface TimelineEntry {
  id: string;
  atMillis: number;
  kind: "applied" | "rolled_back" | "undo" | "undo_incomplete";
  error?: string;
  source: string;
  steps: TimelineStep[];
  undoes?: string;
  undoneBy?: string;
}

export interface AccountState {
  apiUrl: string;
  email: string;
  accountId: string;
  deviceId: string;
  status: "pending" | "approved" | "revoked";
  fingerprint: string;
  hasVault: boolean;
  /** The profile key's epoch: it goes up each time a computer is removed. */
  vaultEpoch: number;
  /** While pending: the code the person types on a computer already in use to approve this one. */
  approvalCode?: string | null;
}

/** What removing a computer did (crates/account Revoked). */
export interface Revoked {
  /** The new recovery code, when the profile key changed: the old one no longer works. */
  recoveryCode: string | null;
  /** Computers that couldn't be given the new key and need approving again. */
  needsApproval: string[];
}

export interface DeviceSummary {
  id: string;
  name: string;
  os: string;
  status: "pending" | "approved";
  fingerprint: string;
  thisDevice: boolean;
  createdAt: number;
}

/** A synced item, as the agent stores it. */
export interface SyncItem {
  id: string;
  category: string;
  scope:
    | { layer: "everywhere" }
    | { layer: "os"; os: string }
    | { layer: "device"; deviceId: string };
  version: string;
  base?: string;
  deleted?: boolean;
  excludedOn?: string[];
  value: Record<string, unknown>;
}

/** Two computers changed the same item at once. The newest is in use. */
export interface Conflict {
  id: string;
  itemId: string;
  scope: SyncItem["scope"];
  /** The version that was replaced. */
  lost: SyncItem;
  /** The item as it is now, if it still exists. */
  current: SyncItem | null;
  foundOn: string;
  foundAtMillis: number;
}

export interface SyncedItems {
  status: { connected: boolean; pending: number; lastError?: string } | null;
  items: SyncItem[];
  deviceId: string;
}

/** Something on this computer that can be synced. */
export interface ShareCandidate {
  item: SyncItem;
  label: string;
  group:
    | "Look"
    | "Settings"
    | "Apps"
    | "Developer tools"
    | "App settings"
    | "Games"
    | "Game saves"
    | "Extensions"
    | "Bookmarks"
    | "Fonts"
    | "Dotfiles"
    | "Folders"
    | "SSH keys"
    | "Wi-Fi"
    | "Default browser";
  detail?: string;
  synced: boolean;
  /** SSH keys and Wi-Fi networks: only synced when turned on one by one. */
  sensitive?: boolean;
  /** Apps: each OS it installs on, or the app installed there instead. */
  runsOn?: { os: "macos" | "windows" | "linux"; instead?: string }[];
}

export interface ClipboardState {
  enabled: boolean;
  available: boolean;
  entries: {
    id: string;
    value: {
      kind?: "text" | "image";
      text?: string;
      blob?: string;
      width?: number;
      height?: number;
      bytes?: number;
      from: string;
      fromName: string;
      at: number;
    };
  }[];
}

/** Slipstra's own version and update progress. */
export type UpdateReport = { current: string } & (
  | { state: "disabled" | "idle" | "checking" | "upToDate" }
  | { state: "downloading" | "ready"; version: string }
  | { state: "failed"; message: string }
);

/** The agent's Move overview (crates/agent/src/moving.rs). */
export interface MoveOverview {
  stage: "review" | "done" | null;
  progress: { running: boolean; done: number; total: number; current: string; entryId?: string };
  steps: {
    itemId: string;
    action: "add" | "update" | "remove";
    description: string;
    skip?: string;
    canChoose: boolean;
    /** A generated catalog match that waits for the person to say it's the right app. */
    check?: {
      app: string;
      name: string;
      manager: string;
      managerLabel: string;
      package: string;
      confidence?: number;
      homepage?: string;
    };
  }[];
  choices: { id: string; name: string }[];
}

/** An app update (crates/apply/src/appliers/update.rs AppUpdate). */
export interface AppUpdate {
  app: string;
  name: string;
  manager: string;
  current: string | null;
  latest: string | null;
  canRollBack: boolean;
}

/** One thing left to do after a Move (crates/agent/src/brief.rs). */
export interface BriefTask {
  id: string;
  kind: "sign_in" | "default_browser" | "failed" | "sign_out";
  title: string;
  detail: string;
  /** The item it's about, for its icon. */
  itemId?: string;
  /** The button's label, when Slipstra can open something for it. */
  action?: string;
  done: boolean;
}

export interface Brief {
  tasks: BriefTask[];
  open: number;
}
