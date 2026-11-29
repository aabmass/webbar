import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import type { WifiNetwork } from "@webbar/types";
import {
  hasWifiAuthSurface,
  networkSubtitle,
  networkTooltip,
  openWifiAuthSurface,
  securityLabel,
} from "@webbar/sway-full-bar-shared/network";
import { EthernetIcon, LockIcon, RefreshIcon, WifiIcon } from "./Icons";
import { Popover } from "./Popover";

export function Network() {
  const net = useSyncExternalStore(
    window.webbar.network.subscribe,
    window.webbar.network.get,
  );
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);
  const [busySsid, setBusySsid] = useState<string | null>(null);
  const [promptSsid, setPromptSsid] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const btnRef = useRef<HTMLButtonElement>(null);
  const pskInputRef = useRef<HTMLInputElement>(null);

  const close = useCallback(() => {
    setOpen(false);
    setPromptSsid(null);
    setPassword("");
    setError(null);
  }, []);

  const triggerScan = useCallback(async () => {
    if (scanning || !net.wifi.available || !net.wifi.enabled || !net.wifi.hardware_enabled) {
      return;
    }
    setScanning(true);
    setError(null);
    try {
      await window.webbar.network.scan();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setScanning(false);
    }
  }, [scanning, net.wifi.available, net.wifi.enabled, net.wifi.hardware_enabled]);

  useEffect(() => {
    if (open && net.wifi.available && net.wifi.enabled && net.wifi.hardware_enabled) {
      void window.webbar.network.scan().catch(() => {});
    }
  }, [open, net.wifi.available, net.wifi.enabled, net.wifi.hardware_enabled]);

  useEffect(() => {
    if (promptSsid) {
      pskInputRef.current?.focus();
    }
  }, [promptSsid]);

  async function handleSelectNetwork(ap: WifiNetwork) {
    if (busySsid) return;
    setError(null);

    if (ap.connected) {
      setBusySsid(ap.ssid);
      try {
        await window.webbar.network.disconnect();
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusySsid(null);
      }
      return;
    }

    if (ap.known || ap.security === "open") {
      setPromptSsid(null);
      setPassword("");
      setBusySsid(ap.ssid);
      try {
        await window.webbar.network.connect(ap.ssid);
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusySsid(null);
      }
      return;
    }

    if (ap.security === "enterprise") {
      setPromptSsid(null);
      setError("Configure Enterprise networks in NetworkManager");
      return;
    }

    if (hasWifiAuthSurface()) {
      close();
      openWifiAuthSurface({ ssid: ap.ssid, security: ap.security });
      return;
    }

    if (promptSsid === ap.ssid) {
      setPromptSsid(null);
      setPassword("");
    } else {
      setPromptSsid(ap.ssid);
      setPassword("");
    }
  }

  async function handleConnectWithPassword(e: React.FormEvent) {
    e.preventDefault();
    if (!promptSsid || !password || busySsid) return;
    const ssid = promptSsid;
    const psk = password;
    setBusySsid(ssid);
    setError(null);
    try {
      await window.webbar.network.connect(ssid, psk);
      setPromptSsid(null);
      setPassword("");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusySsid(null);
    }
  }

  async function handleForget(ssid: string) {
    if (busySsid) return;
    setBusySsid(ssid);
    setError(null);
    try {
      await window.webbar.network.forget(ssid);
      if (promptSsid === ssid) {
        setPromptSsid(null);
        setPassword("");
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusySsid(null);
    }
  }

  const wifiStrength =
    net.link.kind === "wifi"
      ? Math.round(net.link.strength * 100)
      : (net.wifi.networks.find((n) => n.connected)?.strength ?? 0);
  const isConnected = net.link.kind !== "none";
  const isWifiOff =
    net.wifi.available && (!net.wifi.enabled || !net.wifi.hardware_enabled);
  const isDimmed =
    !net.available || (net.link.kind !== "wired" && isWifiOff) || Boolean(error);

  return (
    <>
      <button
        ref={btnRef}
        type="button"
        className={`bar-btn icon-btn wifi-btn${isConnected ? " is-active" : ""}${isDimmed ? " is-dimmed" : ""}${open ? " is-open" : ""}`}
        title={networkTooltip(net, error)}
        onClick={() => setOpen((prev) => !prev)}
      >
        {net.link.kind === "wired" ? (
          <EthernetIcon />
        ) : (
          <WifiIcon
            strength={wifiStrength}
            off={isWifiOff}
            disconnected={net.link.kind === "none"}
          />
        )}
      </button>

      <Popover open={open} onClose={close} anchorRef={btnRef} align="end">
        <div className="qs-header">
          <div className="qs-heading">
            <span className="qs-title">
              {net.link.kind === "wired" && !net.wifi.available ? (
                <EthernetIcon />
              ) : (
                <WifiIcon
                  strength={wifiStrength}
                  off={isWifiOff}
                  disconnected={net.link.kind !== "wifi"}
                />
              )}{" "}
              {net.wifi.available ? "Wi-Fi" : "Network"}
            </span>
            <span className="qs-subtitle">{networkSubtitle(net)}</span>
          </div>
          {net.wifi.available && (
            <div className="wifi-header-actions">
              <button
                type="button"
                className="bar-btn wifi-scan-btn"
                title="Scan for networks"
                aria-label="Scan for networks"
                disabled={
                  scanning || !net.wifi.enabled || !net.wifi.hardware_enabled
                }
                onClick={() => void triggerScan()}
              >
                <RefreshIcon spinning={scanning} />
              </button>
              <button
                type="button"
                role="switch"
                aria-checked={net.wifi.enabled}
                aria-label="Wi-Fi power"
                disabled={!net.wifi.hardware_enabled}
                className={`qs-switch${net.wifi.enabled ? " is-on" : ""}`}
                onClick={() => {
                  setError(null);
                  window.webbar.network
                    .setWifiEnabled(!net.wifi.enabled)
                    .catch((err: unknown) =>
                      setError(
                        err instanceof Error ? err.message : String(err),
                      ),
                    );
                }}
              />
            </div>
          )}
        </div>

        {net.link.kind === "wired" && (
          <div className="wifi-wired-row">
            <EthernetIcon />
            <span>
              Wired{net.link.name ? ` · ${net.link.name}` : ""}
            </span>
          </div>
        )}

        {error && (
          <div className="wifi-error" role="alert">
            {error}
          </div>
        )}

        <div className="wifi-popover-list">
          {!net.available ? (
            <span className="drawer-empty">NetworkManager unavailable</span>
          ) : !net.wifi.available ? (
            <span className="drawer-empty">No Wi-Fi adapter</span>
          ) : !net.wifi.hardware_enabled ? (
            <span className="drawer-empty">
              Wi-Fi disabled by hardware switch
            </span>
          ) : !net.wifi.enabled ? (
            <span className="drawer-empty">Wi-Fi is off</span>
          ) : net.wifi.networks.length === 0 ? (
            <span className="drawer-empty">No networks found</span>
          ) : (
            net.wifi.networks.map((ap) => {
              const isBusy = busySsid === ap.ssid;
              const stateClass = isBusy
                ? "connecting"
                : ap.connected
                  ? "connected"
                  : ap.known
                    ? "known"
                    : "";
              const showingPrompt = promptSsid === ap.ssid;
              return (
                <div key={ap.ssid} className="wifi-item">
                  <div className="wifi-row">
                    <button
                      type="button"
                      className={`bar-btn wifi-network ${stateClass}`}
                      disabled={Boolean(busySsid)}
                      title={`${ap.ssid} · ${securityLabel(ap.security)} · ${ap.strength}%${ap.known ? " · Saved" : ""}`}
                      onClick={() => void handleSelectNetwork(ap)}
                    >
                      <span className="wifi-row-icon" aria-hidden="true">
                        <WifiIcon strength={ap.strength} />
                      </span>
                      <span className="wifi-ssid">{ap.ssid}</span>
                      {ap.security !== "open" && (
                        <span className="wifi-lock" aria-hidden="true">
                          <LockIcon />
                        </span>
                      )}
                    </button>
                    {ap.known && (
                      <button
                        type="button"
                        className="bar-btn wifi-forget-btn"
                        disabled={Boolean(busySsid)}
                        title={`Forget ${ap.ssid}`}
                        aria-label={`Forget ${ap.ssid}`}
                        onClick={() => void handleForget(ap.ssid)}
                      >
                        ×
                      </button>
                    )}
                  </div>
                  {showingPrompt && (
                    <form
                      className="wifi-psk-form"
                      onSubmit={(e) => void handleConnectWithPassword(e)}
                    >
                      <input
                        ref={pskInputRef}
                        type="password"
                        className="wifi-psk-input"
                        placeholder="Password"
                        aria-label={`Password for ${ap.ssid}`}
                        value={password}
                        onChange={(e) => setPassword(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Escape") {
                            e.stopPropagation();
                            setPromptSsid(null);
                            setPassword("");
                          }
                        }}
                      />
                      <button
                        type="submit"
                        className="bar-btn wifi-psk-submit"
                        disabled={!password || Boolean(busySsid)}
                      >
                        Connect
                      </button>
                      <button
                        type="button"
                        className="bar-btn wifi-psk-cancel"
                        onClick={() => {
                          setPromptSsid(null);
                          setPassword("");
                        }}
                      >
                        Cancel
                      </button>
                    </form>
                  )}
                </div>
              );
            })
          )}
        </div>
      </Popover>
    </>
  );
}
