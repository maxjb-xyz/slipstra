import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useCallback, useEffect, useState } from "react";
import type { AccountState, DeviceSummary } from "../types";

/** Sign in, wait for or give approval, and manage the computers on the account. */
export function Devices() {
  const [account, setAccount] = useState<AccountState | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const [recovery, setRecovery] = useState<string | null>(null);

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
      {!recovery && account?.status === "pending" && <Waiting account={account} onDone={load} />}
      {!recovery && account?.status === "approved" && (
        <DeviceList account={account} onSignedOut={load} />
      )}
    </>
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
        On a computer you already use, open Slipstra, go to Devices and approve the one showing:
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
      <h2>Your computers</h2>
      <p className="muted">Signed in as {account.email}</p>
      {error && <p className="error">{error}</p>}
      <ul className="list devices">
        {devices.map((d) => (
          <li key={d.id}>
            <div>
              <strong>{d.name}</strong> <span className="muted">· {d.os}</span>
              {d.thisDevice && <span className="muted"> · this computer</span>}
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
            {d.status === "approved" && !d.thisDevice && (
              <button
                type="button"
                className="btn-secondary"
                onClick={() => run("revoke_device", d.id)}
              >
                Sign out
              </button>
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
