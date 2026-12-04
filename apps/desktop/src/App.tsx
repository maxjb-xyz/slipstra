import { invoke } from "@tauri-apps/api/core";
import {
  ArrowRightLeft,
  Clipboard as ClipboardIcon,
  Download,
  History,
  House,
  type LucideIcon,
  MonitorSmartphone,
  Settings as SettingsIcon,
  SlidersHorizontal,
} from "lucide-react";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { Clipboard } from "./pages/Clipboard";
import { Devices } from "./pages/Devices";
import { Home } from "./pages/Home";
import { Move, MoveGuide, useMove } from "./pages/Move";
import { MySetup } from "./pages/MySetup";
import { Settings } from "./pages/Settings";
import { Timeline } from "./pages/Timeline";
import { Updates } from "./pages/Updates";
import { Welcome } from "./pages/Welcome";
import type { AccountState, AppUpdate, DeviceSummary, SyncedItems } from "./types";
import {
  AppIconsProvider,
  Icon,
  isMac,
  Logo,
  useAgentChange,
  useWindowFrame,
  WindowControls,
} from "./ui";

export type Page =
  | "Overview"
  | "Move"
  | "My Setup"
  | "Devices"
  | "Timeline"
  | "Clipboard"
  | "Updates"
  | "Settings";

const NAV: { page: Page; icon: LucideIcon }[] = [
  { page: "Overview", icon: House },
  { page: "Move", icon: ArrowRightLeft },
  { page: "My Setup", icon: SlidersHorizontal },
  { page: "Devices", icon: MonitorSmartphone },
  { page: "Timeline", icon: History },
  { page: "Clipboard", icon: ClipboardIcon },
  { page: "Updates", icon: Download },
];

/** Pages that need this computer signed in and approved; they show the welcome until then. */
const NEEDS_ACCOUNT: Page[] = ["Overview", "Move", "My Setup", "Devices", "Clipboard"];

/** What several pages show: the account, the computers, the synced items and app updates. */
export interface Shared {
  account: AccountState | null | undefined;
  devices: DeviceSummary[];
  sync: SyncedItems | null;
  updates: AppUpdate[] | null;
  agentRunning: boolean;
  reload: () => void;
  reloadUpdates: () => void;
}

export function canSync(account: AccountState | null | undefined): boolean {
  return account?.status === "approved" && !!account.hasVault;
}

/** Synced item ids that apply everywhere (not this computer's own overrides or records). */
export function syncedIds(sync: SyncedItems | null): Set<string> {
  return new Set(
    (sync?.items ?? [])
      .filter(
        (i) =>
          !i.deleted &&
          i.scope.layer !== "device" &&
          i.category !== "conflict" &&
          i.category !== "clipboard",
      )
      .map((i) => i.id),
  );
}

function useShared(): Shared {
  const [account, setAccount] = useState<AccountState | null | undefined>(undefined);
  const [devices, setDevices] = useState<DeviceSummary[]>([]);
  const [sync, setSync] = useState<SyncedItems | null>(null);
  const [updates, setUpdates] = useState<AppUpdate[] | null>(null);
  const agentRunning = useAgentAlive();

  const reload = useCallback(() => {
    // A failed answer here is not "the agent is down": that's useAgentAlive's call alone.
    invoke<AccountState | null>("account").then(
      (a) => {
        setAccount(a);
        if (canSync(a)) {
          invoke<DeviceSummary[]>("devices").then(setDevices, () => {});
          invoke<SyncedItems>("synced_items").then(setSync, () => {});
        }
      },
      () => {},
    );
  }, []);
  const reloadUpdates = useCallback(() => {
    invoke<AppUpdate[]>("app_updates").then(setUpdates, () => setUpdates([]));
  }, []);

  useEffect(() => {
    reload();
    reloadUpdates();
    const id = setInterval(reload, 30000);
    return () => clearInterval(id);
  }, [reload, reloadUpdates]);
  useAgentChange(reload);

  return { account, devices, sync, updates, agentRunning, reload, reloadUpdates };
}

/** How long the agent must be unreachable before the app says it isn't running. */
const DOWN_AFTER_MS = 12000;

/**
 * Whether the background agent is running, from a ping of its own rather than from whether
 * some request failed. A single slow or failed ping (the agent restarting for an update, a
 * busy moment) never shows the banner: only an agent that has been unreachable for
 * DOWN_AFTER_MS does, and the first answer hides it again.
 */
function useAgentAlive(): boolean {
  const [running, setRunning] = useState(true);
  useEffect(() => {
    let stopped = false;
    let failingSince: number | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const check = async () => {
      let state: string;
      try {
        state = await invoke<string>("agent_alive");
      } catch {
        state = "down";
      }
      if (stopped) return;
      if (state === "down") {
        failingSince ??= Date.now();
        if (Date.now() - failingSince >= DOWN_AFTER_MS) setRunning(false);
      } else {
        failingSince = null;
        setRunning(true);
      }
      // Look again sooner while it's failing, so the banner goes as soon as it's back.
      timer = setTimeout(check, failingSince === null ? 10000 : 2000);
    };
    void check();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, []);
  return running;
}

export function App() {
  useWindowFrame();
  return (
    <AppIconsProvider>
      <Shell />
      <WindowControls />
    </AppIconsProvider>
  );
}

function Shell() {
  const [page, setPage] = useState<Page>("Overview");
  const shared = useShared();
  const move = useMove();
  // This computer is new and its Move is waiting for the person, or running.
  const moveHere = move.overview?.stage === "review" || !!move.overview?.progress.running;
  // A Move that just finished stays on its Finish step, with what's left to do, until the
  // person closes it.
  const [closedFinish, setClosedFinish] = useState(false);
  const justMoved = !!move.overview?.progress.entryId && !closedFinish;
  const signedIn = canSync(shared.account);
  // A new computer with a Move to review goes straight to it, once: it's the first thing to
  // do here, and nothing is brought over until the person has gone through it.
  const [shownMove, setShownMove] = useState(false);
  useEffect(() => {
    if (moveHere && !shownMove) {
      setShownMove(true);
      setPage("Move");
    }
  }, [moveHere, shownMove]);
  const waiting = shared.devices.filter((d) => d.status === "pending").length;

  const counts: Partial<Record<Page, number>> = {
    "My Setup": signedIn ? syncedIds(shared.sync).size : undefined,
    Devices: signedIn ? shared.devices.filter((d) => d.status === "approved").length : undefined,
    Updates: shared.updates?.length || undefined,
  };
  const dots: Partial<Record<Page, string>> = {
    Move: moveHere ? "Ready to bring your setup here" : undefined,
    Devices: waiting ? "A computer is waiting for approval" : undefined,
  };

  useShortcuts(setPage);

  // The Move on a new computer takes the whole window, like an installer.
  if (page === "Move" && (moveHere || justMoved) && move.overview) {
    return (
      <Move
        overview={move.overview}
        onChange={move.reload}
        onClose={() => {
          if (justMoved && !moveHere) setClosedFinish(true);
          setPage("Overview");
        }}
      />
    );
  }

  return (
    <div className="shell">
      <div className="window-strip" data-tauri-drag-region />
      <nav className="sidebar" aria-label="Main">
        <div className="sidebar-chrome" data-tauri-drag-region />
        <div className="brand" data-tauri-drag-region>
          <Logo size={22} />
          Slipstra
        </div>
        {NAV.map((n, i) => (
          <NavItem
            key={n.page}
            icon={n.icon}
            active={page === n.page}
            onClick={() => setPage(n.page)}
            shortcut={`${modKey()}${i + 1}`}
          >
            {n.page}
            {dots[n.page] ? (
              <span className="nav-dot" title={dots[n.page]} />
            ) : (
              counts[n.page] !== undefined && <span className="nav-count">{counts[n.page]}</span>
            )}
          </NavItem>
        ))}
        <div className="nav-spacer" data-tauri-drag-region />
        <NavItem
          icon={SettingsIcon}
          active={page === "Settings"}
          onClick={() => setPage("Settings")}
          shortcut={`${modKey()},`}
        >
          Settings
        </NavItem>
        <AccountFooter shared={shared} onClick={() => setPage("Settings")} />
      </nav>
      <div className="main">
        {!shared.agentRunning && (
          <div className="agent-down">
            Slipstra's background service isn't running, so nothing syncs right now. Quit and open
            Slipstra again to restart it.
          </div>
        )}
        <div className="route" key={page}>
          <Route page={page} go={setPage} shared={shared} moveHere={moveHere} />
        </div>
      </div>
    </div>
  );
}

function Route({
  page,
  go,
  shared,
  moveHere,
}: {
  page: Page;
  go: (p: Page) => void;
  shared: Shared;
  moveHere: boolean;
}) {
  if (shared.account === undefined) return null;
  if (NEEDS_ACCOUNT.includes(page) && !canSync(shared.account)) {
    return <Welcome title={page} shared={shared} />;
  }
  switch (page) {
    case "Overview":
      return <Home go={go} shared={shared} moveHere={moveHere} />;
    case "Move":
      return <MoveGuide shared={shared} go={go} />;
    case "My Setup":
      return <MySetup shared={shared} />;
    case "Devices":
      return <Devices shared={shared} go={go} />;
    case "Timeline":
      return <Timeline />;
    case "Clipboard":
      return <Clipboard />;
    case "Updates":
      return <Updates shared={shared} />;
    case "Settings":
      return <Settings shared={shared} />;
    default:
      return null;
  }
}

/** "⌘" on a Mac, "Ctrl+" elsewhere, for showing shortcuts. */
function modKey(): string {
  return isMac() ? "⌘" : "Ctrl+";
}

/**
 * Keyboard shortcuts, like a native app's menu: ⌘1–⌘7 (Ctrl elsewhere) for the pages in
 * order, ⌘, for Settings, ⌘F to filter the page's list. The browser's own reload, find and
 * context menu are kept out of the way, so the window never behaves like a web page.
 */
function useShortcuts(go: (p: Page) => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = isMac() ? e.metaKey : e.ctrlKey;
      if (!mod || e.altKey) return;
      const n = Number(e.key);
      const target = NAV[n - 1];
      if (n >= 1 && target) {
        e.preventDefault();
        go(target.page);
      } else if (e.key === ",") {
        e.preventDefault();
        go("Settings");
      } else if (e.key.toLowerCase() === "f") {
        e.preventDefault();
        document.querySelector<HTMLInputElement>(".search input")?.focus();
      } else if (e.key.toLowerCase() === "r" || e.key.toLowerCase() === "p") {
        e.preventDefault();
      }
    };
    const onMenu = (e: MouseEvent) => {
      const t = e.target as HTMLElement;
      // Text you can edit or copy keeps its menu.
      if (!t.closest("input, textarea, .code, .clip-text, .mono, .fingerprint")) e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("contextmenu", onMenu);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("contextmenu", onMenu);
    };
  }, [go]);
}

function NavItem({
  icon,
  active,
  onClick,
  shortcut,
  children,
}: {
  icon: LucideIcon;
  active: boolean;
  onClick: () => void;
  shortcut?: string;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      className={active ? "nav-item active" : "nav-item"}
      aria-current={active ? "page" : undefined}
      aria-keyshortcuts={shortcut}
      title={shortcut}
      onClick={onClick}
    >
      <Icon icon={icon} />
      {children}
    </button>
  );
}

function AccountFooter({ shared, onClick }: { shared: Shared; onClick: () => void }) {
  const a = shared.account;
  const name = a?.email ?? "Not signed in";
  const sub = !a
    ? "Sign in to sync"
    : a.status === "pending"
      ? "Waiting for approval"
      : canSync(a)
        ? "Personal · Free"
        : "Finishing sign-in";
  return (
    <button type="button" className="account" onClick={onClick}>
      <span className="avatar">{(a?.email[0] ?? "?").toUpperCase()}</span>
      <span style={{ minWidth: 0 }}>
        <div className="account-name">{name}</div>
        <div className="account-sub">{sub}</div>
      </span>
    </button>
  );
}
