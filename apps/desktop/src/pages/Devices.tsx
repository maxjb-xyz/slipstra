import { invoke } from "@tauri-apps/api/core";
import { Check, Plus, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { Page, Shared } from "../App";
import type { Conflict, DeviceSummary, SyncItem } from "../types";
import { Card, Icon, OsLogo, osName, Status, Tag, TopBar, useAgentChange, when } from "../ui";

/** The computers on the account: approve new ones, see each one, remove one. */
export function Devices({ shared, go }: { shared: Shared; go: (p: Page) => void }) {
  const approved = shared.devices.filter((d) => d.status === "approved");
  return (
    <>
      <TopBar title="Devices">
        <button type="button" className="btn-primary" onClick={() => go("Move")}>
          <Icon icon={Plus} size={14} />
          Add device
        </button>
      </TopBar>
      <div className="page">
        <PendingApprovals shared={shared} />
        <Card title="Your devices" count={approved.length}>
          <DeviceTable devices={approved} shared={shared} manage />
        </Card>
        <Conflicts />
      </div>
    </>
  );
}

/** Computers that signed in and wait for the person to approve them from here. */
export function PendingApprovals({ shared }: { shared: Shared }) {
  const [error, setError] = useState<string | null>(null);
  const pending = shared.devices.filter((d) => d.status === "pending");
  if (!pending.length) return null;
  async function approve(deviceId: string) {
    setError(null);
    try {
      await invoke("approve_device", { deviceId });
      shared.reload();
    } catch (e) {
      setError(String(e));
    }
  }
  return (
    <>
      {pending.map((d) => (
        <div className="approve" key={d.id}>
          <span className="approve-icon">
            <OsLogo os={d.os} size={18} />
          </span>
          <div className="approve-text">
            <div className="strong">{d.name} wants to join</div>
            <div className="muted">
              Approve it only if it shows <span className="mono-inline">{d.fingerprint}</span>. It
              gets your synced setup.
            </div>
          </div>
          <button
            type="button"
            className="btn-secondary"
            onClick={() => invoke("revoke_device", { deviceId: d.id }).then(shared.reload)}
          >
            Deny
          </button>
          <button type="button" className="btn-primary" onClick={() => approve(d.id)}>
            <Icon icon={Check} size={14} />
            Approve
          </button>
        </div>
      ))}
      {error && <div className="banner danger">{error}</div>}
    </>
  );
}

/** The approved computers on the account, with remove when `manage` is set. */
export function DeviceTable({
  devices,
  shared,
  manage,
}: {
  devices: DeviceSummary[];
  shared: Shared;
  manage?: boolean;
}) {
  const [confirming, setConfirming] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const syncing = !!shared.sync?.status?.pending;

  async function remove(deviceId: string) {
    setError(null);
    try {
      await invoke("revoke_device", { deviceId });
      setConfirming(null);
      shared.reload();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <>
      <table className="t">
        <thead>
          <tr>
            <th>Name</th>
            <th>Operating system</th>
            {manage && <th>Security code</th>}
            <th>Added</th>
            <th className="right">Status</th>
            {manage && <th className="shrink" />}
          </tr>
        </thead>
        <tbody>
          {devices.map((d) => (
            <tr key={d.id}>
              <td>
                <span className="name-cell">
                  <OsLogo os={d.os} />
                  {d.name}
                  {d.thisDevice && <Tag>This computer</Tag>}
                </span>
              </td>
              <td className="muted-cell">{osName(d.os)}</td>
              {manage && <td className="mono">{d.fingerprint}</td>}
              <td className="muted-cell nowrap">{when(d.createdAt)}</td>
              <td className="right">
                {d.thisDevice && syncing ? (
                  <Status tone="warn">Syncing</Status>
                ) : (
                  <Status tone="ok">Synced</Status>
                )}
              </td>
              {manage && (
                <td className="right shrink">
                  {d.thisDevice ? null : confirming === d.id ? (
                    <span className="row nowrap" style={{ justifyContent: "flex-end" }}>
                      <span className="muted">Stop syncing it?</span>
                      <button
                        type="button"
                        className="btn-danger btn-small"
                        onClick={() => remove(d.id)}
                      >
                        Remove
                      </button>
                      <button
                        type="button"
                        className="btn-secondary btn-small"
                        onClick={() => setConfirming(null)}
                      >
                        Cancel
                      </button>
                    </span>
                  ) : (
                    <button
                      type="button"
                      className="btn-ghost btn-small"
                      aria-label={`Remove ${d.name}`}
                      title="Remove"
                      onClick={() => setConfirming(d.id)}
                    >
                      <Icon icon={Trash2} size={14} />
                    </button>
                  )}
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
      {error && <div className="card-foot error">{error}</div>}
    </>
  );
}

export function itemName(item: SyncItem): string {
  const name = item.value.name;
  if (typeof name === "string") return name;
  if (item.id.startsWith("app_config:")) return `${item.value.app} ${item.value.file}`;
  if (item.id.startsWith("game_save:")) return `${item.value.game} saves`;
  if (item.id.startsWith("setting:")) {
    const words = item.id.slice("setting:".length).replace(/-/g, " ");
    return `${words[0]?.toUpperCase()}${words.slice(1)}`;
  }
  if (item.id === "look:wallpaper") return "Wallpaper";
  if (item.id === "look:accent-color") return "Accent color";
  if (item.id === "look:idle-lock") return "Lock the screen after";
  if (item.id === "look:screensaver") return "Screen saver";
  if (typeof item.value.path === "string") return item.value.path;
  if (typeof item.value.file === "string") return item.value.file;
  if (typeof item.value.browser === "string" && item.id.startsWith("bookmarks:")) {
    const b = item.value.browser;
    return `${b[0]?.toUpperCase()}${b.slice(1)} bookmarks`;
  }
  if (item.id === "look:dark-mode") return "Light or dark mode";
  return item.id.replace(/^[a-z]+:/, "");
}

/** A short, readable summary of what one version of an item holds. */
function describe(item: SyncItem | null): string {
  if (!item) return "Nothing";
  if (item.deleted) return "Removed";
  const v = item.value;
  if (typeof v.dark === "boolean") return v.dark ? "Dark mode" : "Light mode";
  if (typeof v.accent === "string") return `${v.accent[0]?.toUpperCase()}${v.accent.slice(1)}`;
  if (typeof v.minutes === "number") return v.minutes === 0 ? "Never" : `${v.minutes} min`;
  if (typeof v.enabled === "boolean") return v.enabled ? "On" : "Off";
  if (typeof v.on === "boolean") return v.on ? "On" : "Off";
  if (typeof v.game === "string") {
    return typeof v.bytes === "number" ? `Saves (${v.bytes.toLocaleString()} bytes)` : "Saves";
  }
  if (typeof v.path === "string") {
    if (typeof v.content === "string") {
      const flat = v.content.split(/\s+/).filter(Boolean).join(" ");
      return `${v.path}: "${flat.length > 40 ? `${flat.slice(0, 40)}…` : flat}"`;
    }
    const bytes = typeof v.bytes === "number" ? v.bytes : null;
    return bytes === null ? v.path : `${v.path} (${bytes.toLocaleString()} bytes)`;
  }
  const text = JSON.stringify(v);
  return text.length > 60 ? `${text.slice(0, 57)}…` : text;
}

/** The computer that made a version: the node at the end of its clock stamp. */
function madeOn(version: string | undefined, names: Map<string, string>): string {
  const node = version?.split("-").slice(2).join("-") ?? "";
  return names.get(node) ?? "another computer";
}

/** Changes two computers made at once. The newest is in use; the other can be picked. */
export function Conflicts() {
  const [conflicts, setConflicts] = useState<Conflict[]>([]);
  const [names, setNames] = useState<Map<string, string>>(new Map());
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<Conflict[]>("conflicts").then(setConflicts, (e) => setError(String(e)));
  }, []);

  useEffect(() => {
    load();
    invoke<DeviceSummary[]>("devices").then(
      (d) => setNames(new Map(d.map((x) => [x.id, x.thisDevice ? "this computer" : x.name]))),
      () => {},
    );
    const id = setInterval(load, 30000);
    return () => clearInterval(id);
  }, [load]);
  useAgentChange(load);

  async function resolve(id: string, useOther: boolean) {
    setBusy(id);
    setError(null);
    try {
      await invoke("resolve_conflict", { id, useOther });
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  if (conflicts.length === 0 && !error) return null;
  return (
    <Card title="Changed in two places at once" count={conflicts.length}>
      <table className="t">
        <thead>
          <tr>
            <th>Item</th>
            <th>In use</th>
            <th>Other version</th>
            <th className="right" />
          </tr>
        </thead>
        <tbody>
          {conflicts.map((c) => (
            <tr key={c.id}>
              <td className="strong">{c.current ? itemName(c.current) : itemName(c.lost)}</td>
              <td>
                {describe(c.current)}{" "}
                <span className="muted">· {madeOn(c.current?.version, names)}</span>
              </td>
              <td>
                {describe(c.lost)} <span className="muted">· {madeOn(c.lost.version, names)}</span>
              </td>
              <td className="right">
                <span className="row" style={{ justifyContent: "flex-end" }}>
                  <button
                    type="button"
                    className="btn-secondary btn-small"
                    disabled={busy === c.id}
                    onClick={() => resolve(c.id, false)}
                  >
                    Keep
                  </button>
                  <button
                    type="button"
                    className="btn-primary btn-small"
                    disabled={busy === c.id}
                    onClick={() => resolve(c.id, true)}
                  >
                    Use the other
                  </button>
                </span>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {error && <div className="card-foot error">{error}</div>}
    </Card>
  );
}

export type { SyncItem };
