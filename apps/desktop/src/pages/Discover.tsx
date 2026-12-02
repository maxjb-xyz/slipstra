import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { canSync, type Shared } from "../App";
import { sentence } from "../text";
import type { PublicItem, PublishedSetup, SetupWithPlan } from "../types";
import { Card, Crumbs, Empty, Icon, Status, Tile, Toggle, TopBar, when } from "../ui";

type View = { kind: "list" } | { kind: "try"; link: string } | { kind: "share" };

/**
 * Discover: setups other people shared, and a page of your own. Trying a setup shows exactly
 * what would change here first; publishing shows exactly what would be shared first.
 */
export function Discover({ shared }: { shared: Shared }) {
  const [view, setView] = useState<View>({ kind: "list" });
  const back = () => setView({ kind: "list" });
  if (view.kind === "try") return <TrySetup link={view.link} onBack={back} />;
  if (view.kind === "share") return <ShareYours onBack={back} />;
  return (
    <Browse
      onOpen={(link) => setView({ kind: "try", link })}
      onShare={canSync(shared.account) ? () => setView({ kind: "share" }) : undefined}
    />
  );
}

function Browse({ onOpen, onShare }: { onOpen: (link: string) => void; onShare?: () => void }) {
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
    <>
      <TopBar title="Discover">
        <form
          className="search"
          onSubmit={(e) => {
            e.preventDefault();
            search(query);
          }}
        >
          <Icon name="search" size={14} />
          <input
            placeholder="Search setups"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </form>
        {onShare && (
          <button type="button" className="btn-primary" onClick={onShare}>
            <Icon name="plus" size={14} />
            Share your setup
          </button>
        )}
      </TopBar>
      <div className="page">
        {error && <div className="banner danger">{error}</div>}
        <Card
          title="Setups people shared"
          count={setups?.length}
          actions={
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
                style={{ width: 240 }}
              />
              <button type="submit" className="btn-secondary btn-small" disabled={!link.trim()}>
                Open
              </button>
            </form>
          }
        >
          {setups === null ? (
            <Empty>Loading…</Empty>
          ) : setups.length === 0 ? (
            <Empty>No setups found.</Empty>
          ) : (
            <table className="t">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Description</th>
                  <th>Items</th>
                  <th>Updated</th>
                  <th className="right" />
                </tr>
              </thead>
              <tbody>
                {setups.map((s) => (
                  <tr key={s.id}>
                    <td>
                      <span className="name-cell">
                        <Tile name={s.title} />
                        {s.title}
                      </span>
                    </td>
                    <td className="muted-cell">{s.description || "–"}</td>
                    <td>{s.itemCount}</td>
                    <td className="muted-cell">{when(s.updatedAt)}</td>
                    <td className="right">
                      <button
                        type="button"
                        className="btn-secondary btn-small"
                        onClick={() => onOpen(s.id)}
                      >
                        See what changes
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <div className="card-foot">
            Trying a setup shows every change first. It only comes to this computer, and each step
            can be undone.
          </div>
        </Card>
      </div>
    </>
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

  const ready = setup?.steps.filter((s) => !s.skip) ?? [];
  const cant = setup?.steps.filter((s) => s.skip) ?? [];
  const count = ready.filter((s) => !off.has(s.itemId)).length;

  return (
    <>
      <TopBar title={<Crumbs parts={["Discover", setup?.title ?? "Setup"]} />}>
        <button type="button" className="btn-secondary" onClick={onBack}>
          Back
        </button>
        {!done && (
          <button
            type="button"
            className="btn-primary"
            onClick={bring}
            disabled={busy || count === 0}
          >
            {busy ? "Starting…" : `Bring over (${count})`}
          </button>
        )}
      </TopBar>
      <div className="page">
        {error && <div className="banner danger">{error}</div>}
        {done && (
          <div className="banner">
            {setup?.title} is coming over. The Timeline shows each change, and one click undoes it.
          </div>
        )}
        {!setup && !error && (
          <Card>
            <Empty>Checking what this setup would change here…</Empty>
          </Card>
        )}
        {setup && (
          <Card
            title="What would change here"
            count={ready.length}
            actions={
              setup.description ? <span className="muted">{setup.description}</span> : undefined
            }
          >
            {ready.length === 0 ? (
              <Empty>You have all of this already.</Empty>
            ) : (
              <table className="t">
                <thead>
                  <tr>
                    <th>Change</th>
                    <th>Kind</th>
                    <th className="right shrink">Include</th>
                  </tr>
                </thead>
                <tbody>
                  {ready.map((s) => (
                    <tr key={s.itemId}>
                      <td>{sentence(s.description)}</td>
                      <td className="muted-cell">{kindOf(s.itemId)}</td>
                      <td className="right">
                        <Toggle
                          on={!off.has(s.itemId)}
                          label={`Include ${s.description}`}
                          disabled={done}
                          onChange={(on) => {
                            const next = new Set(off);
                            if (on) next.delete(s.itemId);
                            else next.add(s.itemId);
                            setOff(next);
                          }}
                        />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            <div className="card-foot">
              These come to this computer only, not your others. Nothing changes until you bring
              them over.
            </div>
          </Card>
        )}
        {cant.length > 0 && (
          <Card title="Can't happen here" count={cant.length}>
            <table className="t">
              <tbody>
                {cant.map((s) => (
                  <tr key={s.itemId}>
                    <td>{sentence(s.description)}</td>
                    <td className="right muted-cell">{sentence(s.skip ?? "")}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Card>
        )}
      </div>
    </>
  );
}

function kindOf(id: string): string {
  const prefix = id.split(":")[0] ?? "";
  return (
    {
      app: "App",
      steam: "Game",
      extension: "Extension",
      look: "Look",
      setting: "Setting",
      tool: "Dev tool",
    }[prefix] ?? prefix
  );
}

function ShareYours({ onBack }: { onBack: () => void }) {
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

  const count = (items?.length ?? 0) - off.size;
  return (
    <>
      <TopBar title={<Crumbs parts={["Discover", "Share your setup"]} />}>
        <button type="button" className="btn-secondary" onClick={onBack}>
          Back
        </button>
        <button
          type="button"
          className="btn-primary"
          disabled={busy || !title.trim() || count <= 0 || !!published}
          onClick={publish}
        >
          {busy ? "Publishing…" : `Publish ${count} items`}
        </button>
      </TopBar>
      <div className="page">
        {error && <div className="banner danger">{error}</div>}
        {published && (
          <div className="banner">
            <span>
              Published. Anyone with the link can see it: <code>{published}</code>
            </span>
          </div>
        )}
        <Card title="Page">
          <div className="card-body">
            <div className="row">
              <input
                aria-label="Title"
                placeholder="Title, e.g. My web dev laptop"
                maxLength={80}
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                style={{ width: 320 }}
              />
              <input
                aria-label="Description"
                placeholder="A line about it (optional)"
                maxLength={500}
                value={description}
                onChange={(e) => setDescription(e.target.value)}
                style={{ flex: 1 }}
              />
            </div>
          </div>
        </Card>
        <Card title="What the page shows" count={items?.length}>
          {items === null ? (
            <Empty>Loading…</Empty>
          ) : items.length === 0 ? (
            <Empty>Sync some apps or settings first; then they can go on a page.</Empty>
          ) : (
            <table className="t">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Kind</th>
                  <th className="right shrink">Include</th>
                </tr>
              </thead>
              <tbody>
                {items.map((i) => (
                  <tr key={i.id}>
                    <td>
                      <span className="name-cell">
                        <Tile name={i.label} />
                        {i.label}
                      </span>
                    </td>
                    <td className="muted-cell">{kindOf(i.id)}</td>
                    <td className="right">
                      <Toggle
                        on={!off.has(i.id)}
                        label={`Include ${i.label}`}
                        onChange={(on) => {
                          const next = new Set(off);
                          if (on) next.delete(i.id);
                          else next.add(i.id);
                          setOff(next);
                        }}
                      />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <div className="card-foot">
            Only apps, command-line tools, Chrome extensions, look and OS settings can go on a page.
            Files, app settings, saves, SSH keys and folder paths never leave your computers.
          </div>
        </Card>
        {mine.length > 0 && (
          <Card title="Your pages" count={mine.length}>
            <table className="t">
              <tbody>
                {mine.map((s) => (
                  <tr key={s.id}>
                    <td className="strong">{s.title}</td>
                    <td className="muted-cell">{s.itemCount} items</td>
                    <td className="mono">{s.id}</td>
                    <td className="right">
                      <span className="row" style={{ justifyContent: "flex-end" }}>
                        <Status tone="ok">Public</Status>
                        <button
                          type="button"
                          className="btn-secondary btn-small"
                          onClick={() => takeDown(s.id)}
                        >
                          Take down
                        </button>
                      </span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Card>
        )}
      </div>
    </>
  );
}
