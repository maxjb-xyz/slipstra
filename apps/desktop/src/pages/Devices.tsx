import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useCallback, useEffect, useState } from "react";
import { canSync, type Shared } from "../App";
import type { AccountState, Conflict, DeviceSummary, SyncItem } from "../types";
import { Card, Icon, osIcon, osName, Status, Tag, TopBar, when } from "../ui";

/** Sign in, wait for or give approval, and manage the computers on the account. */
export function Computers({ shared }: { shared: Shared }) {
  const [recovery, setRecovery] = useState<string | null>(null);
  const { account } = shared;
  if (account === undefined) return <TopBar title="Devices" />;

  let body: React.ReactNode;
  if (recovery) {
    body = (
      <RecoveryCode
        code={recovery}
        onDone={() => {
          setRecovery(null);
          shared.reload();
        }}
      />
    );
  } else if (account === null || account.status === "revoked") {
    body = (
      <SignIn
        onSignedIn={(code) => {
          setRecovery(code);
          shared.reload();
        }}
      />
    );
  } else if (account.status === "pending" || !canSync(account)) {
    body = <Waiting account={account} onDone={shared.reload} />;
  } else {
    body = <DeviceCard shared={shared} />;
  }
  return (
    <>
      <TopBar title="Devices" />
      <div className="page">{body}</div>
    </>
  );
}

/** Shown on pages that only work once this computer syncs. */
export function SignInFirst({ title, onSignIn }: { title: string; onSignIn: () => void }) {
  return (
    <>
      <TopBar title={title}>
        <button type="button" className="btn-primary" onClick={onSignIn}>
          Sign in
        </button>
      </TopBar>
      <div className="page">
        <Card title="Sign in to sync">
          <div className="card-body">
            <p className="muted">
              Sign in on this computer and your other ones, and Slipstra keeps your apps, settings
              and files the same on all of them. Everything is encrypted before it leaves this
              computer.
            </p>
            <button type="button" className="btn-primary" onClick={onSignIn}>
              Sign in
            </button>
          </div>
        </Card>
      </div>
    </>
  );
}

function SignIn({ onSignedIn }: { onSignedIn: (recoveryCode: string | null) => void }) {
  const [email, setEmail] = useState("");
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const [sent, setSent] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      if (!sent) {
        await invoke("sign_in_start", { email });
        setSent(true);
      } else {
        const r = await invoke<{ state: AccountState; recoveryCode: string | null }>(
          "sign_in_finish",
          { email, code, deviceName: name.trim() || "My computer" },
        );
        onSignedIn(r.recoveryCode);
      }
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card title="Sign in">
      <div className="card-body">
        <p className="muted">
          Your setup is encrypted on this computer before it leaves. Slipstra can't read it.
        </p>
        <form className="form" onSubmit={submit}>
          <label>
            Email
            <input
              type="email"
              required
              value={email}
              disabled={sent}
              onChange={(e) => setEmail(e.target.value)}
            />
          </label>
          {sent && (
            <>
              <label>
                Code from the email
                <input
                  inputMode="numeric"
                  pattern="[0-9]{6}"
                  required
                  value={code}
                  onChange={(e) => setCode(e.target.value.trim())}
                />
              </label>
              <label>
                Name for this computer
                <input
                  placeholder="Laptop"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                />
              </label>
            </>
          )}
          {error && <p className="error">{error}</p>}
          <button type="submit" className="btn-primary" disabled={busy}>
            {sent ? "Sign in" : "Email me a code"}
          </button>
        </form>
      </div>
    </Card>
  );
}

function RecoveryCode({ code, onDone }: { code: string; onDone: () => void }) {
  const [saved, setSaved] = useState(false);
  return (
    <Card title="Save your recovery code">
      <div className="card-body">
        <p>
          If you lose every computer signed in to Slipstra, this code is the only way back into your
          synced setup. Not even Slipstra can recover it. It's shown only once.
        </p>
        <pre className="code">{code}</pre>
        <label className="check">
          <input type="checkbox" checked={saved} onChange={(e) => setSaved(e.target.checked)} />I
          wrote it down or saved it in my password manager
        </label>
        <button type="button" className="btn-primary" disabled={!saved} onClick={onDone}>
          Continue
        </button>
      </div>
    </Card>
  );
}

function Waiting({ account, onDone }: { account: AccountState; onDone: () => void }) {
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const id = setInterval(onDone, 4000);
    return () => clearInterval(id);
  }, [onDone]);

  async function recover(e: FormEvent) {
    e.preventDefault();
    try {
      await invoke("recover", { code });
      onDone();
    } catch (err) {
      setError(String(err));
    }
  }

  return (
    <Card title="Approve this computer">
      <div className="card-body">
        <p>
          On a computer you already use, open Slipstra, go to Devices and approve the one showing:
        </p>
        <p className="fingerprint">{account.fingerprint}</p>
        <p className="muted">This page updates by itself once it's approved.</p>
        <details>
          <summary>No other computer? Use your recovery code</summary>
          <form className="form" onSubmit={recover} style={{ marginTop: 12 }}>
            <input
              placeholder="XXXXX-XXXXX-…"
              value={code}
              onChange={(e) => setCode(e.target.value)}
            />
            {error && <p className="error">{error}</p>}
            <button type="submit" className="btn-secondary">
              Approve with recovery code
            </button>
          </form>
        </details>
      </div>
    </Card>
  );
}

function DeviceCard({ shared }: { shared: Shared }) {
  const [error, setError] = useState<string | null>(null);
  async function signOut() {
    setError(null);
    try {
      await invoke("sign_out");
      shared.reload();
    } catch (e) {
      setError(String(e));
    }
  }
  return (
    <>
      <Card
        title="Devices"
        count={shared.devices.length}
        actions={
          <button type="button" className="btn-secondary btn-small" onClick={signOut}>
            Sign out of this computer
          </button>
        }
      >
        <DeviceTable devices={shared.devices} shared={shared} manage />
        <div className="card-foot">
          <span>
            To add a computer, install Slipstra on it and sign in as {shared.account?.email}. It
            shows up here for you to approve.
          </span>
        </div>
      </Card>
      {error && <div className="banner danger">{error}</div>}
    </>
  );
}

/** The computers on the account, with approve and remove when `manage` is set. */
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

  async function run(cmd: string, deviceId: string) {
    setError(null);
    try {
      await invoke(cmd, { deviceId });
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
            <th>Key</th>
            <th>Added</th>
            <th className="right">Status</th>
          </tr>
        </thead>
        <tbody>
          {devices.map((d) => (
            <tr key={d.id}>
              <td>
                <span className="name-cell">
                  <Icon name={osIcon(d.os)} size={15} />
                  {d.name}
                  {d.thisDevice && <Tag>This computer</Tag>}
                </span>
              </td>
              <td>{osName(d.os)}</td>
              <td className="mono">{d.fingerprint}</td>
              <td className="muted-cell">{when(d.createdAt)}</td>
              <td className="right">
                {d.status === "pending" && confirming !== d.id && (
                  <span className="row" style={{ justifyContent: "flex-end" }}>
                    <Status tone="warn">Waiting</Status>
                    <button
                      type="button"
                      className="btn-primary btn-small"
                      onClick={() => setConfirming(d.id)}
                    >
                      Approve
                    </button>
                  </span>
                )}
                {d.status === "pending" && confirming === d.id && (
                  <span className="row" style={{ justifyContent: "flex-end" }}>
                    <span className="muted">Shows {d.fingerprint}?</span>
                    <button
                      type="button"
                      className="btn-primary btn-small"
                      onClick={() => run("approve_device", d.id)}
                    >
                      Yes, approve
                    </button>
                    <button
                      type="button"
                      className="btn-secondary btn-small"
                      onClick={() => setConfirming(null)}
                    >
                      No
                    </button>
                  </span>
                )}
                {d.status === "approved" && (!manage || d.thisDevice) && (
                  <Status tone="ok">Synced</Status>
                )}
                {d.status === "approved" && manage && !d.thisDevice && confirming !== d.id && (
                  <span className="row" style={{ justifyContent: "flex-end" }}>
                    <Status tone="ok">Synced</Status>
                    <button
                      type="button"
                      className="btn-secondary btn-small"
                      onClick={() => setConfirming(d.id)}
                    >
                      Remove
                    </button>
                  </span>
                )}
                {d.status === "approved" && manage && !d.thisDevice && confirming === d.id && (
                  <span className="row" style={{ justifyContent: "flex-end" }}>
                    <span className="muted">Stop syncing it?</span>
                    <button
                      type="button"
                      className="btn-primary btn-small"
                      onClick={() => run("revoke_device", d.id)}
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
                )}
              </td>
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
    const id = setInterval(load, 5000);
    return () => clearInterval(id);
  }, [load]);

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
