import { invoke } from "@tauri-apps/api/core";
import { CircleCheck, FolderPlus, Search, SearchX } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { Shared } from "../App";
import type { ShareCandidate, SyncItem } from "../types";
import {
  ACCENT_COLORS,
  AppIcon,
  Card,
  Crumbs,
  Empty,
  Icon,
  isMac,
  Kbd,
  RunsOn,
  SkeletonRows,
  Status,
  Tag,
  Toggle,
  TopBar,
  useAgentChange,
} from "../ui";
import { itemName } from "./Devices";

type Group = ShareCandidate["group"];

/** Tabs by what people think of together, each listing its kinds in this order. */
const TABS: { name: string; groups: Group[]; note: string }[] = [
  {
    name: "Apps",
    groups: ["Apps", "Developer tools", "Games"],
    note: "Apps install on your other computers, or the app that stands in for them there.",
  },
  {
    name: "Look & settings",
    groups: ["Look", "Fonts", "Settings", "Wi-Fi"],
    note: "Your wallpaper, colors, fonts and system settings follow you to every computer. Wi-Fi networks come along only when you turn each one on.",
  },
  {
    name: "Browser",
    groups: ["Default browser", "Extensions", "Bookmarks"],
    note: "Your default browser, extensions and bookmarks show up on your other computers.",
  },
  {
    name: "Files",
    groups: ["Folders", "App settings", "Dotfiles", "Game saves", "SSH keys"],
    note: "Folders you add are copied to the same place on your other computers, encrypted on the way.",
  },
];

/** The tab for synced items this computer keeps as they are. */
const EXCEPTIONS = "Kept as is here";

/** The list from last time, shown at once when the page opens again while it reloads. */
let lastCandidates: ShareCandidate[] | null = null;

/** What this computer has that can sync, with a switch for each. */
export function MySetup({ shared }: { shared: Shared }) {
  const [candidates, setCandidatesState] = useState<ShareCandidate[] | null>(lastCandidates);
  const setCandidates = useCallback(
    (next: ShareCandidate[] | null | ((cs: ShareCandidate[] | null) => ShareCandidate[] | null)) =>
      setCandidatesState((cs) => {
        const value = typeof next === "function" ? next(cs) : next;
        lastCandidates = value;
        return value;
      }),
    [],
  );
  const [tab, setTab] = useState("Apps");
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<ShareCandidate[]>("share_candidates").then(setCandidates, (e) => setError(String(e)));
  }, [setCandidates]);
  useEffect(load, [load]);
  // The agent rescans in the background and says when something changed.
  useAgentChange(load);

  async function set(items: ShareCandidate[], on: boolean) {
    setBusy(items.length === 1 ? (items[0]?.item.id ?? null) : "all");
    setError(null);
    try {
      await invoke("set_synced", { items: items.map((c) => c.item), synced: on });
      setCandidates(
        (cs) =>
          cs?.map((c) => (items.some((i) => i.item.id === c.item.id) ? { ...c, synced: on } : c)) ??
          null,
      );
      shared.reload();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  async function addFolder() {
    setBusy("folder");
    setError(null);
    try {
      const added = await invoke<string | null>("add_folder");
      if (added) load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  const all = candidates ?? [];
  const current = TABS.find((x) => x.name === tab);
  const inTab = (name: string) => {
    const t = TABS.find((x) => x.name === name);
    return all.filter((c) => t?.groups.includes(c.group));
  };
  const q = filter.trim().toLowerCase();
  const rows = (tab === EXCEPTIONS ? [] : inTab(tab)).filter(
    (c) => !q || c.label.toLowerCase().includes(q) || c.detail?.toLowerCase().includes(q),
  );
  const notSynced = rows.filter((c) => !c.synced && !c.sensitive);
  const syncedHere = rows.filter((c) => c.synced).length;
  const sections = (current?.groups ?? [])
    .map((g) => ({ group: g, rows: rows.filter((c) => c.group === g) }))
    .filter((s) => s.rows.length > 0 || (s.group === "Folders" && !q));
  const showHeads = sections.length > 1;

  return (
    <>
      <TopBar title={<Crumbs parts={["My Setup", tab]} />}>
        {tab !== EXCEPTIONS && (
          <>
            <label className="search">
              <Icon icon={Search} size={14} />
              <input
                placeholder={`Filter ${tab.toLowerCase()}`}
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
                onKeyDown={(e) => e.key === "Escape" && setFilter("")}
              />
              <Kbd>{isMac() ? "⌘F" : "Ctrl F"}</Kbd>
            </label>
            <button
              type="button"
              className="btn-primary"
              disabled={busy !== null || notSynced.length === 0}
              onClick={() => set(notSynced, true)}
              title={
                notSynced.length
                  ? `Turn on syncing for the ${notSynced.length} shown here that aren't synced yet`
                  : "Everything shown here is synced"
              }
            >
              <Icon icon={CircleCheck} size={14} />
              {notSynced.length ? `Sync ${notSynced.length} more` : "All synced"}
            </button>
          </>
        )}
      </TopBar>
      <nav className="tabs" aria-label="Kinds">
        {[...TABS.map((t) => t.name), EXCEPTIONS].map((name) => {
          const n = name === EXCEPTIONS ? undefined : inTab(name).length;
          return (
            <button
              key={name}
              type="button"
              className={tab === name ? "tab active" : "tab"}
              aria-pressed={tab === name}
              onClick={() => {
                setTab(name);
                setFilter("");
              }}
            >
              {name}
              {n !== undefined && candidates !== null && <span className="count">{n}</span>}
            </button>
          );
        })}
      </nav>
      <div className="page">
        {error && <div className="banner danger">{error}</div>}
        {tab === EXCEPTIONS ? (
          <OnThisComputer shared={shared} />
        ) : (
          <Card>
            <div className="card-note setup-note">
              {current?.note} Switch one on to sync it; switching it off stops syncing and removes
              nothing.
            </div>
            {candidates === null ? (
              <SkeletonRows rows={8} />
            ) : rows.length === 0 && !sections.length ? (
              <Empty icon={SearchX} title={q ? "Nothing matches" : `No ${tab.toLowerCase()} found`}>
                {q
                  ? `Nothing in ${tab.toLowerCase()} matches "${filter}".`
                  : "Slipstra didn't find any on this computer it knows how to sync yet."}
              </Empty>
            ) : (
              sections.map((sec) => (
                <section key={sec.group}>
                  {(showHeads || sec.group === "Folders") && (
                    <div className="section-head">
                      {sec.group}
                      <span className="count">{sec.rows.length || ""}</span>
                      {sec.group === "Folders" && (
                        <button
                          type="button"
                          className="btn-ghost btn-small push-right"
                          disabled={busy !== null}
                          onClick={addFolder}
                        >
                          <Icon icon={FolderPlus} size={14} />
                          {busy === "folder" ? "Adding…" : "Add folder"}
                        </button>
                      )}
                    </div>
                  )}
                  {sec.rows.length === 0 ? (
                    <div className="card-note faint">
                      Add a folder like Documents or a projects folder to keep it on every computer.
                    </div>
                  ) : (
                    <SetupTable
                      rows={sec.rows}
                      busy={busy}
                      onSet={(c, on) => set([c], on)}
                      apps={sec.group === "Apps" || sec.group === "Developer tools"}
                    />
                  )}
                </section>
              ))
            )}
            {rows.length > 0 && (
              <div className="card-foot">
                <span>
                  {syncedHere} of {rows.length} synced
                </span>
                {tab === "Apps" && (
                  <span className="setup-legend">
                    <span>
                      <span className="os-chip">
                        <RunsOnDot />
                      </span>
                      Installs there
                    </span>
                    <span>
                      <span className="os-chip alt">
                        <RunsOnDot />
                      </span>
                      Another app stands in
                    </span>
                  </span>
                )}
              </div>
            )}
          </Card>
        )}
      </div>
    </>
  );
}

function RunsOnDot() {
  return <span className="sdot" style={{ background: "currentColor", width: 5, height: 5 }} />;
}

function SetupTable({
  rows,
  busy,
  onSet,
  apps,
}: {
  rows: ShareCandidate[];
  busy: string | null;
  onSet: (c: ShareCandidate, on: boolean) => void;
  apps: boolean;
}) {
  const hasDetail = rows.some((c) => c.detail);
  return (
    <table className="t fixed">
      <colgroup>
        <col />
        {hasDetail && <col style={{ width: "26%" }} />}
        {apps && <col style={{ width: 108 }} />}
        <col style={{ width: 140 }} />
        <col style={{ width: 64 }} />
      </colgroup>
      <thead>
        <tr>
          <th>Name</th>
          {hasDetail && <th>Details</th>}
          {apps && <th>Runs on</th>}
          <th>Syncs to</th>
          <th className="right">Sync</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((c) => (
          <tr key={c.item.id}>
            <td>
              <span className="name-cell ellipsis">
                <AppIcon
                  id={c.item.id.startsWith("app:") ? c.item.id : undefined}
                  name={c.label}
                  kind={iconKind(c.group)}
                  size={26}
                />
                <span className="ellipsis">{c.label}</span>
                {c.sensitive && !c.synced && <Tag>Turn on one by one</Tag>}
              </span>
            </td>
            {hasDetail && <td className="muted-cell ellipsis">{detail(c)}</td>}
            {apps && <td>{c.runsOn?.length ? <RunsOn runsOn={c.runsOn} /> : null}</td>}
            <td className="muted-cell">{c.synced ? scopeText(c.item) : "Not synced"}</td>
            <td className="right">
              <Toggle
                on={c.synced}
                label={`Sync ${c.label}`}
                disabled={busy !== null}
                onChange={(on) => onSet(c, on)}
              />
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/** The detail column, with a color swatch for the accent. */
function detail(c: ShareCandidate) {
  const accent = c.item.value.accent;
  if (c.item.id === "look:accent-color" && typeof accent === "string") {
    return (
      <>
        <span className="swatch" style={{ background: ACCENT_COLORS[accent] ?? "#888" }} />
        {c.detail}
      </>
    );
  }
  return c.detail ?? "";
}

function iconKind(group: Group) {
  if (group === "Apps" || group === "Developer tools") return "app" as const;
  if (group === "Extensions") return "extension" as const;
  if (group === "Games" || group === "Game saves") return "game" as const;
  if (group === "Settings") return "setting" as const;
  if (group === "Look") return "look" as const;
  if (group === "Fonts") return "font" as const;
  if (group === "Folders") return "folder" as const;
  if (group === "SSH keys") return "key" as const;
  if (group === "Wi-Fi") return "wifi" as const;
  if (group === "Default browser") return "browser" as const;
  return "file" as const;
}

function scopeText(item: SyncItem): string {
  if (item.scope.layer === "os")
    return `${{ macos: "macOS", windows: "Windows", linux: "Linux" }[item.scope.os] ?? item.scope.os} only`;
  if (item.scope.layer === "device") return "This computer";
  return "All computers";
}

const CATEGORY_KIND: Record<
  string,
  "app" | "extension" | "game" | "setting" | "look" | "file" | "font" | "dev"
> = {
  app: "app",
  extension: "extension",
  game_save: "game",
  setting: "setting",
  look: "look",
  font: "font",
  dev: "dev",
};

const CATEGORY_NAME: Record<string, string> = {
  app: "App",
  extension: "Extension",
  game_save: "Game save",
  setting: "Setting",
  look: "Look",
  font: "Font",
  dev: "Developer",
  file: "File",
  app_config: "App setting",
};

/** Synced items, with "keep this computer as it is" for each. */
function OnThisComputer({ shared }: { shared: Shared }) {
  const [error, setError] = useState<string | null>(null);
  const data = shared.sync;
  if (!data)
    return (
      <Card>
        <SkeletonRows rows={6} />
      </Card>
    );
  const mine = (i: SyncItem) =>
    i.scope.layer === "device" && i.scope.deviceId === data.deviceId && !i.deleted;
  const shared_ = data.items.filter(
    (i) =>
      i.scope.layer !== "device" &&
      !i.deleted &&
      i.category !== "conflict" &&
      i.category !== "clipboard",
  );
  const ids = [...new Set(shared_.map((i) => i.id))];

  async function setKept(id: string, skip: boolean) {
    setError(null);
    try {
      await invoke("skip_items", { itemIds: [id], skip });
      shared.reload();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <Card title="Synced items on this computer" count={ids.length}>
      <div className="card-note">
        Turn one off to keep this computer as it is for that item. Your other computers still sync
        it.
      </div>
      {ids.length === 0 ? (
        <Empty title="Nothing is synced yet">Turn things on in the other tabs.</Empty>
      ) : (
        <table className="t">
          <thead>
            <tr>
              <th>Item</th>
              <th>Kind</th>
              <th>On this computer</th>
              <th className="right shrink">Apply here</th>
            </tr>
          </thead>
          <tbody>
            {ids.map((id) => {
              const item = shared_.find((i) => i.id === id) as SyncItem;
              const kept = data.items.some((i) => i.id === id && mine(i));
              return (
                <tr key={id}>
                  <td>
                    <span className="name-cell">
                      <AppIcon
                        id={item.id.startsWith("app:") ? item.id : undefined}
                        name={itemName(item)}
                        kind={CATEGORY_KIND[item.category] ?? "file"}
                      />
                      {itemName(item)}
                    </span>
                  </td>
                  <td className="muted-cell">{CATEGORY_NAME[item.category] ?? item.category}</td>
                  <td>
                    {kept ? (
                      <Status tone="idle">Kept as it is here</Status>
                    ) : (
                      <Status tone="ok">Follows your other computers</Status>
                    )}
                  </td>
                  <td className="right">
                    <Toggle
                      on={!kept}
                      label={`Apply ${itemName(item)} here`}
                      onChange={(on) => setKept(id, !on)}
                    />
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
      {error && <div className="card-foot error">{error}</div>}
    </Card>
  );
}
