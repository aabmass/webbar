<script lang="ts">
  import { flip } from "svelte/animate";
  import { slide } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import type { WifiNetwork } from "@webbar/types";
  import {
    hasWifiAuthSurface,
    networkSubtitle,
    networkTooltip,
    openWifiAuthSurface,
    securityLabel,
  } from "@webbar/sway-full-bar-shared/network";
  import { fromExternalStore } from "../lib/webbarStore.svelte";
  import { motionDuration } from "../lib/transitions";
  import Icon from "./Icon.svelte";
  import Popover from "./Popover.svelte";

  const netStore = fromExternalStore(
    window.webbar.network.subscribe,
    window.webbar.network.get,
  );

  let open = $state(false);
  let error = $state<string | null>(null);
  let scanning = $state(false);
  let busySsid = $state<string | null>(null);
  let promptSsid = $state<string | null>(null);
  let password = $state("");
  let btnEl = $state<HTMLButtonElement | null>(null);
  let pskInputEl = $state<HTMLInputElement | null>(null);

  let net = $derived(netStore.current);
  let wifiStrength = $derived(
    net.link.kind === "wifi"
      ? Math.round(net.link.strength * 100)
      : (net.wifi.networks.find((n) => n.connected)?.strength ?? 0),
  );
  let isConnected = $derived(net.link.kind !== "none");
  let isWifiOff = $derived(
    net.wifi.available && (!net.wifi.enabled || !net.wifi.hardware_enabled),
  );
  let isDimmed = $derived(
    !net.available || (net.link.kind !== "wired" && isWifiOff) || Boolean(error),
  );

  $effect(() => {
    if (
      open &&
      net.wifi.available &&
      net.wifi.enabled &&
      net.wifi.hardware_enabled
    ) {
      void window.webbar.network.scan().catch(() => {});
    }
  });

  $effect(() => {
    if (promptSsid && pskInputEl) {
      pskInputEl.focus();
    }
  });

  function close() {
    open = false;
    promptSsid = null;
    password = "";
    error = null;
  }

  async function triggerScan() {
    if (
      scanning ||
      !net.wifi.available ||
      !net.wifi.enabled ||
      !net.wifi.hardware_enabled
    ) {
      return;
    }
    scanning = true;
    error = null;
    try {
      await window.webbar.network.scan();
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      scanning = false;
    }
  }

  async function handleSelectNetwork(ap: WifiNetwork) {
    if (busySsid) return;
    error = null;

    if (ap.connected) {
      busySsid = ap.ssid;
      try {
        await window.webbar.network.disconnect();
      } catch (err) {
        error = err instanceof Error ? err.message : String(err);
      } finally {
        busySsid = null;
      }
      return;
    }

    if (ap.known || ap.security === "open") {
      promptSsid = null;
      password = "";
      busySsid = ap.ssid;
      try {
        await window.webbar.network.connect(ap.ssid);
      } catch (err) {
        error = err instanceof Error ? err.message : String(err);
      } finally {
        busySsid = null;
      }
      return;
    }

    if (ap.security === "enterprise") {
      promptSsid = null;
      error = "Configure Enterprise networks in NetworkManager";
      return;
    }

    if (hasWifiAuthSurface()) {
      close();
      openWifiAuthSurface({ ssid: ap.ssid, security: ap.security });
      return;
    }

    if (promptSsid === ap.ssid) {
      promptSsid = null;
      password = "";
    } else {
      promptSsid = ap.ssid;
      password = "";
    }
  }

  async function handleConnectWithPassword(e: SubmitEvent) {
    e.preventDefault();
    if (!promptSsid || !password || busySsid) return;
    const ssid = promptSsid;
    const psk = password;
    busySsid = ssid;
    error = null;
    try {
      await window.webbar.network.connect(ssid, psk);
      promptSsid = null;
      password = "";
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      busySsid = null;
    }
  }

  async function handleForget(ssid: string) {
    if (busySsid) return;
    busySsid = ssid;
    error = null;
    try {
      await window.webbar.network.forget(ssid);
      if (promptSsid === ssid) {
        promptSsid = null;
        password = "";
      }
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      busySsid = null;
    }
  }
</script>

<button
  bind:this={btnEl}
  type="button"
  class="bar-btn icon-btn wifi-btn"
  class:is-active={isConnected}
  class:is-dimmed={isDimmed}
  class:is-open={open}
  title={networkTooltip(net, error)}
  onclick={() => {
    open = !open;
  }}
>
  {#if net.link.kind === "wired"}
    <Icon name="ethernet" />
  {:else}
    <Icon
      name="wifi"
      strength={wifiStrength}
      off={isWifiOff}
      disconnected={net.link.kind === "none"}
    />
  {/if}
</button>

<Popover {open} onClose={close} anchorEl={btnEl} align="end">
  <div class="qs-header">
    <div class="qs-heading">
      <span class="qs-title">
        {#if net.link.kind === "wired" && !net.wifi.available}
          <Icon name="ethernet" />
        {:else}
          <Icon
            name="wifi"
            strength={wifiStrength}
            off={isWifiOff}
            disconnected={net.link.kind !== "wifi"}
          />
        {/if}
        {net.wifi.available ? "Wi-Fi" : "Network"}
      </span>
      <span class="qs-subtitle">{networkSubtitle(net)}</span>
    </div>
    {#if net.wifi.available}
      <div class="wifi-header-actions">
        <button
          type="button"
          class="bar-btn wifi-scan-btn"
          title="Scan for networks"
          aria-label="Scan for networks"
          disabled={scanning || !net.wifi.enabled || !net.wifi.hardware_enabled}
          onclick={() => void triggerScan()}
        >
          <Icon name="refresh" spinning={scanning} />
        </button>
        <button
          type="button"
          role="switch"
          aria-checked={net.wifi.enabled}
          aria-label="Wi-Fi power"
          disabled={!net.wifi.hardware_enabled}
          class="qs-switch"
          class:is-on={net.wifi.enabled}
          onclick={() => {
            error = null;
            window.webbar.network
              .setWifiEnabled(!net.wifi.enabled)
              .catch((err: unknown) => {
                error = err instanceof Error ? err.message : String(err);
              });
          }}
        ></button>
      </div>
    {/if}
  </div>

  {#if net.link.kind === "wired"}
    <div class="wifi-wired-row">
      <Icon name="ethernet" />
      <span>Wired{net.link.name ? ` · ${net.link.name}` : ""}</span>
    </div>
  {/if}

  {#if error}
    <div class="wifi-error" role="alert">{error}</div>
  {/if}

  <div class="wifi-popover-list">
    {#if !net.available}
      <span class="drawer-empty">NetworkManager unavailable</span>
    {:else if !net.wifi.available}
      <span class="drawer-empty">No Wi-Fi adapter</span>
    {:else if !net.wifi.hardware_enabled}
      <span class="drawer-empty">Wi-Fi disabled by hardware switch</span>
    {:else if !net.wifi.enabled}
      <span class="drawer-empty">Wi-Fi is off</span>
    {:else if net.wifi.networks.length === 0}
      <span class="drawer-empty">No networks found</span>
    {:else}
      {#each net.wifi.networks as ap (ap.ssid)}
        {@const isBusy = busySsid === ap.ssid}
        {@const stateClass = isBusy
          ? "connecting"
          : ap.connected
            ? "connected"
            : ap.known
              ? "known"
              : ""}
        <div
          class="wifi-item"
          animate:flip={{ duration: motionDuration(180), easing: cubicOut }}
        >
          <div class="wifi-row">
            <button
              type="button"
              class="bar-btn wifi-network {stateClass}"
              disabled={Boolean(busySsid)}
              title={`${ap.ssid} · ${securityLabel(ap.security)} · ${ap.strength}%${ap.known ? " · Saved" : ""}`}
              onclick={() => void handleSelectNetwork(ap)}
            >
              <span class="wifi-row-icon" aria-hidden="true">
                <Icon name="wifi" strength={ap.strength} />
              </span>
              <span class="wifi-ssid">{ap.ssid}</span>
              {#if ap.security !== "open"}
                <span class="wifi-lock" aria-hidden="true">
                  <Icon name="lock" />
                </span>
              {/if}
            </button>
            {#if ap.known}
              <button
                type="button"
                class="bar-btn wifi-forget-btn"
                disabled={Boolean(busySsid)}
                title={`Forget ${ap.ssid}`}
                aria-label={`Forget ${ap.ssid}`}
                onclick={() => void handleForget(ap.ssid)}
              >
                ×
              </button>
            {/if}
          </div>

          {#if promptSsid === ap.ssid}
            <form
              class="wifi-psk-form"
              transition:slide={{ duration: motionDuration(140), easing: cubicOut }}
              onsubmit={(e) => void handleConnectWithPassword(e)}
            >
              <input
                bind:this={pskInputEl}
                type="password"
                class="wifi-psk-input"
                placeholder="Password"
                aria-label={`Password for ${ap.ssid}`}
                bind:value={password}
                onkeydown={(e) => {
                  if (e.key === "Escape") {
                    e.stopPropagation();
                    promptSsid = null;
                    password = "";
                  }
                }}
              />
              <button
                type="submit"
                class="bar-btn wifi-psk-submit"
                disabled={!password || Boolean(busySsid)}
              >
                Connect
              </button>
              <button
                type="button"
                class="bar-btn wifi-psk-cancel"
                onclick={() => {
                  promptSsid = null;
                  password = "";
                }}
              >
                Cancel
              </button>
            </form>
          {/if}
        </div>
      {/each}
    {/if}
  </div>
</Popover>

<style>
.wifi-header-actions {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.wifi-scan-btn {
  width: 28px;
  height: 28px;
  padding: 0;
  margin: 0;
  border-radius: var(--radius-sm);
  color: var(--fg-muted);
}

.wifi-scan-btn:hover:not(:disabled) {
  color: var(--fg-color);
}

.wifi-scan-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

@keyframes wifi-spin {
  to {
    transform: rotate(360deg);
  }
}

.wifi-scan-btn :global(.is-spinning) {
  animation: wifi-spin 800ms linear infinite;
}

.wifi-wired-row {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 10px;
  margin-bottom: 8px;
  border-radius: var(--radius-sm);
  background: var(--green-soft);
  color: var(--fg-color);
  font-size: 12px;
  font-weight: 500;
}

.wifi-error {
  margin-bottom: 8px;
  padding: 6px 10px;
  border-radius: var(--radius-sm);
  background: color-mix(in srgb, var(--accent-red) 14%, transparent);
  color: var(--accent-red);
  font-size: 12px;
  line-height: 1.35;
}

.wifi-popover-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 256px;
  max-width: 310px;
  max-height: 320px;
  overflow-y: auto;
}

.wifi-item {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.wifi-row {
  position: relative;
  display: flex;
  align-items: center;
}

.wifi-network {
  flex: 1;
  min-width: 0;
  height: 38px;
  padding: 0 12px;
  margin: 0;
  font-size: 13px;
  justify-content: flex-start;
  gap: 10px;
  border-radius: var(--radius-sm);
}

.wifi-row:has(.wifi-forget-btn):hover .wifi-network,
.wifi-row:has(.wifi-forget-btn):focus-within .wifi-network {
  padding-right: 34px;
}

.wifi-row-icon {
  display: inline-flex;
  align-items: center;
  flex: none;
  color: var(--fg-muted);
  transition: color var(--dur-fast) var(--ease-out);
}

.wifi-ssid {
  flex: 1;
  min-width: 0;
  text-align: left;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.wifi-lock {
  display: inline-flex;
  align-items: center;
  flex: none;
  color: var(--fg-faint);
}

.wifi-network.connected {
  background: var(--green-soft);
}

.wifi-network.connected:hover {
  background: color-mix(in srgb, var(--accent-green) 20%, transparent);
}

.wifi-network.connected .wifi-row-icon {
  color: var(--accent-green);
}

@keyframes wifi-pulse {
  50% {
    opacity: 0.35;
  }
}

.wifi-network.connecting .wifi-row-icon {
  color: var(--accent-color);
  animation: wifi-pulse 700ms ease-in-out infinite;
}

.wifi-forget-btn {
  position: absolute;
  right: 6px;
  width: 24px;
  height: 24px;
  padding: 0;
  margin: 0;
  font-size: 15px;
  line-height: 1;
  color: var(--fg-muted);
  border-radius: var(--radius-sm);
  opacity: 0;
  transition:
    opacity var(--dur-fast) var(--ease-out),
    color var(--dur-fast) var(--ease-out);
}

.wifi-row:hover .wifi-forget-btn,
.wifi-row:focus-within .wifi-forget-btn {
  opacity: 1;
}

.wifi-forget-btn:hover:not(:disabled) {
  color: var(--accent-red);
}

.wifi-psk-form {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 4px 2px 6px;
}

.wifi-psk-input {
  flex: 1;
  min-width: 0;
  height: 30px;
  padding: 0 8px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--panel-border);
  background: var(--surface-color);
  color: var(--fg-color);
  font-size: 12px;
  font-family: inherit;
}

.wifi-psk-input:focus {
  outline: none;
  border-color: var(--accent-color);
}

.wifi-psk-submit,
.wifi-psk-cancel {
  height: 30px;
  padding: 0 10px;
  margin: 0;
  font-size: 11.5px;
  border-radius: var(--radius-sm);
}

.wifi-psk-submit {
  background: var(--accent-color);
  color: var(--panel-bg);
  font-weight: 600;
}

.wifi-psk-submit:disabled {
  opacity: 0.45;
  cursor: default;
}
</style>
