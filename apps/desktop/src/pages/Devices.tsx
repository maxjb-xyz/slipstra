import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useCallback, useEffect, useState } from "react";
import type {
  AccountState,
  Conflict,
  DeviceSummary,
  ShareCandidate,
  SyncedItems,
  SyncItem,
} from "../types";

/** The account on this computer, refreshed while it waits for approval. */
export function useAccount() {
  const [account, setAccount] = useState<AccountState | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<AccountState | null>("account").then(
      (a) => {
        setAccount(a);
        setError(null);
      },
      (e) => setError(String(e)),
    );
  }, []);

  useEffect(load, [load]);

  // While waiting for approval, check every few seconds.
  useEffect(() => {
    if (account?.status !== "pending" && !(account?.status === "approved" && !account.hasVault)) {
      return;
    }
    const id = setInterval(load, 4000);
    return () => clearInterval(id);
  }, [account, load]);

  return { account, setAccount, error, reload: load };
}

/** Whether this computer is signed in and approved, so it can sync. */
export function canSync(account: AccountState | null | undefined): boolean {
  return account?.status === "approved" && account.hasVault;
}

export function osName(os: string): string {
  return { macos: "macOS", windows: "Windows", linux: "Linux" }[os] ?? os;
}

/** Sign in, wait for or give approval, and manage the computers on the account. */
export function Computers() {
  const { account, setAccount, error, reload } = useAccount();
  const [recovery, setRecovery] = useState<string | null>(null);

  if (account === undefined && !error) return null;
  return (
    <>
      {error && (
        <section className="panel">
          <p className="error">{error}</p>
        </section>
      )}
      {recovery && <RecoveryCode code={recovery} onDone={() => setRecovery(null)} />}
      {!recovery && (account === null || account?.status === "revoked") && (
        <SignIn
          onSignedIn={(a, code) => {
            setAccount(a);
            setRecovery(code);
          }}
        />
      )}
      {!recovery && account?.status === "pending" && <Waiting account={account} onDone={reload} />}
      {!recovery && account?.status === "approved" && (
        <DeviceList account={account} onSignedOut={reload} />
      )}
    </>
  );
}

/** What from this computer goes to the others, and what's kept as it is here. */
export function YourSetup({ onSignIn }: { onSignIn: () => void }) {
  const { account } = useAccount();
  if (account === undefined) return null;
  if (!canSync(account)) return <SignInFirst onSignIn={onSignIn} />;
  return (
    <>
      <WhatToSync />
      <OnThisComputer />
    </>
  );
}

export function SignInFirst({ onSignIn }: { onSignIn: () => void }) {
  return (
    <section className="panel">
      <h2>Sign in to sync</h2>
      <p className="muted">
        Sign in on this computer and your other ones, and Slipstra keeps your apps, settings and
        files the same on all of them.
      </p>
      <div className="row">
        <button type="button" className="btn-primary" onClick={onSignIn}>
          Sign in
        </button>
      </div>
    </section>
  );
}

function SignIn({
  onSignedIn,
}: {
  onSignedIn: (a: AccountState, recoveryCode: string | null) => void;
}) {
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
        onSignedIn(r.state, r.recoveryCode);
      }
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="panel">
      <h2>Sign in to sync</h2>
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
              <input placeholder="Laptop" value={name} onChange={(e) => setName(e.target.value)} />
            </label>
          </>
        )}
        {error && <p className="error">{error}</p>}
        <button type="submit" className="btn-primary" disabled={busy}>
          {sent ? "Sign in" : "Email me a code"}
        </button>
      </form>
    </section>
  );
}

function RecoveryCode({ code, onDone }: { code: string; onDone: () => void }) {
  const [saved, setSaved] = useState(false);
  return (
    <section className="panel">
      <h2>Save your recovery code</h2>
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
    </section>
  );
}

function Waiting({ account, onDone }: { account: AccountState; onDone: () => void }) {
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);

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
    <section className="panel">
      <h2>Approve this computer</h2>
      <p>
        On a computer you already use, open Slipstra, go to Computers and approve the one showing:
      </p>
      <p className="fingerprint">{account.fingerprint}</p>
      <p className="muted">This page updates by itself once it's approved.</p>
      <details>
        <summary>No other computer? Use your recovery code</summary>
        <form className="form" onSubmit={recover}>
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
    </section>
  );
}

function DeviceList({ account, onSignedOut }: { account: AccountState; onSignedOut: () => void }) {
  const [devices, setDevices] = useState<DeviceSummary[]>([]);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<DeviceSummary[]>("devices").then(setDevices, (e) => setError(String(e)));
  }, []);

  useEffect(() => {
    load();
    const id = setInterval(load, 5000);
    return () => clearInterval(id);
  }, [load]);

  async function run(cmd: string, deviceId?: string) {
    setError(null);
    try {
      await invoke(cmd, deviceId ? { deviceId } : {});
      setConfirming(null);
      if (cmd === "sign_out") onSignedOut();
      else load();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <section className="panel">
      <p className="muted">
        Signed in as {account.email}. Each computer keeps its own key; a new one needs approval from
        one you already use.
      </p>
      {error && <p className="error">{error}</p>}
      <ul className="list devices">
        {devices.map((d) => (
          <li key={d.id}>
            <div className="machine">
              <span className="machine-icon">
                <ComputerIcon />
              </span>
              <div>
                <div className="machine-name">
                  {d.name} {d.thisDevice && <span className="pill">This computer</span>}
                </div>
                <div className="machine-meta">
                  <span className={d.status === "approved" ? "status-dot" : "status-dot wait"} />
                  {d.status === "approved" ? "Syncing" : "Waiting for approval"} · {osName(d.os)}
                </div>
              </div>
            </div>
            {d.status === "pending" && confirming !== d.id && (
              <button type="button" className="btn-primary" onClick={() => setConfirming(d.id)}>
                Approve
              </button>
            )}
            {d.status === "pending" && confirming === d.id && (
              <div className="confirm">
                <span>
                  Does that computer show <strong>{d.fingerprint}</strong>?
                </span>
                <button
                  type="button"
                  className="btn-primary"
                  onClick={() => run("approve_device", d.id)}
                >
                  Yes, approve
                </button>
                <button type="button" className="btn-secondary" onClick={() => setConfirming(null)}>
                  No
                </button>
              </div>
            )}
            {d.status === "approved" && !d.thisDevice && confirming !== d.id && (
              <button type="button" className="btn-secondary" onClick={() => setConfirming(d.id)}>
                Remove
              </button>
            )}
            {d.status === "approved" && !d.thisDevice && confirming === d.id && (
              <div className="confirm">
                <span className="muted">It stops syncing and is signed out.</span>
                <button
                  type="button"
                  className="btn-primary"
                  onClick={() => run("revoke_device", d.id)}
                >
                  Remove
                </button>
                <button type="button" className="btn-secondary" onClick={() => setConfirming(null)}>
                  Cancel
                </button>
              </div>
            )}
          </li>
        ))}
      </ul>
      <button type="button" className="btn-secondary" onClick={() => run("sign_out")}>
        Sign out of this computer
      </button>
    </section>
  );
}

/** Pick what from this computer goes to the others. Unticking stops syncing; nothing is
 * uninstalled. */
function WhatToSync() {
  const [candidates, setCandidates] = useState<ShareCandidate[] | null>(null);
  const [ticked, setTicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<ShareCandidate[]>("share_candidates").then(
      (c) => {
        setCandidates(c);
        setTicked(new Set(c.filter((x) => x.synced).map((x) => x.item.id)));
      },
      (e) => setError(String(e)),
    );
  }, []);

  useEffect(load, [load]);

  if (!candidates) {
    return (
      <section className="panel">
        <p className="muted">{error ?? "Looking at this computer…"}</p>
      </section>
    );
  }

  const add = candidates.filter((c) => !c.synced && ticked.has(c.item.id));
  const stop = candidates.filter((c) => c.synced && !ticked.has(c.item.id));
  const toggle = (id: string) => {
    const next = new Set(ticked);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    setTicked(next);
    setSaved(null);
  };

  async function save() {
    setBusy(true);
    setError(null);
    try {
      if (add.length) await invoke("set_synced", { items: add.map((c) => c.item), synced: true });
      if (stop.length)
        await invoke("set_synced", { items: stop.map((c) => c.item), synced: false });
      setSaved(
        `Saved. ${add.length} started and ${stop.length} stopped syncing. Your other computers pick this up in a few seconds.`,
      );
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const groups = [
    "Look",
    "Settings",
    "Apps",
    "Developer tools",
    "App settings",
    "Games",
    "Game saves",
    "Extensions",
    "Bookmarks",
    "Fonts",
    "Dotfiles",
    "SSH keys",
  ] as const;
  return (
    <section className="panel">
      <p className="muted">
        Ticked things go to your other computers, even ones on another system: an app that doesn't
        run there is swapped for its closest match. Unticking stops syncing and never uninstalls
        anything.
      </p>
      {candidates.length === 0 && (
        <p className="muted">Nothing on this computer that Slipstra can sync yet.</p>
      )}
      {groups.map((g) => {
        const rows = candidates.filter((c) => c.group === g);
        if (!rows.length) return null;
        return (
          <div key={g}>
            <h3>{g}</h3>
            {g === "SSH keys" && (
              <p className="muted">
                A key you tick goes to your other computers, end-to-end encrypted. A different key
                with the same name on another computer is never replaced.
              </p>
            )}
            <ul className="list share">
              {rows.map((c) => (
                <li key={c.item.id}>
                  <label>
                    <input
                      type="checkbox"
                      checked={ticked.has(c.item.id)}
                      onChange={() => toggle(c.item.id)}
                    />{" "}
                    {c.label}
                    {c.detail && <span className="muted detail">{c.detail}</span>}
                  </label>
                </li>
              ))}
            </ul>
          </div>
        );
      })}
      {error && <p className="error">{error}</p>}
      {saved && <p className="muted">{saved}</p>}
      <div className="row sticky-actions">
        <button
          type="button"
          className="btn-primary"
          onClick={save}
          disabled={busy || (!add.length && !stop.length)}
        >
          {busy ? "Saving…" : "Save"}
        </button>
        <button
          type="button"
          className="btn-secondary"
          onClick={() => setTicked(new Set(candidates.map((c) => c.item.id)))}
        >
          Tick all
        </button>
      </div>
    </section>
  );
}

function itemName(item: SyncItem): string {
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
    <section className="panel">
      <h2>Changed in two places at once</h2>
      <p className="muted">
        Two of your computers changed these at the same time. The newest change is in use
        everywhere. Pick the other one if that's what you meant.
      </p>
      <ul className="list conflicts">
        {conflicts.map((c) => {
          const name = c.current ? itemName(c.current) : itemName(c.lost);
          return (
            <li key={c.id}>
              <div>
                <strong>{name}</strong>
                <div className="muted">
                  In use: {describe(c.current)} · from {madeOn(c.current?.version, names)}
                </div>
                <div className="muted">
                  Other: {describe(c.lost)} · from {madeOn(c.lost.version, names)}
                </div>
              </div>
              <div className="actions">
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={busy === c.id}
                  onClick={() => resolve(c.id, false)}
                >
                  Keep
                </button>
                <button
                  type="button"
                  className="btn-primary"
                  disabled={busy === c.id}
                  onClick={() => resolve(c.id, true)}
                >
                  Use the other
                </button>
              </div>
            </li>
          );
        })}
      </ul>
      {error && <p className="error">{error}</p>}
    </section>
  );
}

/** Synced items, with "keep this computer as it is" for each. */
function OnThisComputer() {
  const [data, setData] = useState<SyncedItems | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<SyncedItems>("synced_items").then(setData, (e) => setError(String(e)));
  }, []);

  useEffect(() => {
    load();
    const id = setInterval(load, 5000);
    return () => clearInterval(id);
  }, [load]);

  if (!data) return null;
  const mine = (i: SyncItem) =>
    i.scope.layer === "device" && i.scope.deviceId === data.deviceId && !i.deleted;
  const shared = data.items.filter(
    (i) =>
      i.scope.layer !== "device" &&
      !i.deleted &&
      i.category !== "conflict" &&
      i.category !== "clipboard",
  );
  const ids = [...new Set(shared.map((i) => i.id))];

  async function setKept(id: string, skip: boolean) {
    setError(null);
    try {
      await invoke("skip_items", { itemIds: [id], skip });
      load();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <section className="panel">
      <h2>On this computer</h2>
      <p className="muted">
        Keep this computer as it is for any item, and changes from your other computers stop
        applying here. Undoing a synced change does this for you.
      </p>
      {ids.length === 0 && <p className="muted">Nothing is synced yet.</p>}
      <ul className="list devices">
        {ids.map((id) => {
          const item = shared.find((i) => i.id === id) as SyncItem;
          const kept = data.items.find((i) => i.id === id && mine(i));
          return (
            <li key={id}>
              <div>
                <strong>{itemName(item)}</strong>{" "}
                <span className="muted">· {kept ? "kept as it is here" : "syncing"}</span>
              </div>
              <button type="button" className="btn-secondary" onClick={() => setKept(id, !kept)}>
                {kept ? "Sync here again" : "Keep as it is"}
              </button>
            </li>
          );
        })}
      </ul>
      {error && <p className="error">{error}</p>}
    </section>
  );
}

function ComputerIcon() {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <rect x="3" y="4" width="18" height="12" rx="2" stroke="currentColor" strokeWidth="1.8" />
      <path d="M2 20h20" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
    </svg>
  );
}
