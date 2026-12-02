import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Shared } from "../App";
import type { ShareCandidate, SyncItem } from "../types";
import { Card, Crumbs, Empty, Icon, Status, Tile, Toggle, TopBar } from "../ui";
import { itemName } from "./Devices";

type Group = ShareCandidate["group"];

const TABS: { name: string; groups: Group[]; icon: string; hint: string }[] = [
  { name: "Apps", groups: ["Apps"], icon: "setup", hint: "installed" },
  { name: "Settings", groups: ["Settings"], icon: "settings", hint: "found" },
  { name: "Extensions", groups: ["Extensions"], icon: "globe", hint: "in Chrome" },
  { name: "Look", groups: ["Look"], icon: "setup", hint: "" },
  {
    name: "Files",
    groups: ["App settings", "Dotfiles", "Bookmarks", "Fonts"],
    icon: "folder",
    hint: "files",
  },
  { name: "Games", groups: ["Games", "Game saves"], icon: "game", hint: "games" },
  {
    name: "Developer",
    groups: ["Developer tools", "SSH keys"],
    icon: "terminal",
    hint: "tools",
  },
];

/** What this computer has that can sync, with a switch for each. */
export function MySetup({ shared }: { shared: Shared }) {
  const [candidates, setCandidates] = useState<ShareCandidate[] | null>(null);
  const [tab, setTab] = useState("Apps");
  const [filter, setFilter] = useState("");
  const [menu, setMenu] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const load = useCallback(() => {
    invoke<ShareCandidate[]>("share_candidates").then(setCandidates, (e) => setError(String(e)));
  }, []);
  useEffect(load, [load]);

  useEffect(() => {
    if (!menu) return;
    const close = (e: MouseEvent) => {
      if (!menuRef.current?.contains(e.target as Node)) setMenu(false);
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [menu]);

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
  const rows = (tab === "This computer" ? [] : inTab(tab)).filter(
    (c) => !q || c.label.toLowerCase().includes(q) || c.detail?.toLowerCase().includes(q),
  );
  const notSynced = rows.filter((c) => !c.synced && !c.sensitive);

  return (
    <>
      <TopBar title={<Crumbs parts={["My Setup", tab]} />}>
        <label className="search">
          <Icon name="search" size={14} />
          <input
            placeholder={`Filter ${tab.toLowerCase()}`}
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
          />
        </label>
        <div className="menu-wrap" ref={menuRef}>
          <button type="button" className="btn-primary" onClick={() => setMenu(!menu)}>
            <Icon name="plus" size={14} />
            Add to sync
            <Icon name="chevron" size={13} />
          </button>
          {menu && (
            <div className="menu" role="menu">
              <div className="menu-label">ADD TO SYNC</div>
              {TABS.filter((t) => t.name !== "Apps").map((t) => {
                const n = inTab(t.name).length;
                return (
                  <button
                    key={t.name}
                    type="button"
                    role="menuitem"
                    className="menu-item"
                    onClick={() => {
                      setTab(t.name);
                      setMenu(false);
                    }}
                  >
                    <Icon name={t.icon} size={15} />
                    {t.name === "Files" ? "Files and app settings" : t.name}
                    <span className="hint">
                      {n ? `${n}${t.hint ? ` ${t.hint}` : ""}` : "None found"}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
        </div>
      </TopBar>
      <nav className="tabs" aria-label="Kinds">
        {[...TABS.map((t) => t.name), "This computer"].map((name) => {
          const n = name === "This computer" ? undefined : inTab(name).length;
          const on =
            name === "This computer" ? undefined : inTab(name).filter((c) => c.synced).length;
          return (
            <button
              key={name}
              type="button"
              className={tab === name ? "tab active" : "tab"}
              onClick={() => setTab(name)}
            >
              {name}
              {n !== undefined && <span className="count">{n ? `${on}/${n}` : "–"}</span>}
            </button>
          );
        })}
      </nav>
      <div className="page">
        {error && <div className="banner danger">{error}</div>}
        {tab === "This computer" ? (
          <OnThisComputer shared={shared} />
        ) : (
          <Card>
            {candidates === null ? (
              <Empty>Looking at this computer…</Empty>
            ) : rows.length === 0 ? (
              <Empty>
                {q ? "Nothing matches." : `No ${tab.toLowerCase()} found on this computer.`}
              </Empty>
            ) : (
              <table className="t">
                <thead>
                  <tr>
                    <th>Name</th>
                    <th>Details</th>
                    <th>Goes to</th>
                    <th>Status</th>
                    <th className="right shrink">Sync</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((c) => (
                    <tr key={c.item.id}>
                      <td>
                        <span className="name-cell">
                          <Tile name={c.label} icon={tileIcon(c.group)} />
                          {c.label}
                        </span>
                      </td>
                      <td className="mono">{c.detail ?? kindLabel(c.group)}</td>
                      <td className="muted-cell">{scopeText(c.item)}</td>
                      <td>
                        {c.synced ? (
                          <Status tone="ok">Synced</Status>
                        ) : (
                          <Status tone="idle">
                            {c.sensitive ? "Off, pick one by one" : "Off"}
                          </Status>
                        )}
                      </td>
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
                  {rows.filter((c) => c.synced).length} of {rows.length} synced. Turning one off
                  stops syncing; nothing is uninstalled.
                </span>
                {notSynced.length > 0 && (
                  <button
                    type="button"
                    className="btn-secondary btn-small"
                    disabled={busy !== null}
                    onClick={() => set(notSynced, true)}
                  >
                    Sync all {notSynced.length}
                  </button>
                )}
              </div>
            )}
          </Card>
        )}
      </div>
    </>
  );
}

function tileIcon(group: Group): string | undefined {
  if (group === "Apps" || group === "Extensions" || group === "Games") return undefined;
  if (group === "Settings" || group === "Look") return "settings";
  if (group === "Game saves") return "game";
  if (group === "Fonts") return "font";
  if (group === "SSH keys") return "key";
  if (group === "Developer tools") return "terminal";
  return "folder";
}

function kindLabel(group: Group): string {
  return group === "Apps" ? "App" : group.replace(/s$/, "");
}

function scopeText(item: SyncItem): string {
  if (item.scope.layer === "os")
    return `${{ macos: "macOS", windows: "Windows", linux: "Linux" }[item.scope.os] ?? item.scope.os} only`;
  if (item.scope.layer === "device") return "This computer";
  return "All computers";
}

/** Synced items, with "keep this computer as it is" for each. */
function OnThisComputer({ shared }: { shared: Shared }) {
  const [error, setError] = useState<string | null>(null);
  const data = shared.sync;
  if (!data)
    return (
      <Card>
        <Empty>Loading…</Empty>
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
    <Card title="Changes from your other computers" count={ids.length}>
      {ids.length === 0 ? (
        <Empty>Nothing is synced yet.</Empty>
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
                  <td className="strong">{itemName(item)}</td>
                  <td className="muted-cell">{item.category.replace("_", " ")}</td>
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
