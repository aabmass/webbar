<script lang="ts">
  import { onMount } from "svelte";
  import {
    WIFI_AUTH_SURFACE_ID,
    readWifiAuthTarget,
    securityLabel,
    subscribeWifiAuthTarget,
    type WifiAuthTarget,
  } from "@webbar/sway-full-bar-shared/network";
  import { fromExternalStore } from "../lib/webbarStore.svelte";
  import Icon from "./Icon.svelte";

  const surfacesStore = fromExternalStore(
    window.webbar.surfaces.subscribe,
    window.webbar.surfaces.get,
  );

  let target = $state<WifiAuthTarget | null>(readWifiAuthTarget());
  let password = $state("");
  let showPassword = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let inputEl = $state<HTMLInputElement | null>(null);

  let visible = $derived(
    surfacesStore.current.find((s) => s.id === WIFI_AUTH_SURFACE_ID)?.visible ??
      true,
  );

  function dismiss() {
    password = "";
    showPassword = false;
    error = null;
    window.webbar.surfaces.hide(WIFI_AUTH_SURFACE_ID);
  }

  $effect(() => {
    if (!visible) return;
    const latest = readWifiAuthTarget();
    if (latest) {
      target = latest;
    }
    password = "";
    error = null;
    requestAnimationFrame(() => inputEl?.focus());
  });

  onMount(() => {
    const unsub = subscribeWifiAuthTarget((next) => {
      target = next;
      password = "";
      showPassword = false;
      error = null;
      requestAnimationFrame(() => inputEl?.focus());
    });
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        dismiss();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      unsub();
      window.removeEventListener("keydown", onKeyDown);
    };
  });

  async function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    if (!target || !password || busy) return;
    busy = true;
    error = null;
    try {
      await window.webbar.network.connect(target.ssid, password);
      dismiss();
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }
</script>

<main class="wifi-auth-shell">
  <form class="wifi-auth-card" onsubmit={(e) => void handleSubmit(e)}>
    <div class="wifi-auth-header">
      <span class="wifi-auth-icon" aria-hidden="true">
        <Icon name="wifi" strength={85} />
      </span>
      <div class="wifi-auth-heading">
        <h1 class="wifi-auth-title">Connect to Wi-Fi</h1>
        <p class="wifi-auth-subtitle">
          {#if target}
            <span>{target.ssid}</span>
            <span class="wifi-auth-sec">
              <Icon name="lock" /> {securityLabel(target.security)}
            </span>
          {:else}
            Select a network from the bar
          {/if}
        </p>
      </div>
    </div>

    <label class="wifi-auth-field">
      <span class="wifi-auth-label">Password</span>
      <div class="wifi-auth-input-wrap">
        <input
          bind:this={inputEl}
          type={showPassword ? "text" : "password"}
          class="wifi-auth-input"
          placeholder="Enter Wi-Fi password"
          aria-label={target ? `Password for ${target.ssid}` : "Wi-Fi password"}
          disabled={!target || busy}
          bind:value={password}
        />
        <button
          type="button"
          class="bar-btn wifi-auth-toggle"
          aria-label={showPassword ? "Hide password" : "Show password"}
          disabled={!target || busy}
          onclick={() => {
            showPassword = !showPassword;
          }}
        >
          {showPassword ? "Hide" : "Show"}
        </button>
      </div>
    </label>

    {#if error}
      <div class="wifi-error" role="alert">{error}</div>
    {/if}

    <div class="wifi-auth-actions">
      <button
        type="button"
        class="bar-btn wifi-auth-cancel"
        disabled={busy}
        onclick={dismiss}
      >
        Cancel
      </button>
      <button
        type="submit"
        class="bar-btn wifi-auth-submit"
        disabled={!target || !password || busy}
      >
        {busy ? "Connecting…" : "Connect"}
      </button>
    </div>
  </form>
</main>

<style>
.wifi-auth-shell {
  width: 100vw;
  height: 100vh;
  padding: 10px;
  display: flex;
  align-items: center;
  justify-content: center;
  box-sizing: border-box;
}

.wifi-auth-card {
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 18px;
  border-radius: var(--radius-lg);
  background: var(--panel-bg);
  color: var(--fg-color);
  border: 1px solid var(--panel-border);
  box-shadow:
    0 14px 36px var(--shadow-lg),
    0 2px 8px var(--shadow-sm);
}

.wifi-auth-header {
  display: flex;
  align-items: center;
  gap: 12px;
}

.wifi-auth-icon {
  width: 36px;
  height: 36px;
  border-radius: var(--radius-md);
  background: var(--surface-color);
  color: var(--accent-color);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
}

.wifi-auth-heading {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.wifi-auth-title {
  margin: 0;
  font-size: 14px;
  font-weight: 700;
  color: var(--fg-color);
}

.wifi-auth-subtitle {
  margin: 0;
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  color: var(--fg-muted);
}

.wifi-auth-sec {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--fg-faint);
}

.wifi-auth-field {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.wifi-auth-label {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--fg-muted);
}

.wifi-auth-input-wrap {
  display: flex;
  align-items: center;
  gap: 6px;
}

.wifi-auth-input {
  flex: 1;
  min-width: 0;
  height: 34px;
  padding: 0 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--panel-border);
  background: var(--surface-color);
  color: var(--fg-color);
  font-size: 13px;
  font-family: inherit;
}

.wifi-auth-input:focus {
  outline: none;
  border-color: var(--accent-color);
}

.wifi-auth-toggle {
  height: 34px;
  padding: 0 10px;
  margin: 0;
  font-size: 11.5px;
  color: var(--fg-muted);
  border-radius: var(--radius-sm);
}

.wifi-error {
  padding: 6px 10px;
  border-radius: var(--radius-sm);
  background: color-mix(in srgb, var(--accent-red) 14%, transparent);
  color: var(--accent-red);
  font-size: 12px;
  line-height: 1.35;
}

.wifi-auth-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 2px;
}

.wifi-auth-cancel,
.wifi-auth-submit {
  height: 32px;
  padding: 0 14px;
  margin: 0;
  font-size: 12.5px;
  border-radius: var(--radius-sm);
}

.wifi-auth-submit {
  background: var(--accent-color);
  color: var(--panel-bg);
  font-weight: 600;
}

.wifi-auth-submit:disabled {
  opacity: 0.45;
  cursor: default;
}
</style>
