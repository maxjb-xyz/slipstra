import { invoke } from "@tauri-apps/api/core";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { Clipboard } from "./pages/Clipboard";
import { Computers, SignInFirst } from "./pages/Devices";
import { Discover } from "./pages/Discover";
import { Home } from "./pages/Home";
import { Move, useMove } from "./pages/Move";
import { MySetup } from "./pages/MySetup";
import { Settings } from "./pages/Settings";
import { Timeline } from "./pages/Timeline";
import { Updates } from "./pages/Updates";
import type { AccountState, AppUpdate, DeviceSummary, SyncedItems } from "./types";
import { Icon } from "./ui";

export type Page =
  | "Overview"
  | "Move"
  | "My Setup"
  | "Devices"
  | "Timeline"
  | "Clipboard"
  | "Updates"
  | "Discover"
  | "Settings";

const NAV: { page: Page; icon: string }[] = [
  { page: "Overview", icon: "home" },
  { page: "Move", icon: "move" },
  { page: "My Setup", icon: "setup" },
  { page: "Devices", icon: "devices" },
  { page: "Timeline", icon: "clock" },
  { page: "Clipboard", icon: "clipboard" },
  { page: "Updates", icon: "download" },
  { page: "Discover", icon: "compass" },
];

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
  const [agentRunning, setAgentRunning] = useState(true);

  const reload = useCallback(() => {
    invoke<AccountState | null>("account").then(
      (a) => {
        setAccount(a);
        setAgentRunning(true);
        if (canSync(a)) {
          invoke<DeviceSummary[]>("devices").then(setDevices, () => {});
          invoke<SyncedItems>("synced_items").then(setSync, () => {});
        }
      },
      () => setAgentRunning(false),
    );
  }, []);
  const reloadUpdates = useCallback(() => {
    invoke<AppUpdate[]>("app_updates").then(setUpdates, () => setUpdates([]));
  }, []);

  useEffect(() => {
    reload();
    reloadUpdates();
    const id = setInterval(reload, 5000);
    return () => clearInterval(id);
  }, [reload, reloadUpdates]);

  return { account, devices, sync, updates, agentRunning, reload, reloadUpdates };
}

export function App() {
  const [page, setPage] = useState<Page>("Overview");
  const shared = useShared();
  const move = useMove();
  const moving = move.overview?.stage === "review" || !!move.overview?.progress.running;
  const signedIn = canSync(shared.account);

  const counts: Partial<Record<Page, number>> = {
    "My Setup": signedIn ? syncedIds(shared.sync).size : undefined,
    Devices: signedIn ? shared.devices.length : undefined,
    Updates: shared.updates?.length || undefined,
  };

  if (page === "Move" && move.overview) {
    return (
      <Move overview={move.overview} onChange={move.reload} onClose={() => setPage("Overview")} />
    );
  }

  return (
    <div className="shell">
      <nav className="sidebar" aria-label="Main">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true" />
          Slipstra
        </div>
        {NAV.filter((n) => n.page !== "Move" || moving).map((n) => (
          <NavItem
            key={n.page}
            icon={n.icon}
            active={page === n.page}
            onClick={() => setPage(n.page)}
          >
            {n.page}
            {n.page === "Move" && <span className="nav-dot" title="Waiting for you" />}
            {counts[n.page] !== undefined && <span className="nav-count">{counts[n.page]}</span>}
          </NavItem>
        ))}
        <div className="nav-spacer" />
        <NavItem icon="settings" active={page === "Settings"} onClick={() => setPage("Settings")}>
          Settings
        </NavItem>
        <AccountFooter shared={shared} onClick={() => setPage("Devices")} />
      </nav>
      <div className="main">
        {!shared.agentRunning && (
          <div className="page" style={{ flex: "none", paddingBottom: 0 }}>
            <div className="banner danger">
              Slipstra's background service isn't running, so nothing syncs right now. Restart
              Slipstra to start it again.
            </div>
          </div>
        )}
        <Route page={page} go={setPage} shared={shared} moving={moving} />
      </div>
    </div>
  );
}

function Route({
  page,
  go,
  shared,
  moving,
}: {
  page: Page;
  go: (p: Page) => void;
  shared: Shared;
  moving: boolean;
}) {
  const gate = (node: ReactNode, title: string) =>
    shared.account === undefined ? null : canSync(shared.account) ? (
      node
    ) : (
      <SignInFirst title={title} onSignIn={() => go("Devices")} />
    );
  switch (page) {
    case "Overview":
      return <Home go={go} shared={shared} moving={moving} />;
    case "My Setup":
      return gate(<MySetup shared={shared} />, "My Setup");
    case "Devices":
      return <Computers shared={shared} />;
    case "Timeline":
      return <Timeline />;
    case "Clipboard":
      return gate(<Clipboard />, "Clipboard");
    case "Updates":
      return <Updates shared={shared} />;
    case "Discover":
      return <Discover shared={shared} />;
    case "Settings":
      return <Settings shared={shared} />;
    default:
      return null;
  }
}

function NavItem({
  icon,
  active,
  onClick,
  children,
}: {
  icon: string;
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      className={active ? "nav-item active" : "nav-item"}
      aria-current={active ? "page" : undefined}
      onClick={onClick}
    >
      <Icon name={icon} />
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
    <button type="button" className="account nav-item" onClick={onClick}>
      <span className="avatar">{(a?.email[0] ?? "?").toUpperCase()}</span>
      <span style={{ minWidth: 0 }}>
        <div className="account-name">{name}</div>
        <div className="account-sub">{sub}</div>
      </span>
    </button>
  );
}
