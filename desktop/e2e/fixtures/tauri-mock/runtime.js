const sessionChannels = new Map();

function isChannel(v) {
  if (!v) return false;
  if (typeof v === "string" && v.startsWith("__CHANNEL__:")) return true;
  if (typeof v === "object") {
    if (typeof v.toJSON === "function") {
      try {
        const json = v.toJSON();
        if (typeof json === "string" && json.startsWith("__CHANNEL__:")) return true;
      } catch {}
    }
    if (typeof v.__TAURI_TO_IPC_KEY__ === "function") {
      try {
        const res = v.__TAURI_TO_IPC_KEY__();
        if (typeof res === "string" && res.startsWith("__CHANNEL__:")) return true;
      } catch {}
    }
  }
  return false;
}

function getChannelId(v) {
  if (!v) return null;
  if (typeof v === "string" && v.startsWith("__CHANNEL__:")) {
    return parseInt(v.slice("__CHANNEL__:".length), 10);
  }
  if (typeof v === "object") {
    if (typeof v.id === "number") return v.id;
    if (typeof v.toJSON === "function") {
      try {
        const json = v.toJSON();
        if (typeof json === "string" && json.startsWith("__CHANNEL__:")) {
          return parseInt(json.slice("__CHANNEL__:".length), 10);
        }
      } catch {}
    }
    if (typeof v.__TAURI_TO_IPC_KEY__ === "function") {
      try {
        const res = v.__TAURI_TO_IPC_KEY__();
        if (typeof res === "string" && res.startsWith("__CHANNEL__:")) {
          return parseInt(res.slice("__CHANNEL__:".length), 10);
        }
      } catch {}
    }
  }
  return null;
}

function sanitizeForLog(obj) {
  if (obj === null || obj === undefined) return obj;
  if (isChannel(obj)) return "__CHANNEL__";
  if (Array.isArray(obj)) return obj.map(sanitizeForLog);
  if (typeof obj === "object") {
    const copy = {};
    for (const [k, v] of Object.entries(obj)) {
      copy[k] = sanitizeForLog(v);
    }
    return copy;
  }
  return obj;
}

window.__IPC_LOG = [];
window.__IPC_CALLS = (cmd) =>
  window.__IPC_LOG.filter((entry) => entry.cmd === cmd).map((entry) => entry.args);
window.__MOCK_RESET = () => {
  window.__IPC_LOG.length = 0;
  sessionChannels.clear();
};
window.__MOCK_PTY_OUTPUT = (sessionId, data) => {
  const entry = sessionChannels.get(sessionId);
  if (!entry) {
    console.warn("[mock] no channel for session", sessionId);
    return false;
  }
  const bytes = new TextEncoder().encode(data).length;
  const rawMessage = {
    index: entry.nextIndex++,
    message: { data, bytes },
  };
  window.__TAURI_INTERNALS__.runCallback(entry.channelId, rawMessage);
  return true;
};

// Tauri event delivery: `listen()` hands the backend a callback id, and
// emitting replays the event through `runCallback`. `__MOCK_EMIT` stands in
// for a Rust `emit` so tests (and the upload simulation) can push events.
const eventListeners = Object.create(null);
window.__MOCK_EMIT = (event, payload) => {
  for (const listener of eventListeners[event] || []) {
    window.__TAURI_INTERNALS__.runCallback(listener.handlerId, {
      event,
      id: listener.eventId,
      payload,
    });
  }
};

let cbId = 1;
window.__TAURI_INTERNALS__ = {
  metadata: {
    currentWindow: { label: "main" },
    currentWebview: { label: "main", windowLabel: "main" },
  },
  transformCallback: (cb) => {
    const id = cbId++;
    window["_" + id] = cb;
    return id;
  },
  unregisterCallback: () => {},
  runCallback: (id, data) => {
    const cb = window["_" + id];
    if (typeof cb === "function") cb(data);
  },
  convertFileSrc: (p) => p,
  invoke: async (cmd, args) => {
    const sid = args && (args.sessionId || args.session_id);
    if (sid && args && args.output) {
      const channelId = getChannelId(args.output);
      if (channelId != null) {
        sessionChannels.set(sid, { channelId, nextIndex: 0 });
      }
    }
    window.__IPC_LOG.push({ cmd, args: args === undefined ? null : sanitizeForLog(args) });
    if (cmd === "plugin:event|listen") {
      const event = args && args.event;
      const handler = args && args.handler;
      const eventId = cbId++;
      if (event != null && handler != null) {
        (eventListeners[event] || (eventListeners[event] = [])).push({
          eventId,
          handlerId: handler,
        });
      }
      return eventId;
    }
    if (cmd === "plugin:event|unlisten") {
      const list = eventListeners[args && args.event];
      if (list) {
        const i = list.findIndex((l) => l.eventId === (args && args.eventId));
        if (i >= 0) list.splice(i, 1);
      }
      return null;
    }
    if (cmd.startsWith("plugin:event|")) return cbId++;
    if (cmd === "plugin:window|is_focused") return true;
    if (cmd.startsWith("plugin:window|is_")) return false;
    if (cmd.startsWith("plugin:")) return null;
    const overrides = window.__MOCK_OVERRIDES || {};
    const handler = Object.prototype.hasOwnProperty.call(overrides, cmd)
      ? overrides[cmd]
      : handlers[cmd];
    if (!handler) {
      console.warn("[mock] unhandled command", cmd, args);
      return null;
    }
    const result = await handler(args);
    if (result === undefined) return null;
    return JSON.parse(JSON.stringify(result));
  },
};
window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
