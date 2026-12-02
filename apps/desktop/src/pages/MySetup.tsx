import { invoke } from "@tauri-apps/api/core";
import { CircleCheck, Search, SearchX } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { Shared } from "../App";
import type { ShareCandidate, SyncItem } from "../types";
import { AppIcon, Card, Crumbs, Empty, Icon, Status, Tag, Toggle, TopBar } from "../ui";
import { itemName } from "./Devices";

type Group = ShareCandidate["group"];

const TABS: { name: string; groups: Group[] }[] = [
  { name: "Apps", groups: ["Apps"] },
  { name: "Settings", groups: ["Settings"] },
  { name: "Extensions", groups: ["Extensions", "Bookmarks"] },
  { name: "Look", groups: ["Look"] },
  { name: "Files", groups: ["App settings", "Dotfiles", "Fonts"] },
  { name: "Games", groups: ["Games", "Game saves"] },
  { name: "Developer", groups: ["Developer tools", "SSH keys"] },
];

/** The tab for synced items this computer keeps as they are. */
const EXCEPTIONS = "Exceptions";

/** What this computer has that can sync, with a switch for each. */
export function MySetup({ shared }: { shared: Shared }) {
  const [candidates, setCandidates] = useState<ShareCandidate[] | null>(null);
  const [tab, setTab] = useState("Apps");
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<ShareCandidate[]>("share_candidates").then(setCandidates, (e) => setError(String(e)));
  }, []);
  useEffect(load, [load]);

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

  const all = candidates ?? [];
  const inTab = (name: string) => {
    const t = TABS.find((x) => x.name === name);
    return all.filter((c) => t?.groups.includes(c.group));
  };
  const q = filter.trim().toLowerCase();
  const rows = (tab === EXCEPTIONS ? [] : inTab(tab)).filter(
    (c) => !q || c.label.toLowerCase().includes(q) || c.detail?.toLowerCase().includes(q),
  );
  const notSynced = rows.filter((c) => !c.synced && !c.sensitive);

  const hasDetail = rows.some((c) => c.detail);
  const syncedHere = rows.filter((c) => c.synced).length;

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
              />
            </label>
            <button
              type="button"
              className="btn-primary"
              disabled={busy !== null || notSynced.length === 0}
              onClick={() => set(notSynced, true)}
              title={
                notSynced.length ? undefined : `Every one of these ${tab.toLowerCase()} is synced`
              }
            >
              <Icon icon={CircleCheck} size={14} />
              {notSynced.length ? `Sync all ${notSynced.length}` : "All synced"}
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
              onClick={() => {
                setTab(name);
                setFilter("");
              }}
            >
              {name}
              {n !== undefined && <span className="count">{candidates === null ? "" : n}</span>}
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
            {candidates === null ? (
              <Empty>
                <span className="hint-line center">
                  <span className="spinner" />
                  Looking at this computer…
                </span>
              </Empty>
            ) : rows.length === 0 ? (
              <Empty icon={SearchX} title={q ? "Nothing matches" : `No ${tab.toLowerCase()} found`}>
                {q
                  ? `Nothing in ${tab.toLowerCase()} matches "${filter}".`
                  : "Slipstra didn't find any on this computer it knows how to sync yet."}
              </Empty>
            ) : (
              <table className="t">
                <thead>
                  <tr>
                    <th>Name</th>
                    {hasDetail && <th>Details</th>}
                    <th>Goes to</th>
                    <th className="right shrink">Sync</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((c) => (
                    <tr key={c.item.id}>
                      <td>
                        <span className="name-cell">
                          <AppIcon
                            id={c.item.id.startsWith("app:") ? c.item.id : undefined}
                            name={c.label}
                            kind={iconKind(c.group)}
                          />
                          {c.label}
                          {c.sensitive && !c.synced && <Tag>Turn on one by one</Tag>}
                        </span>
                      </td>
                      {hasDetail && <td className="muted-cell">{c.detail ?? ""}</td>}
                      <td className="muted-cell">{c.synced ? scopeText(c.item) : "Only here"}</td>
                      <td className="right">
                        <Toggle
                          on={c.synced}
                          label={`Sync ${c.label}`}
                          disabled={busy !== null}
                          onChange={(on) => set([c], on)}
                        />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            {rows.length > 0 && (
              <div className="card-foot">
                <span>
                  {syncedHere} of {rows.length} synced. Turning one off stops syncing it. Nothing is
                  uninstalled or removed.
                </span>
              </div>
            )}
          </Card>
        )}
      </div>
    </>
  );
}

function iconKind(group: Group) {
  if (group === "Apps" || group === "Developer tools") return "app" as const;
  if (group === "Extensions") return "extension" as const;
  if (group === "Games" || group === "Game saves") return "game" as const;
  if (group === "Settings") return "setting" as const;
  if (group === "Look") return "look" as const;
  if (group === "Fonts") return "font" as const;
  if (group === "SSH keys") return "key" as const;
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
        <Empty>
          <span className="hint-line center">
            <span className="spinner" />
            Loading…
          </span>
        </Empty>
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
