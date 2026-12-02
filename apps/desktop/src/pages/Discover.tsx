import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { sentence } from "../text";
import type { PublicItem, PublishedSetup, SetupWithPlan } from "../types";
import { canSync, useAccount } from "./Devices";

/**
 * Discover: setups other people shared, and a page of your own. Trying a setup shows exactly
 * what would change here first; publishing shows exactly what would be shared first.
 */
export function Discover() {
  const [open, setOpen] = useState<string | null>(null);
  return (
    <>
      {open ? <TrySetup link={open} onBack={() => setOpen(null)} /> : <Browse onOpen={setOpen} />}
      {!open && <ShareSection />}
    </>
  );
}

function Browse({ onOpen }: { onOpen: (link: string) => void }) {
  const [query, setQuery] = useState("");
  const [link, setLink] = useState("");
  const [setups, setSetups] = useState<PublishedSetup[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const search = useCallback((q: string) => {
    setError(null);
    invoke<{ setups: PublishedSetup[] }>("discover", { query: q }).then(
      (r) => setSetups(r.setups),
      (e) => setError(String(e)),
    );
  }, []);
  useEffect(() => search(""), [search]);

  return (
    <section className="panel">
      <h2>Try someone's setup</h2>
      <form
        className="row"
        onSubmit={(e) => {
          e.preventDefault();
          if (link.trim()) onOpen(link.trim());
        }}
      >
        <input
          aria-label="Setup link"
          placeholder="Paste a setup link"
          value={link}
          onChange={(e) => setLink(e.target.value)}
        />
        <button type="submit" className="btn-secondary" disabled={!link.trim()}>
          Open
        </button>
      </form>
      <form
        className="row"
        onSubmit={(e) => {
          e.preventDefault();
          search(query);
        }}
      >
        <input
          aria-label="Search setups"
          placeholder="Search, e.g. web dev"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <button type="submit" className="btn-secondary">
          Search
        </button>
      </form>
      {error && <p className="error">{error}</p>}
      {setups?.length === 0 && <p className="muted">No setups found.</p>}
      {setups && setups.length > 0 && (
        <ul className="list share">
          {setups.map((s) => (
            <li key={s.id}>
              <div>
                {s.title} <span className="muted">{s.itemCount} items</span>
                {s.description && <div className="muted">{sentence(s.description)}</div>}
              </div>
              <button type="button" className="btn-secondary" onClick={() => onOpen(s.id)}>
                See what changes
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function TrySetup({ link, onBack }: { link: string; onBack: () => void }) {
  const [setup, setSetup] = useState<SetupWithPlan | null>(null);
  const [off, setOff] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<SetupWithPlan>("setup_show", { link }).then(setSetup, (e) => setError(String(e)));
  }, [link]);

  async function bring() {
    setBusy(true);
    setError(null);
    try {
      await invoke("setup_try", { link, skip: [...off] });
      setDone(true);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const back = (
    <button type="button" className="btn-secondary" onClick={onBack}>
      Back to Discover
    </button>
  );
  if (error && !setup) {
    return (
      <section className="panel">
        <p className="error">{error}</p>
        {back}
      </section>
    );
  }
  if (!setup) {
    return (
      <section className="panel">
        <p className="muted">Checking what this setup would change here…</p>
      </section>
    );
  }
  if (done) {
    return (
      <section className="panel">
        <p>
          {setup.title} is coming over. The Timeline shows each change, and one click undoes it.
        </p>
        {back}
      </section>
    );
  }
  const ready = setup.steps.filter((s) => !s.skip);
  const cant = setup.steps.filter((s) => s.skip);
  const count = ready.length - ready.filter((s) => off.has(s.itemId)).length;
  return (
    <section className="panel">
      <h2>{setup.title}</h2>
      {setup.description && <p>{setup.description}</p>}
      {setup.steps.length === 0 ? (
        <p className="muted">You have all of this already.</p>
      ) : (
        <>
          <p className="muted">
            Nothing changes until you go ahead. These only come to this computer, not your others,
            and every step can be undone from the Timeline. Untick anything you don't want.
          </p>
          <ul className="list share">
            {ready.map((s) => (
              <li key={s.itemId}>
                <label>
                  <input
                    type="checkbox"
                    checked={!off.has(s.itemId)}
                    onChange={(e) => {
                      const next = new Set(off);
                      if (e.target.checked) next.delete(s.itemId);
                      else next.add(s.itemId);
                      setOff(next);
                    }}
                  />
                  {sentence(s.description)}
                </label>
              </li>
            ))}
          </ul>
          {cant.length > 0 && (
            <>
              <h3>Can't happen here</h3>
              <ul className="list">
                {cant.map((s) => (
                  <li key={s.itemId}>
                    {sentence(s.description)}
                    <div className="muted">{s.skip}</div>
                  </li>
                ))}
              </ul>
            </>
          )}
        </>
      )}
      {error && <p className="error">{error}</p>}
      <div className="row">
        {back}
        {count > 0 && (
          <button type="button" className="btn-primary" onClick={bring} disabled={busy}>
            {busy ? "Starting…" : `Bring over (${count} changes)`}
          </button>
        )}
      </div>
    </section>
  );
}

function ShareSection() {
  const { account } = useAccount();
  if (account === undefined) return null;
  if (!canSync(account)) {
    return (
      <section className="panel">
        <h2>Share your setup</h2>
        <p className="muted">Sign in to publish a page of your own apps and settings.</p>
      </section>
    );
  }
  return <ShareYours />;
}

function ShareYours() {
  const [items, setItems] = useState<PublicItem[] | null>(null);
  const [mine, setMine] = useState<PublishedSetup[]>([]);
  const [off, setOff] = useState<Set<string>>(new Set());
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [busy, setBusy] = useState(false);
  const [published, setPublished] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadMine = useCallback(() => {
    invoke<{ setups: PublishedSetup[] }>("my_setups").then(
      (r) => setMine(r.setups),
      () => setMine([]),
    );
  }, []);
  useEffect(() => {
    invoke<{ items: PublicItem[] }>("publish_preview").then(
      (r) => setItems(r.items),
      (e) => setError(String(e)),
    );
    loadMine();
  }, [loadMine]);

  async function publish() {
    setBusy(true);
    setError(null);
    try {
      const r = await invoke<{ url: string }>("publish_setup", {
        title,
        description,
        skip: [...off],
      });
      setPublished(r.url);
      loadMine();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function takeDown(id: string) {
    try {
      await invoke("unpublish_setup", { id });
      loadMine();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <section className="panel">
      <h2>Share your setup</h2>
      <p className="muted">
        A public page lists your apps, command-line tools, Chrome extensions, light or dark mode and
        OS settings, so others can try them. Files, app settings, saves, SSH keys and anything with
        your name or folders in it never leave your computers.
      </p>
      {error && <p className="error">{error}</p>}
      {items && items.length === 0 && (
        <p className="muted">Sync some apps or settings first; then they can go on a page.</p>
      )}
      {items && items.length > 0 && !published && (
        <>
          <ul className="list share">
            {items.map((i) => (
              <li key={i.id}>
                <label>
                  <input
                    type="checkbox"
                    checked={!off.has(i.id)}
                    onChange={(e) => {
                      const next = new Set(off);
                      if (e.target.checked) next.delete(i.id);
                      else next.add(i.id);
                      setOff(next);
                    }}
                  />
                  {i.label}
                </label>
              </li>
            ))}
          </ul>
          <div className="row">
            <input
              aria-label="Title"
              placeholder="Title, e.g. My web dev laptop"
              maxLength={80}
              value={title}
              onChange={(e) => setTitle(e.target.value)}
            />
          </div>
          <div className="row">
            <input
              aria-label="Description"
              placeholder="A line about it (optional)"
              maxLength={500}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          </div>
          <button
            type="button"
            className="btn-primary"
            disabled={busy || !title.trim() || off.size === items.length}
            onClick={publish}
          >
            {busy ? "Publishing…" : `Publish ${items.length - off.size} items`}
          </button>
        </>
      )}
      {published && (
        <p>
          Published. Anyone with the link can see it: <code>{published}</code>
        </p>
      )}
      {mine.length > 0 && (
        <>
          <h3>Your pages</h3>
          <ul className="list share">
            {mine.map((s) => (
              <li key={s.id}>
                <div>
                  {s.title} <span className="muted">{s.itemCount} items</span>
                </div>
                <button type="button" className="btn-secondary" onClick={() => takeDown(s.id)}>
                  Take down
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
    </section>
  );
}
