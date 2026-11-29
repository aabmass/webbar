import type { NetworkState, WifiSecurity } from "@webbar/types";

export function signalLevel(strength: number): 0 | 1 | 2 | 3 {
  if (strength >= 75) return 3;
  if (strength >= 45) return 2;
  if (strength >= 20) return 1;
  return 0;
}

export function securityLabel(security: WifiSecurity): string {
  switch (security) {
    case "open":
      return "Open";
    case "wep":
      return "WEP";
    case "wpa":
      return "WPA";
    case "wpa3":
      return "WPA3";
    case "enterprise":
      return "Enterprise";
  }
}

export function networkSubtitle(state: NetworkState): string {
  if (!state.available) return "Unavailable";
  if (state.link.kind === "wifi") {
    return `Connected to ${state.link.ssid}`;
  }
  if (state.link.kind === "wired") {
    return state.link.name ? `Wired · ${state.link.name}` : "Wired";
  }
  if (!state.wifi.available) {
    return state.link.kind === "other" && state.link.name
      ? state.link.name
      : "No Wi-Fi adapter";
  }
  if (!state.wifi.hardware_enabled) return "Hardware switch off";
  if (!state.wifi.enabled) return "Off";
  if (state.wifi.connecting) return "Connecting…";
  return "Disconnected";
}

export function networkTooltip(
  state: NetworkState,
  error: string | null,
): string {
  if (error) return `Network error: ${error}`;
  if (!state.available) return "Network unavailable";
  if (state.link.kind === "wifi") {
    const pct = Math.round(state.link.strength * 100);
    return `Wi-Fi: ${state.link.ssid} (${pct}%)`;
  }
  if (state.link.kind === "wired") {
    return state.link.name ? `Wired: ${state.link.name}` : "Wired";
  }
  if (state.wifi.available) {
    if (!state.wifi.hardware_enabled) return "Wi-Fi hardware switch off";
    if (!state.wifi.enabled) return "Wi-Fi off";
    if (state.wifi.connecting) return "Wi-Fi connecting…";
    return "Wi-Fi disconnected";
  }
  return "Network disconnected";
}

export const WIFI_AUTH_SURFACE_ID = "wifi-auth";
const WIFI_AUTH_CHANNEL = "webbar-wifi-auth";
const WIFI_AUTH_STORAGE_KEY = "webbar:wifi-auth-target";

export type WifiAuthTarget = {
  ssid: string;
  security: WifiSecurity;
};

export function hasWifiAuthSurface(): boolean {
  return window.webbar.surfaces
    .get()
    .some((s) => s.id === WIFI_AUTH_SURFACE_ID);
}

export function openWifiAuthSurface(target: WifiAuthTarget): void {
  try {
    window.localStorage.setItem(WIFI_AUTH_STORAGE_KEY, JSON.stringify(target));
  } catch {
    // Ignore storage restrictions (e.g. ephemeral WebKitGTK sessions)
  }
  if (typeof BroadcastChannel !== "undefined") {
    const ch = new BroadcastChannel(WIFI_AUTH_CHANNEL);
    ch.postMessage(target);
    ch.close();
  }
  window.webbar.surfaces.show(WIFI_AUTH_SURFACE_ID);
}

export function readWifiAuthTarget(): WifiAuthTarget | null {
  const params = new URLSearchParams(window.location.search);
  const paramSsid = params.get("ssid");
  if (paramSsid) {
    const rawSec = params.get("security");
    const security: WifiSecurity =
      rawSec === "open" ||
      rawSec === "wep" ||
      rawSec === "wpa" ||
      rawSec === "wpa3" ||
      rawSec === "enterprise"
        ? rawSec
        : "wpa";
    return { ssid: paramSsid, security };
  }
  try {
    const raw = window.localStorage.getItem(WIFI_AUTH_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<WifiAuthTarget>;
    if (typeof parsed.ssid === "string" && parsed.ssid.length > 0) {
      return {
        ssid: parsed.ssid,
        security: parsed.security ?? "wpa",
      };
    }
  } catch {
    // Ignore malformed storage
  }
  return null;
}

export function subscribeWifiAuthTarget(
  onTarget: (target: WifiAuthTarget) => void,
): () => void {
  if (typeof BroadcastChannel === "undefined") {
    return () => {};
  }
  const ch = new BroadcastChannel(WIFI_AUTH_CHANNEL);
  ch.onmessage = (ev) => {
    const data = ev.data as Partial<WifiAuthTarget> | null;
    if (data && typeof data.ssid === "string" && data.ssid.length > 0) {
      onTarget({
        ssid: data.ssid,
        security: data.security ?? "wpa",
      });
    }
  };
  return () => {
    ch.close();
  };
}
