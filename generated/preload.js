"use strict";
(() => {
  // src/preload.ts
  var SwayCommandError = class extends Error {
    parseError;
    constructor(data) {
      super(data.message);
      this.name = "SwayCommandError";
      this.parseError = data.parse_error;
    }
  };
  function idOf(item) {
    if (item === null || typeof item !== "object" || Array.isArray(item)) {
      return void 0;
    }
    const obj = item;
    if (typeof obj.id === "number" || typeof obj.id === "string") {
      return obj.id;
    }
    if (typeof obj.path === "string") {
      return typeof obj.bus === "string" ? `${obj.bus}${obj.path}` : obj.path;
    }
    if (typeof obj.ssid === "string") {
      return obj.ssid;
    }
    return void 0;
  }
  function indexById(items) {
    if (items.length === 0) return null;
    const map = /* @__PURE__ */ new Map();
    for (const item of items) {
      const id = idOf(item);
      if (id === void 0 || map.has(id)) return null;
      map.set(id, item);
    }
    return map;
  }
  function reconcileById(prev, next, prevById) {
    let changed = prev.length !== next.length;
    const result = next.map((nextItem, i) => {
      const prevItem = prevById.get(idOf(nextItem));
      const item = prevItem === void 0 ? nextItem : reconcile(prevItem, nextItem);
      if (!Object.is(item, prev[i])) changed = true;
      return item;
    });
    return changed ? result : prev;
  }
  function reconcile(prev, next) {
    if (Object.is(prev, next)) {
      return prev;
    }
    if (prev === null || next === null || typeof prev !== "object" || typeof next !== "object") {
      return next;
    }
    if (Array.isArray(prev) && Array.isArray(next)) {
      const byId = indexById(prev);
      if (byId && indexById(next)) {
        return reconcileById(prev, next, byId);
      }
      let changed2 = prev.length !== next.length;
      const result2 = new Array(next.length);
      for (let i = 0; i < next.length; i++) {
        const nextItem = next[i];
        if (i < prev.length) {
          const reconciledItem = reconcile(prev[i], nextItem);
          result2[i] = reconciledItem;
          if (!Object.is(reconciledItem, prev[i])) {
            changed2 = true;
          }
        } else {
          result2[i] = nextItem;
          changed2 = true;
        }
      }
      return changed2 ? result2 : prev;
    }
    if (Array.isArray(prev) || Array.isArray(next)) {
      return next;
    }
    const prevObj = prev;
    const nextObj = next;
    const nextKeys = Object.keys(nextObj);
    let changed = Object.keys(prevObj).length !== nextKeys.length;
    const result = {};
    for (const key of nextKeys) {
      const nextVal = nextObj[key];
      if (Object.prototype.hasOwnProperty.call(prevObj, key)) {
        const reconciledVal = reconcile(prevObj[key], nextVal);
        result[key] = reconciledVal;
        if (!Object.is(reconciledVal, prevObj[key])) {
          changed = true;
        }
      } else {
        result[key] = nextVal;
        changed = true;
      }
    }
    return changed ? result : prev;
  }
  function createStore(initial) {
    let current = initial;
    const subscribeListeners = /* @__PURE__ */ new Set();
    const changeListeners = /* @__PURE__ */ new Set();
    return {
      get: () => current,
      subscribe: (listener) => {
        subscribeListeners.add(listener);
        return () => {
          subscribeListeners.delete(listener);
        };
      },
      onChange: (listener) => {
        changeListeners.add(listener);
        listener(current);
        return () => {
          changeListeners.delete(listener);
        };
      },
      _update: (next) => {
        const reconciled = reconcile(current, next);
        if (Object.is(reconciled, current)) {
          return;
        }
        current = reconciled;
        for (const listener of subscribeListeners) {
          listener();
        }
        for (const listener of changeListeners) {
          listener(current);
        }
      }
    };
  }
  function storeView(store, extra) {
    return {
      get: store.get,
      subscribe: store.subscribe,
      onChange: store.onChange,
      ...extra
    };
  }
  var MODAL_POPOVER_SELECTOR = ':popover-open:not([popover="manual" i]):not([data-webbar-interactive])';
  var INTERACTIVE_SELECTOR = ':popover-open[popover="manual" i], [data-webbar-interactive]';
  function hasOpenModalPopover(doc) {
    try {
      return doc.querySelector(MODAL_POPOVER_SELECTOR) !== null;
    } catch {
      return false;
    }
  }
  function collectInteractiveRegions(doc, getStyle) {
    let nodes;
    try {
      nodes = doc.querySelectorAll(INTERACTIVE_SELECTOR);
    } catch {
      nodes = doc.querySelectorAll("[data-webbar-interactive]");
    }
    const seen = /* @__PURE__ */ new Set();
    const tracked = [];
    const rects = [];
    const pushRect = (el) => {
      const r = el.getBoundingClientRect();
      const width = Math.round(r.width);
      const height = Math.round(r.height);
      if (width > 0 && height > 0) {
        rects.push({
          x: Math.round(r.left),
          y: Math.round(r.top),
          width,
          height
        });
      }
    };
    const isManualPopover = (el) => el.getAttribute?.("popover")?.toLowerCase() === "manual";
    const collectClickableDescendants = (parent) => {
      const children = parent.children;
      if (!children) return;
      for (let i = 0; i < children.length; i++) {
        const child = children[i];
        if (!child || seen.has(child)) continue;
        const cs = getStyle(child);
        if (cs.visibility === "hidden" || cs.display === "none") continue;
        if (cs.pointerEvents !== "none") {
          seen.add(child);
          tracked.push(child);
          pushRect(child);
        } else {
          collectClickableDescendants(child);
        }
      }
    };
    for (let i = 0; i < nodes.length; i++) {
      const el = nodes[i];
      if (!el || seen.has(el)) continue;
      const cs = getStyle(el);
      if (cs.visibility === "hidden" || cs.display === "none") continue;
      if (cs.pointerEvents !== "none") {
        seen.add(el);
        tracked.push(el);
        pushRect(el);
      } else if (isManualPopover(el)) {
        seen.add(el);
        tracked.push(el);
        collectClickableDescendants(el);
      }
    }
    return { rects, tracked };
  }
  function hasRunningInteractiveAnimation(doc, tracked) {
    if (tracked.length === 0 || typeof doc.getAnimations !== "function") {
      return false;
    }
    let animations;
    try {
      animations = doc.getAnimations();
    } catch {
      return false;
    }
    for (let i = 0; i < animations.length; i++) {
      const anim = animations[i];
      if (!anim || anim.playState !== "running") continue;
      const target = anim.effect?.target;
      if (!target) continue;
      for (const el of tracked) {
        if (el === target || target.contains?.(el) || el.contains?.(target)) {
          return true;
        }
      }
    }
    return false;
  }
  function applyThemeToDocument(state, root = typeof document !== "undefined" ? document.documentElement : void 0) {
    if (!root || !root.style) {
      return;
    }
    const mode = state.dark ? "dark" : "light";
    if (root.dataset) {
      root.dataset.desktopTheme = mode;
    }
    root.style.colorScheme = mode;
    root.style.setProperty("--desktop-font-family", state.font_family);
    root.style.setProperty("--desktop-font-size", state.font_size);
    root.style.setProperty("--desktop-font-weight", String(state.font_weight));
    if (state.monospace_font_family) {
      root.style.setProperty(
        "--desktop-monospace-font-family",
        state.monospace_font_family
      );
    } else {
      root.style.removeProperty("--desktop-monospace-font-family");
    }
    root.style.setProperty(
      "--desktop-enable-animations",
      state.enable_animations ? "1" : "0"
    );
    for (const [key, val] of Object.entries(state.desktop_colors)) {
      if (typeof val === "string") {
        root.style.setProperty(`--desktop-${key}`, val);
      }
    }
    for (const [key, val] of Object.entries(state.gtk_colors)) {
      if (typeof val === "string") {
        root.style.setProperty(`--gtk-${key}`, val);
      }
    }
  }
  function createWebbarBridge(postMessage, output = "", isNativeOverlayActive = () => false, surface = "bar") {
    let nextId = 1;
    let explicitOverlayCount = 0;
    let sentOverlayActive = false;
    let deactivateScheduled = false;
    let interactiveRects = [];
    let sentInteractiveRegions = false;
    const hostActionListeners = /* @__PURE__ */ new Set();
    const pending = /* @__PURE__ */ new Map();
    const dbusWatches = /* @__PURE__ */ new Map();
    const processStreams = /* @__PURE__ */ new Map();
    function send(payload) {
      postMessage(JSON.stringify(payload));
    }
    function computeOverlayActive() {
      return explicitOverlayCount > 0 || isNativeOverlayActive();
    }
    function syncOverlay() {
      if (computeOverlayActive()) {
        deactivateScheduled = false;
        if (!sentOverlayActive) {
          sentOverlayActive = true;
          send({ type: "set_overlay", active: true });
        }
        return;
      }
      if (!sentOverlayActive || deactivateScheduled) {
        return;
      }
      deactivateScheduled = true;
      queueMicrotask(() => {
        if (!deactivateScheduled) return;
        deactivateScheduled = false;
        if (!computeOverlayActive() && sentOverlayActive) {
          sentOverlayActive = false;
          send({ type: "set_overlay", active: false });
        }
      });
    }
    function rpc(type, payload = {}, abort, mapError) {
      if (abort?.signal?.aborted) {
        return Promise.reject(new DOMException("Aborted", "AbortError"));
      }
      const id = nextId++;
      return new Promise((resolve, reject) => {
        const onAbort = () => {
          const entry = pending.get(id);
          entry?.cleanup?.();
          pending.delete(id);
          abort?.onAbort?.(id);
          reject(new DOMException("Aborted", "AbortError"));
        };
        const cleanup = abort?.signal ? () => abort.signal?.removeEventListener("abort", onAbort) : void 0;
        abort?.signal?.addEventListener("abort", onAbort, { once: true });
        pending.set(id, {
          resolve,
          reject,
          cleanup,
          mapError
        });
        send({ type, id, ...payload });
      });
    }
    const stores = {
      focused: createStore(true),
      surfaces: createStore([]),
      sway: createStore({
        available: false,
        tree: null,
        workspaces: [],
        mode: "default"
      }),
      tray: createStore([]),
      notifications: createStore({
        available: false,
        do_not_disturb: false,
        unread_count: 0,
        items: []
      }),
      audio: createStore({
        available: false,
        outputs: [],
        inputs: [],
        streams: []
      }),
      bluetooth: createStore({
        available: false,
        adapters: [],
        devices: []
      }),
      network: createStore({
        available: false,
        connectivity: "unknown",
        link: { kind: "none" },
        wifi: {
          available: false,
          enabled: false,
          hardware_enabled: true,
          connecting: false,
          device_path: null,
          interface: null,
          networks: []
        }
      }),
      backlight: createStore({
        available: false,
        brightness: null,
        error: null,
        displays: []
      }),
      greetd: createStore({
        available: false,
        phase: "inactive",
        user: null,
        prompt: null,
        error: null,
        sessions: []
      }),
      theme: createStore({
        dark: true,
        high_contrast: false,
        theme_name: "Adwaita",
        icon_theme_name: "Adwaita",
        font_family: '"Cantarell", sans-serif',
        font_size: "11pt",
        font_weight: 400,
        monospace_font_family: null,
        enable_animations: true,
        accent_color: null,
        desktop_colors: {},
        gtk_colors: {}
      })
    };
    const menuStores = /* @__PURE__ */ new Map();
    function trayMenuKey(bus, menuPath) {
      return `${bus}\0${menuPath}`;
    }
    function trayMenuStore(bus, menuPath) {
      const key = trayMenuKey(bus, menuPath);
      const existing = menuStores.get(key);
      if (existing) {
        return existing.view;
      }
      const store = createStore([]);
      const entry = {
        bus,
        menuPath,
        store,
        subCount: 0,
        view: null
      };
      const retain = () => {
        entry.subCount += 1;
        if (entry.subCount === 1) {
          send({ type: "tray_watch_menu", bus, menu_path: menuPath });
        }
        let released = false;
        return () => {
          if (released) return;
          released = true;
          entry.subCount = Math.max(0, entry.subCount - 1);
          if (entry.subCount === 0) {
            send({ type: "tray_unwatch_menu", bus, menu_path: menuPath });
            entry.store._update([]);
          }
        };
      };
      entry.view = {
        get: store.get,
        subscribe: (listener) => {
          const unsub = store.subscribe(listener);
          const release = retain();
          return () => {
            unsub();
            release();
          };
        },
        onChange: (listener) => {
          const unsub = store.onChange(listener);
          const release = retain();
          return () => {
            unsub();
            release();
          };
        }
      };
      menuStores.set(key, entry);
      return entry.view;
    }
    const stateHandlers = {
      sway_state: (e) => {
        const workspaces = e.workspaces ?? [];
        stores.sway._update({
          available: Boolean(e.available),
          tree: e.tree ?? null,
          workspaces,
          mode: e.mode ?? "default"
        });
        const focusedOutput = workspaces.find((ws) => ws.focused)?.output;
        stores.focused._update(
          !output || !focusedOutput || focusedOutput === output
        );
      },
      tray: (e) => stores.tray._update(e.items ?? []),
      tray_menu: (e) => {
        const bus = e.bus;
        const menuPath = e.menu_path;
        const entry = menuStores.get(trayMenuKey(bus, menuPath));
        if (entry && entry.subCount > 0) {
          entry.store._update(e.items ?? []);
        }
      },
      notifications_state: (e) => stores.notifications._update({
        available: Boolean(e.available),
        do_not_disturb: Boolean(e.do_not_disturb),
        unread_count: typeof e.unread_count === "number" ? e.unread_count : 0,
        items: e.items ?? []
      }),
      audio_state: (e) => stores.audio._update({
        available: Boolean(e.available),
        outputs: e.outputs ?? [],
        inputs: e.inputs ?? [],
        streams: e.streams ?? []
      }),
      bluetooth_state: (e) => stores.bluetooth._update({
        available: Boolean(e.available),
        adapters: e.adapters ?? [],
        devices: e.devices ?? []
      }),
      network_state: (e) => {
        const rawWifi = e.wifi ?? {};
        stores.network._update({
          available: Boolean(e.available),
          connectivity: e.connectivity ?? "unknown",
          link: e.link ?? { kind: "none" },
          wifi: {
            available: Boolean(rawWifi.available),
            enabled: Boolean(rawWifi.enabled),
            hardware_enabled: typeof rawWifi.hardware_enabled === "boolean" ? rawWifi.hardware_enabled : true,
            connecting: Boolean(rawWifi.connecting),
            device_path: typeof rawWifi.device_path === "string" ? rawWifi.device_path : null,
            interface: typeof rawWifi.interface === "string" ? rawWifi.interface : null,
            networks: Array.isArray(rawWifi.networks) ? rawWifi.networks : []
          }
        });
      },
      backlight_state: (e) => stores.backlight._update({
        available: Boolean(e.available),
        brightness: typeof e.brightness === "number" ? e.brightness : null,
        error: typeof e.error === "string" ? e.error : null,
        displays: e.displays ?? []
      }),
      greetd_state: (e) => stores.greetd._update({
        available: Boolean(e.available),
        phase: e.phase ?? "inactive",
        user: typeof e.user === "string" ? e.user : null,
        prompt: e.prompt ?? null,
        error: typeof e.error === "string" ? e.error : null,
        sessions: e.sessions ?? []
      }),
      theme: (e) => {
        const next = e;
        stores.theme._update(next);
        applyThemeToDocument(next);
      },
      surfaces_state: (e) => stores.surfaces._update(e.surfaces ?? [])
    };
    function receive(event) {
      const type = event.type;
      const stateHandler = stateHandlers[type];
      if (stateHandler) {
        stateHandler(event);
        return;
      }
      switch (type) {
        case "rpc_reply": {
          const id = event.id;
          const entry = pending.get(id);
          if (!entry) return;
          entry.cleanup?.();
          pending.delete(id);
          if (event.ok) {
            entry.resolve(event.data);
          } else {
            const message = event.error ?? "Request failed";
            entry.reject(
              entry.mapError ? entry.mapError(message, event.data) : new Error(message)
            );
          }
          break;
        }
        case "dbus_match_started": {
          const id = event.id;
          const watch = dbusWatches.get(id);
          if (!watch) return;
          if (!event.ok) {
            watch.cleanup?.();
            dbusWatches.delete(id);
            watch.rejectStart?.(
              new Error(
                event.error ?? "D-Bus match failed"
              )
            );
            return;
          }
          const resolveStart = watch.resolveStart;
          watch.resolveStart = void 0;
          watch.rejectStart = void 0;
          resolveStart?.({
            stop: () => {
              if (!dbusWatches.has(id)) return;
              watch.cleanup?.();
              dbusWatches.delete(id);
              send({ type: "dbus_unwatch", id });
            }
          });
          break;
        }
        case "dbus_signal": {
          const watch = dbusWatches.get(event.id);
          if (!watch) return;
          watch.onSignal({
            sender: event.sender,
            path: event.path,
            interface: event.interface,
            member: event.member,
            signature: event.signature,
            body: event.body ?? []
          });
          break;
        }
        case "dbus_match_ended": {
          const id = event.id;
          const watch = dbusWatches.get(id);
          if (!watch) break;
          watch.cleanup?.();
          dbusWatches.delete(id);
          const errMsg = typeof event.error === "string" ? event.error : void 0;
          if (watch.rejectStart) {
            watch.rejectStart(
              new Error(errMsg ?? "D-Bus match ended before starting")
            );
          } else {
            watch.onClose?.(errMsg ? new Error(errMsg) : void 0);
          }
          break;
        }
        case "process_stream_started": {
          const id = event.id;
          const entry = processStreams.get(id);
          if (!entry) return;
          if (!event.ok) {
            entry.cleanup?.();
            processStreams.delete(id);
            entry.rejectStart?.(
              new Error(
                event.error ?? "Failed to start process"
              )
            );
            return;
          }
          const resolveStart = entry.resolveStart;
          entry.resolveStart = void 0;
          entry.rejectStart = void 0;
          resolveStart?.({
            stop: () => {
              if (!processStreams.has(id)) return;
              entry.cleanup?.();
              processStreams.delete(id);
              send({ type: "process_kill", id, signal: 15 });
            }
          });
          break;
        }
        case "process_stream_output": {
          const entry = processStreams.get(event.id);
          if (!entry) return;
          const line = event.line ?? "";
          if (event.stream === "stderr") {
            entry.onStderr?.(line);
          } else {
            entry.onStdout?.(line);
          }
          break;
        }
        case "process_stream_ended": {
          const id = event.id;
          const entry = processStreams.get(id);
          if (!entry) return;
          entry.cleanup?.();
          processStreams.delete(id);
          entry.onExit?.({
            code: typeof event.code === "number" ? event.code : null,
            signal: typeof event.signal === "number" ? event.signal : null
          });
          break;
        }
        case "host_action": {
          const action = event.action;
          if (typeof action === "string") {
            for (const listener of hostActionListeners) {
              listener(action);
            }
          }
          break;
        }
      }
    }
    function swayCommand(command) {
      return rpc(
        "sway_command",
        { command },
        void 0,
        (message, data) => new SwayCommandError(
          data ?? {
            message,
            parse_error: false
          }
        )
      );
    }
    const api = {
      output,
      surface,
      focused: storeView(stores.focused, {}),
      surfaces: storeView(stores.surfaces, {
        show: (id) => send({ type: "surface_set_visible", id, visible: true }),
        hide: (id) => send({ type: "surface_set_visible", id, visible: false }),
        toggle: (id) => send({ type: "surface_toggle", id })
      }),
      sway: storeView(stores.sway, {
        command: swayCommand
      }),
      tray: storeView(stores.tray, {
        activate: (bus, path) => send({ type: "tray_activate", bus, path }),
        getMenu: (bus, menuPath) => rpc("tray_get_menu", { bus, menu_path: menuPath }),
        menu: trayMenuStore,
        menuEvent: (bus, menuPath, itemId) => send({
          type: "tray_menu_event",
          bus,
          menu_path: menuPath,
          item_id: itemId
        })
      }),
      notifications: storeView(stores.notifications, {
        dismiss: (id) => send({ type: "dismiss_notification", id }),
        hidePopup: (id) => send({ type: "hide_notification_popup", id }),
        invokeAction: (id, actionKey) => send({
          type: "invoke_notification_action",
          id,
          action_key: actionKey
        }),
        activate: (id) => send({ type: "activate_notification", id }),
        clearAll: () => send({ type: "clear_notifications" }),
        setDoNotDisturb: (enabled) => send({ type: "set_notifications_do_not_disturb", enabled }),
        markAllRead: () => send({ type: "mark_notifications_read" }),
        pauseTimeout: (id) => send({ type: "pause_notification_timeout", id }),
        resumeTimeout: (id) => send({ type: "resume_notification_timeout", id })
      }),
      audio: storeView(stores.audio, {
        setVolume: (deviceId, volume, kind) => rpc("audio_set_volume", {
          device_id: deviceId,
          volume,
          ...kind ? { kind } : {}
        }),
        setMuted: (deviceId, muted, kind) => rpc("audio_set_muted", {
          device_id: deviceId,
          muted,
          ...kind ? { kind } : {}
        }),
        setDefault: (deviceId, kind) => rpc("audio_set_default", {
          device_id: deviceId,
          ...kind ? { kind } : {}
        }),
        setStreamVolume: (streamId, volume) => rpc("audio_set_stream_volume", { stream_id: streamId, volume }),
        setStreamMuted: (streamId, muted) => rpc("audio_set_stream_muted", { stream_id: streamId, muted })
      }),
      bluetooth: storeView(stores.bluetooth, {
        setPowered: (path, powered) => rpc("bluetooth_set_powered", { path, powered }),
        connect: (path) => rpc("bluetooth_connect", { path }),
        disconnect: (path) => rpc("bluetooth_disconnect", { path })
      }),
      network: storeView(stores.network, {
        setWifiEnabled: (enabled) => rpc("network_set_wifi_enabled", { enabled }),
        scan: () => rpc("network_scan"),
        connect: (ssid, password) => rpc("network_connect", {
          ssid,
          ...password !== void 0 ? { password } : {}
        }),
        disconnect: () => rpc("network_disconnect"),
        forget: (ssid) => rpc("network_forget", { ssid })
      }),
      backlight: storeView(stores.backlight, {
        set: (percent, displayId) => rpc("backlight_set", {
          percent,
          ...displayId ? { display_id: displayId } : {}
        })
      }),
      greetd: storeView(stores.greetd, {
        createSession: (user) => rpc("greetd_create_session", { user }),
        respond: (response) => rpc("greetd_respond", { response }),
        cancelSession: () => rpc("greetd_cancel_session"),
        launch: (command, opts) => rpc("greetd_launch", {
          command: [...command],
          ...opts?.env ? { env: [...opts.env] } : {},
          ...typeof opts?.exit === "boolean" ? { exit: opts.exit } : {}
        })
      }),
      theme: storeView(stores.theme, {}),
      acquireOverlay: () => {
        explicitOverlayCount += 1;
        syncOverlay();
        let released = false;
        return () => {
          if (released) return;
          released = true;
          explicitOverlayCount = Math.max(0, explicitOverlayCount - 1);
          syncOverlay();
        };
      },
      setInteractiveRegions: (rects) => {
        interactiveRects = [...rects];
        if (interactiveRects.length > 0) {
          sentInteractiveRegions = true;
        }
        send({ type: "set_interactive_regions", rects: interactiveRects });
      },
      onHostAction: (listener) => {
        hostActionListeners.add(listener);
        return () => {
          hostActionListeners.delete(listener);
        };
      },
      dbus: {
        call: (opts) => rpc("dbus_call", {
          bus: opts.bus ?? "session",
          destination: opts.destination,
          path: opts.path,
          interface: opts.interface,
          member: opts.member,
          signature: opts.signature ?? "",
          body: opts.body ?? []
        }),
        watch: (opts, onSignal) => {
          if (opts.signal?.aborted) {
            return Promise.reject(new DOMException("Aborted", "AbortError"));
          }
          const id = nextId++;
          return new Promise((resolve, reject) => {
            const onAbort = () => {
              const watch = dbusWatches.get(id);
              watch?.cleanup?.();
              dbusWatches.delete(id);
              send({ type: "dbus_unwatch", id });
              reject(new DOMException("Aborted", "AbortError"));
            };
            const cleanup = () => {
              opts.signal?.removeEventListener("abort", onAbort);
            };
            opts.signal?.addEventListener("abort", onAbort, { once: true });
            dbusWatches.set(id, {
              resolveStart: resolve,
              rejectStart: reject,
              onSignal,
              onClose: opts.onClose,
              cleanup
            });
            send({
              type: "dbus_match",
              id,
              bus: opts.bus ?? "session",
              sender: opts.sender ?? null,
              path: opts.path ?? null,
              interface: opts.interface ?? null,
              member: opts.member ?? null
            });
          });
        }
      },
      exec: (argv, opts) => rpc(
        "process_spawn",
        {
          argv: [...argv],
          cwd: opts?.cwd ?? null,
          env: opts?.env ?? {}
        },
        {
          signal: opts?.signal,
          onAbort: (id) => send({ type: "process_kill", id, signal: 15 })
        }
      ),
      execStream: (argv, opts) => {
        if (opts?.signal?.aborted) {
          return Promise.reject(new DOMException("Aborted", "AbortError"));
        }
        const id = nextId++;
        return new Promise((resolve, reject) => {
          const onAbort = () => {
            const entry = processStreams.get(id);
            if (!entry) return;
            entry.cleanup?.();
            processStreams.delete(id);
            send({ type: "process_kill", id, signal: 15 });
            entry.rejectStart?.(new DOMException("Aborted", "AbortError"));
          };
          const cleanup = opts?.signal ? () => opts.signal?.removeEventListener("abort", onAbort) : void 0;
          opts?.signal?.addEventListener("abort", onAbort, { once: true });
          processStreams.set(id, {
            resolveStart: resolve,
            rejectStart: reject,
            onStdout: opts?.onStdout,
            onStderr: opts?.onStderr,
            onExit: opts?.onExit,
            cleanup
          });
          send({
            type: "process_stream_spawn",
            id,
            argv: [...argv],
            cwd: opts?.cwd ?? null,
            env: opts?.env ?? {}
          });
        });
      }
    };
    function onDisconnect() {
      const disconnectErr = () => new Error("Webbar bridge disconnected");
      for (const entry of pending.values()) {
        entry.cleanup?.();
        entry.reject(disconnectErr());
      }
      pending.clear();
      for (const watch of dbusWatches.values()) {
        watch.cleanup?.();
        if (watch.rejectStart) {
          watch.rejectStart(disconnectErr());
        } else {
          watch.onClose?.(disconnectErr());
        }
      }
      dbusWatches.clear();
      for (const stream of processStreams.values()) {
        stream.cleanup?.();
        if (stream.rejectStart) {
          stream.rejectStart(disconnectErr());
        } else {
          stream.onExit?.({ code: null, signal: null });
        }
      }
      processStreams.clear();
    }
    function onConnect() {
      deactivateScheduled = false;
      sentOverlayActive = computeOverlayActive();
      send({ type: "set_overlay", active: sentOverlayActive });
      if (interactiveRects.length > 0 || sentInteractiveRegions) {
        sentInteractiveRegions = interactiveRects.length > 0;
        send({ type: "set_interactive_regions", rects: interactiveRects });
      }
      for (const entry of menuStores.values()) {
        if (entry.subCount > 0) {
          send({
            type: "tray_watch_menu",
            bus: entry.bus,
            menu_path: entry.menuPath
          });
        }
      }
    }
    return {
      api,
      receive,
      notifyOverlayChange: syncOverlay,
      onConnect,
      onDisconnect
    };
  }

  // src/index.ts
  if (!window.webbar) {
    let scheduleInteractiveSync = function() {
      if (interactiveRaf !== 0) return;
      interactiveRaf = window.requestAnimationFrame(syncInteractiveRegions);
    };
    scheduleInteractiveSync2 = scheduleInteractiveSync;
    const params = new URLSearchParams(window.location.search);
    const output = params.get("output") || "";
    const surface = params.get("surface") || "bar";
    const wsPort = params.get("wsPort") || params.get("ws") || "9123";
    const wsToken = params.get("wsToken") || params.get("token") || "";
    const query = [
      wsToken && `token=${encodeURIComponent(wsToken)}`,
      surface && `surface=${encodeURIComponent(surface)}`,
      output && `output=${encodeURIComponent(output)}`
    ].filter(Boolean).join("&");
    const url = `ws://127.0.0.1:${wsPort}${query ? `?${query}` : ""}`;
    const pending = [];
    let ws = null;
    let delay = 500;
    const hasOpenPopover = () => hasOpenModalPopover(document);
    const { api, receive, notifyOverlayChange, onConnect, onDisconnect } = createWebbarBridge(
      (json) => {
        if (ws?.readyState === WebSocket.OPEN) {
          ws.send(json);
        } else if (pending.length < 64) {
          pending.push(json);
        }
      },
      output,
      hasOpenPopover,
      surface
    );
    let popoverRemovalObserver = null;
    const syncNativePopover = () => {
      if (hasOpenPopover()) {
        if (!popoverRemovalObserver && document.documentElement) {
          popoverRemovalObserver = new MutationObserver((records) => {
            if (records.some((r) => r.removedNodes.length > 0)) {
              syncNativePopover();
            }
          });
          popoverRemovalObserver.observe(document.documentElement, {
            childList: true,
            subtree: true
          });
        }
      } else if (popoverRemovalObserver) {
        popoverRemovalObserver.disconnect();
        popoverRemovalObserver = null;
      }
      scheduleInteractiveSync();
      notifyOverlayChange();
    };
    let lastInteractiveKey = "";
    let interactiveRaf = 0;
    const observedInteractive = /* @__PURE__ */ new Set();
    const interactiveResizeObserver = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => scheduleInteractiveSync()) : null;
    const hasAnyInteractiveNode = () => {
      try {
        return document.querySelector(INTERACTIVE_SELECTOR) !== null;
      } catch {
        return document.querySelector("[data-webbar-interactive]") !== null;
      }
    };
    const syncInteractiveRegions = () => {
      interactiveRaf = 0;
      const { rects, tracked } = collectInteractiveRegions(
        document,
        (el) => window.getComputedStyle(el)
      );
      const currentSet = new Set(tracked);
      if (interactiveResizeObserver) {
        for (const el of observedInteractive) {
          if (!currentSet.has(el)) {
            interactiveResizeObserver.unobserve(el);
            observedInteractive.delete(el);
          }
        }
        for (const el of currentSet) {
          if (!observedInteractive.has(el)) {
            interactiveResizeObserver.observe(el);
            observedInteractive.add(el);
          }
        }
      }
      const key = rects.map((r) => `${r.x},${r.y},${r.width},${r.height}`).join(";");
      if (key !== lastInteractiveKey) {
        lastInteractiveKey = key;
        api.setInteractiveRegions(rects);
      }
      if (hasRunningInteractiveAnimation(document, tracked)) {
        scheduleInteractiveSync();
      }
    };
    const startInteractiveObserver = () => {
      if (!document.documentElement) return;
      const observer = new MutationObserver(() => {
        if (observedInteractive.size === 0 && lastInteractiveKey === "" && !hasAnyInteractiveNode()) {
          return;
        }
        scheduleInteractiveSync();
      });
      observer.observe(document.documentElement, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: [
          "popover",
          "data-webbar-interactive",
          "style",
          "class",
          "hidden"
        ]
      });
      const onMotion = () => {
        if (observedInteractive.size > 0 || hasAnyInteractiveNode()) {
          scheduleInteractiveSync();
        }
      };
      window.addEventListener("resize", scheduleInteractiveSync);
      window.addEventListener("transitionrun", onMotion, true);
      window.addEventListener("transitionend", onMotion, true);
      window.addEventListener("transitioncancel", onMotion, true);
      window.addEventListener("animationstart", onMotion, true);
      window.addEventListener("animationend", onMotion, true);
      window.addEventListener("animationcancel", onMotion, true);
      syncInteractiveRegions();
    };
    window.webbar = api;
    document.addEventListener("toggle", syncNativePopover, true);
    if (document.readyState === "loading") {
      window.addEventListener(
        "DOMContentLoaded",
        () => {
          syncNativePopover();
          startInteractiveObserver();
        },
        { once: true }
      );
    } else {
      syncNativePopover();
      startInteractiveObserver();
    }
    const connect = () => {
      const socket = ws = new WebSocket(url);
      socket.addEventListener("open", () => {
        delay = 500;
        while (pending.length > 0 && socket.readyState === WebSocket.OPEN) {
          socket.send(pending.shift());
        }
        onConnect();
      });
      socket.addEventListener("message", (ev) => {
        if (typeof ev.data === "string") {
          receive(JSON.parse(ev.data));
        }
      });
      socket.addEventListener("close", () => {
        if (ws === socket) ws = null;
        pending.length = 0;
        onDisconnect();
        window.setTimeout(connect, delay);
        delay = Math.min(delay * 2, 5e3);
      });
    };
    connect();
  }
  var scheduleInteractiveSync2;
})();
