// A stand-in for the Tauri bridge so the UI runs in a plain browser with sample data.
// Used by scripts/screenshots.mjs; load it before the app (Playwright addInitScript).
// Pick a scene with ?scene=…: signed-out, review (a new computer waiting to Move), running,
// done. Anything else is an ordinary synced computer. Add &os=windows|linux to change platform.
(() => {
  const params = new URLSearchParams(location.search);
  const scene = params.get("scene") ?? "home";
  const now = Date.now();
  const min = 60_000;
  const hour = 60 * min;
  const day = 24 * hour;
  const v = (n) => `${now - n}-0000-mac`;

  const account =
    scene === "signed-out"
      ? null
      : {
          apiUrl: "https://api.slipstra.dev",
          email: "max@example.com",
          accountId: "acc_1",
          deviceId: "mac",
          status: "approved",
          fingerprint: "149 340",
          hasVault: true,
          vaultEpoch: 0,
        };

  const devices = [
    {
      id: "mac",
      name: "MacBook Pro",
      os: "macos",
      status: "approved",
      fingerprint: "149 340",
      thisDevice: true,
      createdAt: now - 20 * day,
    },
    {
      id: "pc",
      name: "Studio PC",
      os: "windows",
      status: "approved",
      fingerprint: "030 173",
      thisDevice: false,
      createdAt: now - 18 * day,
    },
    {
      id: "lab",
      name: "homelab",
      os: "linux",
      status: "approved",
      fingerprint: "011 328",
      thisDevice: false,
      createdAt: now - 4 * day,
    },
  ];

  if (scene === "pending") {
    devices.push({
      id: "air",
      name: "MacBook Air",
      os: "macos",
      status: "pending",
      fingerprint: "482 905",
      thisDevice: false,
      createdAt: now - min,
    });
  }

  const item = (id, category, value, extra = {}) => ({
    id,
    category,
    scope: { layer: "everywhere" },
    version: v(hour),
    value,
    ...extra,
  });

  const apps = [
    ["figma", "Figma"],
    ["firefox", "Firefox"],
    ["vscode", "Visual Studio Code"],
    ["spotify", "Spotify"],
    ["obsidian", "Obsidian"],
    ["1password", "1Password"],
    ["raycast", "Raycast"],
    ["slack", "Slack"],
    ["docker-desktop", "Docker Desktop"],
    ["blender", "Blender"],
    ["notion", "Notion"],
    ["discord", "Discord"],
    ["steam", "Steam"],
  ];
  const syncedApps = new Set([
    "figma",
    "firefox",
    "vscode",
    "spotify",
    "obsidian",
    "1password",
    "raycast",
    "slack",
    "docker-desktop",
    "blender",
  ]);

  // Where each sample app can go, as the catalog says.
  const RUNS_ON = {
    raycast: [
      { os: "macos" },
      { os: "windows", instead: "PowerToys Run" },
      { os: "linux", instead: "Ulauncher" },
    ],
    "1password": [{ os: "macos" }, { os: "windows" }, { os: "linux" }],
    notion: [{ os: "macos" }, { os: "windows" }],
    figma: [{ os: "macos" }, { os: "windows" }, { os: "linux", instead: "Penpot" }],
  };
  const candidates = [
    ...apps.map(([id, name]) => ({
      item: item(`app:${id}`, "app", { name }),
      label: name,
      group: "Apps",
      synced: syncedApps.has(id),
      runsOn: RUNS_ON[id] ?? [{ os: "macos" }, { os: "windows" }, { os: "linux" }],
    })),
    {
      item: item("folder:~/Documents/Notes", "file", { path: "~/Documents/Notes" }),
      label: "Notes",
      group: "Folders",
      detail: "~/Documents/Notes · 248 files",
      synced: true,
    },
    {
      item: item("folder:~/Code/slipstra", "file", { path: "~/Code/slipstra" }),
      label: "slipstra",
      group: "Folders",
      detail: "~/Code/slipstra · 1,204 files",
      synced: true,
    },
    {
      item: item("setting:natural-scrolling", "setting", { on: true }),
      label: "Natural scrolling",
      group: "Settings",
      detail: "On",
      synced: true,
    },
    {
      item: item("setting:tap-to-click", "setting", { on: true }),
      label: "Tap to click",
      group: "Settings",
      detail: "On",
      synced: true,
    },
    {
      item: item("setting:key-repeat", "setting", { on: false }),
      label: "Fast key repeat",
      group: "Settings",
      detail: "Off",
      synced: false,
    },
    {
      item: item("extension:ublock", "extension", { name: "uBlock Origin" }),
      label: "uBlock Origin",
      group: "Extensions",
      detail: "Chrome",
      synced: true,
    },
    {
      item: item("extension:1password", "extension", { name: "1Password" }),
      label: "1Password",
      group: "Extensions",
      detail: "Chrome",
      synced: true,
    },
    {
      item: item("extension:darkreader", "extension", { name: "Dark Reader" }),
      label: "Dark Reader",
      group: "Extensions",
      detail: "Chrome",
      synced: false,
    },
    {
      item: item("look:dark-mode", "look", { dark: true }),
      label: "Light or dark mode",
      group: "Look",
      detail: "Dark",
      synced: true,
    },
    {
      item: item("look:wallpaper", "look", { file: "Lake View.jpg" }),
      label: "Wallpaper",
      group: "Look",
      detail: "Lake View.jpg",
      synced: true,
    },
    {
      item: item("look:accent-color", "look", { accent: "purple" }),
      label: "Accent color",
      group: "Look",
      detail: "Purple",
      synced: false,
    },
    {
      item: item("look:idle-lock", "look", { minutes: 5 }),
      label: "Lock the screen after",
      group: "Look",
      detail: "5 min",
      synced: false,
    },
    {
      item: item("bookmarks:chrome", "file", { browser: "chrome" }),
      label: "Chrome bookmarks",
      group: "Bookmarks",
      detail: "412 bookmarks",
      synced: true,
    },
    {
      item: item("font:inter", "font", { name: "Inter" }),
      label: "Inter",
      group: "Fonts",
      detail: "Inter.ttc",
      synced: true,
    },
    {
      item: item("font:jetbrains", "font", { name: "JetBrains Mono" }),
      label: "JetBrains Mono",
      group: "Fonts",
      detail: "JetBrainsMono.ttf",
      synced: false,
    },
    {
      item: item("app_config:vscode", "app_config", {
        app: "Visual Studio Code",
        file: "settings.json",
      }),
      label: "Visual Studio Code settings",
      group: "App settings",
      detail: "settings.json",
      synced: true,
    },
    {
      item: item("steam:570", "app", { name: "Dota 2" }),
      label: "Dota 2",
      group: "Games",
      detail: "34.2 GB",
      synced: false,
    },
    {
      item: item("game_save:hades", "game_save", { game: "Hades" }),
      label: "Hades saves",
      group: "Game saves",
      detail: "2.1 MB",
      synced: true,
    },
    {
      item: item("dev:gitconfig", "dev", { path: "~/.gitconfig" }),
      label: "~/.gitconfig",
      group: "Dotfiles",
      synced: true,
    },
    {
      item: item("dev:zshrc", "dev", { path: "~/.zshrc" }),
      label: "~/.zshrc",
      group: "Dotfiles",
      synced: true,
    },
    {
      item: item("app:ripgrep", "app", { name: "ripgrep" }),
      label: "ripgrep",
      group: "Developer tools",
      detail: "rg",
      synced: true,
    },
    {
      item: item("app:gh", "app", { name: "GitHub CLI" }),
      label: "GitHub CLI",
      group: "Developer tools",
      detail: "gh",
      synced: true,
    },
    {
      item: item("app:nodejs", "app", { name: "Node.js" }),
      label: "Node.js",
      group: "Developer tools",
      detail: "node",
      synced: false,
    },
    {
      item: item("setting:touchpad-speed", "setting", { value: "1.5" }),
      label: "Touchpad speed",
      group: "Settings",
      detail: "Mac only",
      synced: true,
    },
    {
      item: item("browser:default", "setting", { browser: "chrome" }),
      label: "Default browser",
      group: "Default browser",
      detail: "Chrome",
      synced: true,
    },
    ...["Home", "Home 5G", "Studio", "Café Lumen"].map((name) => ({
      item: item(`wifi:${name}`, "wifi", { name }),
      label: name,
      group: "Wi-Fi",
      synced: name === "Home",
      sensitive: true,
    })),
    {
      item: item("ssh_key:id_ed25519", "dev", { name: "id_ed25519" }),
      label: "id_ed25519",
      group: "SSH keys",
      synced: false,
      sensitive: true,
    },
  ];

  const sync = {
    status: { connected: true, pending: 0 },
    deviceId: "mac",
    items: candidates.filter((c) => c.synced).map((c) => c.item),
  };

  const step = (id, category, description, status = "done", extra = {}) => ({
    item: { id, category },
    action: "add",
    description,
    outcome: { status, ...extra },
  });
  const timeline = [
    {
      id: "t1",
      atMillis: now - 12 * min,
      kind: "applied",
      source: "sync",
      steps: [
        step("app_config:vscode", "app_config", "write Visual Studio Code settings.json"),
        step("app_config:vscode2", "app_config", "write Visual Studio Code keybindings.json"),
      ],
    },
    {
      id: "t2",
      atMillis: now - 2 * hour,
      kind: "applied",
      source: "update",
      steps: [step("app:figma", "app", "update Figma to 124.3.1")],
    },
    {
      id: "t3",
      atMillis: now - 20 * hour,
      kind: "applied",
      source: "sync",
      steps: [step("extension:ublock", "extension", "add uBlock Origin to Chrome")],
    },
    {
      id: "t4",
      atMillis: now - 22 * hour,
      kind: "applied",
      source: "desktop",
      steps: [
        step("look:dark-mode", "look", "switch to dark mode"),
        step("setting:tap-to-click", "setting", "turn on tap to click"),
        step("app:steam", "app", "install Steam with Homebrew", "skipped", {
          reason: "Homebrew isn't installed on this computer",
        }),
      ],
    },
    {
      id: "t5",
      atMillis: now - 3 * day,
      kind: "applied",
      source: "sync",
      steps: [
        step("app:raycast", "app", "install Raycast with Homebrew"),
        step("app:arc", "app", "install Docker Desktop with Homebrew"),
        step("app:blender", "app", "install Blender with Homebrew", "failed", {
          error: "brew exited with code 1",
        }),
      ],
    },
    {
      id: "t6",
      atMillis: now - 4 * day,
      kind: "applied",
      source: "sync",
      steps: [step("setting:natural-scrolling", "setting", "turn on natural scrolling")],
      undoneBy: "t7",
    },
    {
      id: "t7",
      atMillis: now - 4 * day + 5 * min,
      kind: "undo",
      source: "undo",
      steps: [
        step("setting:natural-scrolling", "setting", "turn on natural scrolling", "restored"),
      ],
      undoes: "t6",
    },
  ].sort((a, b) => b.atMillis - a.atMillis);

  const updates = [
    {
      app: "figma",
      name: "Figma",
      manager: "Homebrew",
      current: "124.3.0",
      latest: "124.3.1",
      canRollBack: true,
    },
    {
      app: "raycast",
      name: "Raycast",
      manager: "Homebrew",
      current: "1.88.3",
      latest: "1.88.4",
      canRollBack: true,
    },
    {
      app: "docker-desktop",
      name: "Docker Desktop",
      manager: "Homebrew",
      current: "4.35.1",
      latest: "4.36.0",
      canRollBack: false,
    },
  ];

  const clipboard = {
    enabled: true,
    available: true,
    entries: [
      {
        id: "c1",
        value: {
          kind: "text",
          text: "git push -u origin feature/onboarding",
          from: "pc",
          fromName: "Studio PC",
          at: now - 3 * min,
        },
      },
      {
        id: "c2",
        value: {
          kind: "text",
          text: "https://slipstra.dev/docs/move",
          from: "mac",
          fromName: "MacBook Pro",
          at: now - 40 * min,
        },
      },
      {
        id: "c3",
        value: {
          kind: "text",
          text: "Meeting notes: ship the Move flow on Thursday, then polish the device list.",
          from: "lab",
          fromName: "homelab",
          at: now - 5 * hour,
        },
      },
    ],
  };

  const reviewSteps = [
    {
      itemId: "look:dark-mode",
      action: "add",
      description: "switch to dark mode",
      canChoose: false,
    },
    { itemId: "look:wallpaper", action: "add", description: "set the wallpaper", canChoose: false },
    {
      itemId: "setting:tap-to-click",
      action: "add",
      description: "turn on tap to click",
      canChoose: false,
    },
    {
      itemId: "setting:natural-scrolling",
      action: "add",
      description: "turn on natural scrolling",
      canChoose: false,
    },
    {
      itemId: "extension:ublock",
      action: "add",
      description: "add uBlock Origin to Chrome",
      canChoose: false,
    },
    {
      itemId: "app:firefox",
      action: "add",
      description: "install Firefox with Homebrew",
      canChoose: false,
    },
    {
      itemId: "app:vscode",
      action: "add",
      description: "install Visual Studio Code with Homebrew",
      canChoose: false,
    },
    {
      itemId: "app:spotify",
      action: "add",
      description: "install Spotify with Homebrew",
      canChoose: false,
    },
    {
      itemId: "app:obsidian",
      action: "add",
      description: "install Obsidian with Homebrew",
      canChoose: false,
    },
    {
      itemId: "app:1password",
      action: "add",
      description: "install 1Password with Homebrew",
      canChoose: false,
    },
    {
      itemId: "app:ripgrep",
      action: "add",
      description: "install ripgrep with Homebrew",
      canChoose: false,
    },
    { itemId: "game_save:hades", action: "add", description: "copy Hades saves", canChoose: false },
    {
      itemId: "dev:gitconfig",
      action: "add",
      description: "write ~/.gitconfig (65 bytes)",
      canChoose: false,
    },
    {
      itemId: "app:paint-net",
      action: "add",
      description: "install Paint.NET",
      skip: "Paint.NET isn't available for macOS",
      canChoose: true,
    },
    {
      itemId: "app:powertoys",
      action: "add",
      description: "install PowerToys",
      skip: "PowerToys isn't available for macOS",
      canChoose: true,
    },
    {
      itemId: "bookmarks:chrome",
      action: "add",
      description: "replace Chrome bookmarks",
      skip: "open Chrome once on this computer first",
      canChoose: false,
    },
    {
      itemId: "app:lens",
      action: "add",
      description: "install Lens",
      skip: "Slipstra isn't sure lens (Homebrew) is Lens. Check the match to install it",
      canChoose: false,
      check: {
        app: "lens",
        name: "Lens",
        manager: "brew_cask",
        managerLabel: "Homebrew",
        package: "lens",
        confidence: 70,
        homepage: "https://k8slens.dev/",
      },
    },
  ];
  const move =
    scene === "review"
      ? {
          stage: "review",
          progress: { running: false, done: 0, total: 0, current: "" },
          steps: reviewSteps,
          choices: [
            { id: "pixelmator", name: "Pixelmator Pro" },
            { id: "raycast", name: "Raycast" },
            { id: "gimp", name: "GIMP" },
          ],
        }
      : scene === "running"
        ? {
            stage: "review",
            progress: {
              running: true,
              done: 8,
              total: 13,
              current: "install Spotify with Homebrew",
            },
            steps: reviewSteps,
            choices: [],
          }
        : scene === "done"
          ? {
              stage: "done",
              progress: { running: false, done: 13, total: 13, current: "", entryId: "e-move" },
              steps: [],
              choices: [],
            }
          : {
              stage: "done",
              progress: { running: false, done: 0, total: 0, current: "" },
              steps: [],
              choices: [],
            };

  // What's left after the Move, on the finished Move and the Overview.
  const brief =
    scene === "done" || scene === "home"
      ? {
          tasks: [
            {
              id: "sign_in:1password",
              kind: "sign_in",
              title: "1Password",
              detail: "Sign in to your 1Password account",
              itemId: "app:1password",
              action: "Open",
              done: false,
            },
            {
              id: "sign_in:slack",
              kind: "sign_in",
              title: "Slack",
              detail: "Sign in to your workspaces",
              itemId: "app:slack",
              action: "Open",
              done: false,
            },
            {
              id: "sign_in:spotify",
              kind: "sign_in",
              title: "Spotify",
              detail: "Sign in to Spotify",
              itemId: "app:spotify",
              action: "Open",
              done: scene === "home",
            },
            {
              id: "default_browser:chrome",
              kind: "default_browser",
              title: "Make Chrome your default browser",
              detail:
                "Your other computers open links in it. macOS asks you to confirm the change.",
              itemId: "app:google-chrome",
              action: "Set as default",
              done: false,
            },
            {
              id: "failed:app:docker-desktop",
              kind: "failed",
              title: "Couldn't install Docker Desktop with Homebrew",
              detail: "Slipstra tries again on the next sync. brew: download timed out",
              itemId: "app:docker-desktop",
              done: false,
            },
            {
              id: "sign_out",
              kind: "sign_out",
              title: "Sign out and back in",
              detail:
                "Some settings, like the touchpad and the clock, only take effect after you sign out of this computer and back in.",
              done: false,
            },
          ],
          open: 5,
        }
      : { tasks: [], open: 0 };

  const answers = {
    account: () => account,
    agent_alive: () => "up",
    devices: () => devices,
    synced_items: () => sync,
    share_candidates: () => candidates,
    timeline: () => timeline,
    app_updates: () => updates,
    clipboard: () => clipboard,
    conflicts: () => [],
    approve_device: () => null,
    revoke_device: () => ({
      recoveryCode: "QX7RM-2KD9P-HT4WB-6CNZE-8JVAS-3LYFG",
      needsApproval: [],
    }),
    move_overview: () => move,
    move_brief: () => brief,
    confirm_match: () => null,
    app_icons: () => ({}),
    update_status: () => ({ current: "0.1.0", state: "upToDate" }),
    check_for_update: () => ({ current: "0.1.0", state: "upToDate" }),
    // The agent answers when something changes; here nothing does.
    wait_for_change: () => new Promise(() => {}),
    "plugin:event|listen": () => 1,
    "plugin:event|unlisten": () => null,
    "plugin:os|platform": () => params.get("os") ?? "macos",
  };

  let cb = 0;
  window.__TAURI_INTERNALS__ = {
    invoke: async (cmd) => {
      const f = answers[cmd];
      if (!f) return null;
      const v = f();
      return v instanceof Promise ? v : structuredClone(v);
    },
    transformCallback: () => ++cb,
    unregisterCallback: () => {},
    metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
  };
  window.__TAURI_OS_PLUGIN_INTERNALS__ = { platform: params.get("os") ?? "macos" };
})();
