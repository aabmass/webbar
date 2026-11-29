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
