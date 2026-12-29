/**
 * Bridge: exposes the same `window.api` the Electron preload provided,
 * backed by Tauri commands/events. Renderer code is unchanged.
 */
(function () {
  const tauri = window.__TAURI__;
  if (!tauri) {
    console.error("Tauri runtime not found; window.api unavailable");
    return;
  }
  const rawInvoke = tauri.core.invoke;

  const ALLOWED = new Set([
    "system:get-platform",
    "settings:load", "settings:save",
    "aliases:load", "aliases:save", "aliases:import", "aliases:export",
    "aliases:rollback",
    "shell:detect", "app:ready",
    "file:read", "file:write", "file:backup",
    "updater:check", "updater:open-download", "update-status",
    "app:getLogPath",
    "tray:get-config", "tray:set-config",
    "open-folder",
  ]);

  function invoke(channel, ...args) {
    if (!ALLOWED.has(channel)) {
      return Promise.reject(new Error("IPC channel not allowed: " + channel));
    }
    // Commands take a single named-args object; map positional args by channel.
    const names = {
      "settings:save": ["settings"],
      "aliases:save": ["data"],
      "aliases:import": ["shellName"],
      "aliases:export": ["aliases", "shellName"],
      "aliases:rollback": ["shellName", "backupPath"],
      "file:read": ["filePath"],
      "file:write": ["filePath", "content"],
      "file:backup": ["filePath"],
      "open-folder": ["folderPath"],
      "tray:set-config": ["newConfig"],
    }[channel] || [];
    const payload = {};
    names.forEach((n, i) => { payload[n] = args[i]; });
    return rawInvoke(channel.replace(/[:-]/g, "_").toLowerCase(), payload);
  }

  window.api = {
    system: { getPlatform: () => invoke("system:get-platform") },
    settings: {
      load: () => invoke("settings:load"),
      save: (s) => invoke("settings:save", s),
    },
    aliases: {
      load: () => invoke("aliases:load"),
      save: (d) => invoke("aliases:save", d),
      import: (sh) => invoke("aliases:import", sh),
      export: (a, sh) => invoke("aliases:export", a, sh),
      rollback: (sh, backupPath) => invoke("aliases:rollback", sh, backupPath),
    },
    shell: { detect: () => invoke("shell:detect") },
    file: {
      read: (p) => invoke("file:read", p),
      write: (p, c) => invoke("file:write", p, c),
      backup: (p) => invoke("file:backup", p),
    },
    app: { getLogPath: () => invoke("app:getLogPath") },
    on: (channel, callback) => {
      if (!ALLOWED.has(channel) && channel !== "tray-action") {
        throw new Error("IPC channel not allowed: " + channel);
      }
      // Electron callbacks were (event, data)
      tauri.event.listen(channel, (e) => callback({}, e.payload));
    },
    invoke,
  };

  window.versions = {
    node: () => "n/a",
    chrome: () => "n/a",
    electron: () => "n/a",
  };
})();
