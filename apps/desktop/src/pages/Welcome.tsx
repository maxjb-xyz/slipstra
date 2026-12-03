import { invoke } from "@tauri-apps/api/core";
import { ArrowRight, Check, Lock, Mail, MonitorCheck, RotateCcw } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { canSync, type Shared } from "../App";
import type { AccountState } from "../types";
import { Icon, Logo, TopBar, useAgentChange } from "../ui";

/**
 * Sign in, save the recovery code and get approved: shown in place of any page that needs
 * this computer to sync, so there's one obvious way in.
 */
export function Welcome({ title, shared }: { title: string; shared: Shared }) {
  const [recovery, setRecovery] = useState<string | null>(null);
  const { account } = shared;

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
  } else if (!account || account.status === "revoked") {
    body = (
      <SignIn
        onSignedIn={(code) => {
          setRecovery(code);
          shared.reload();
        }}
      />
    );
  } else if (!canSync(account)) {
    body = <Waiting account={account} onDone={shared.reload} />;
  }

  return (
    <>
      <TopBar title={title} />
      <div className="page center">{body}</div>
    </>
  );
}

function Panel({
  title,
  lead,
  children,
}: {
  title: string;
  lead: string;
  children: React.ReactNode;
}) {
  return (
    <div className="welcome">
      <Logo size={56} />
      <h1>{title}</h1>
      <p className="lead">{lead}</p>
      <div className="welcome-body">{children}</div>
    </div>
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
    <Panel
      title="Your setup, on every computer"
      lead="Sign in on each of your computers and Slipstra keeps your apps, settings and files the same on all of them."
    >
      <form className="form" onSubmit={submit}>
        <label>
          Email
          <input
            type="email"
            required
            placeholder="you@example.com"
            value={email}
            disabled={sent}
            onChange={(e) => setEmail(e.target.value)}
          />
        </label>
        {sent && (
          <>
            <p className="hint-line">
              <Icon icon={Mail} size={14} />
              We sent a 6-digit code to {email}.
              <button type="button" className="btn-link" onClick={() => setSent(false)}>
                Change
              </button>
            </p>
            <label>
              Code
              <input
                inputMode="numeric"
                pattern="[0-9]{6}"
                required
                placeholder="123456"
                value={code}
                onChange={(e) => setCode(e.target.value.trim())}
              />
            </label>
            <label>
              Name for this computer
              <input
                placeholder="MacBook Pro"
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
            </label>
          </>
        )}
        {error && <p className="error">{error}</p>}
        <button type="submit" className="btn-primary btn-wide" disabled={busy}>
          {busy ? "One moment…" : sent ? "Sign in" : "Continue with email"}
          {!busy && <Icon icon={ArrowRight} size={14} />}
        </button>
      </form>
      <p className="fine">
        <Icon icon={Lock} size={13} />
        Encrypted on this computer before it leaves. Slipstra can't read your setup.
      </p>
    </Panel>
  );
}

function RecoveryCode({ code, onDone }: { code: string; onDone: () => void }) {
  const [saved, setSaved] = useState(false);
  const [copied, setCopied] = useState(false);
  return (
    <Panel
      title="Save your recovery code"
      lead="If you ever lose every computer signed in to Slipstra, this code is the only way back into your setup. Nobody else can recover it, and it's shown only once."
    >
      <div className="code-box">
        <pre className="code">{code}</pre>
        <button
          type="button"
          className="btn-secondary btn-small"
          onClick={() => navigator.clipboard.writeText(code).then(() => setCopied(true))}
        >
          {copied && <Icon icon={Check} size={13} />}
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
      <label className="check">
        <input type="checkbox" checked={saved} onChange={(e) => setSaved(e.target.checked)} />I
        saved it in my password manager or wrote it down
      </label>
      <button type="button" className="btn-primary btn-wide" disabled={!saved} onClick={onDone}>
        Continue
      </button>
    </Panel>
  );
}

function Waiting({ account, onDone }: { account: AccountState; onDone: () => void }) {
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [recovering, setRecovering] = useState(false);

  useEffect(() => {
    const id = setInterval(onDone, 15000);
    return () => clearInterval(id);
  }, [onDone]);
  useAgentChange(onDone);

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
    <Panel
      title="Approve this computer"
      lead="On a computer you already use, open Slipstra. It asks you to approve this one: type this code there."
    >
      <p className="fingerprint">{account.approvalCode ?? account.fingerprint}</p>
      <p className="hint-line center">
        <span className="spinner" />
        Waiting for approval. This page moves on by itself.
      </p>
      {!recovering ? (
        <button type="button" className="btn-link" onClick={() => setRecovering(true)}>
          <Icon icon={RotateCcw} size={13} /> No other computer? Use your recovery code
        </button>
      ) : (
        <form className="form" onSubmit={recover}>
          <label>
            Recovery code
            <input
              placeholder="XXXXX-XXXXX-…"
              value={code}
              onChange={(e) => setCode(e.target.value)}
            />
          </label>
          {error && <p className="error">{error}</p>}
          <button type="submit" className="btn-secondary btn-wide">
            <Icon icon={MonitorCheck} size={14} />
            Approve with recovery code
          </button>
        </form>
      )}
    </Panel>
  );
}
