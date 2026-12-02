import { invoke } from "@tauri-apps/api/core";
import { type ReactNode, useEffect, useState } from "react";
import { Clipboard } from "./pages/Clipboard";
import { Computers, canSync, SignInFirst, useAccount, YourSetup } from "./pages/Devices";
import { Discover } from "./pages/Discover";
import { Home } from "./pages/Home";
import { Move, useMove } from "./pages/Move";
import { Settings } from "./pages/Settings";
import { Timeline } from "./pages/Timeline";
import { Updates } from "./pages/Updates";

const NAV = [
  "Home",
  "Move",
  "What to sync",
  "Computers",
  "Timeline",
  "Clipboard",
  "Updates",
  "Discover",
  "Settings",
] as const;
type Page = (typeof NAV)[number];

export function App() {
  const [page, setPage] = useState<Page>("Home");
  const [agent, setAgent] = useState("Checking…");
  const move = useMove();
  const moving = move.overview?.stage === "review" || !!move.overview?.progress.running;

  useEffect(() => {
    const tick = () => invoke<string>("agent_status").then(setAgent, () => {});
    tick();
    const id = setInterval(tick, 5000);
    return () => clearInterval(id);
  }, []);

  // Move only shows while a new computer is waiting for it or setting up.
  const nav = NAV.filter((p) => p !== "Move" || moving);
  const offline = agent === "Slipstra isn't running";

  return (
    <div className="shell">
      <nav className="sidebar" aria-label="Main">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true" />
          Slipstra
        </div>
        {nav.map((item) => (
          <button
            key={item}
            type="button"
            className={item === page ? "nav-item active" : "nav-item"}
            aria-current={item === page ? "page" : undefined}
            onClick={() => setPage(item)}
          >
            {item}
            {item === "Move" && <span className="dot" title="Needs you" />}
          </button>
        ))}
        <div className="agent-status muted">
          <span className={offline ? "status-dot off" : "status-dot"} />
          {agent}
        </div>
      </nav>
      <main className="content">
        <h1>{page}</h1>
        {offline && (
          <section className="panel note-bar">
            <p>
              Slipstra's background service isn't running, so nothing syncs right now. Restart
              Slipstra, or sign out and back in to your computer.
            </p>
          </section>
        )}
        {page === "Home" && moving && (
          <section className="panel note-bar">
            <p>Your setup from your other computers is ready to come over.</p>
            <button type="button" className="btn-primary" onClick={() => setPage("Move")}>
              Review and start
            </button>
          </section>
        )}
        {page === "Home" && <Home go={setPage} />}
        {page === "Move" && move.overview && (
          <Move overview={move.overview} onChange={move.reload} />
        )}
        {page === "What to sync" && <YourSetup onSignIn={() => setPage("Computers")} />}
        {page === "Computers" && <Computers />}
        {page === "Timeline" && <Timeline />}
        {page === "Clipboard" && (
          <RequireSync onSignIn={() => setPage("Computers")}>
            <Clipboard />
          </RequireSync>
        )}
        {page === "Updates" && <Updates />}
        {page === "Discover" && <Discover />}
        {page === "Settings" && <Settings />}
      </main>
    </div>
  );
}

/** Pages that only work once this computer syncs. */
function RequireSync({ children, onSignIn }: { children: ReactNode; onSignIn: () => void }) {
  const { account } = useAccount();
  if (account === undefined) return null;
  return canSync(account) ? children : <SignInFirst onSignIn={onSignIn} />;
}
