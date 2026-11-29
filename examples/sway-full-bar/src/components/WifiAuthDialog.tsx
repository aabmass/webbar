import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import {
  WIFI_AUTH_SURFACE_ID,
  readWifiAuthTarget,
  securityLabel,
  subscribeWifiAuthTarget,
  type WifiAuthTarget,
} from "@webbar/sway-full-bar-shared/network";
import { LockIcon, WifiIcon } from "./Icons";

export function WifiAuthDialog() {
  const surfaces = useSyncExternalStore(
    window.webbar.surfaces.subscribe,
    window.webbar.surfaces.get,
  );
  const [target, setTarget] = useState<WifiAuthTarget | null>(() =>
    readWifiAuthTarget(),
  );
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const visible =
    surfaces.find((s) => s.id === WIFI_AUTH_SURFACE_ID)?.visible ?? true;

  const dismiss = useCallback(() => {
    setPassword("");
    setShowPassword(false);
    setError(null);
    window.webbar.surfaces.hide(WIFI_AUTH_SURFACE_ID);
  }, []);

  useEffect(() => {
    return subscribeWifiAuthTarget((next) => {
      setTarget(next);
      setPassword("");
      setShowPassword(false);
      setError(null);
      requestAnimationFrame(() => inputRef.current?.focus());
    });
  }, []);

  useEffect(() => {
    setPassword("");
    setShowPassword(false);
    setError(null);
    if (!visible) return;
    const latest = readWifiAuthTarget();
    if (latest) {
      setTarget(latest);
    }
    requestAnimationFrame(() => inputRef.current?.focus());
  }, [visible]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        dismiss();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [dismiss]);

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!target || !password || busy) return;
    setBusy(true);
    setError(null);
    try {
      await window.webbar.network.connect(target.ssid, password);
      dismiss();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="wifi-auth-shell">
      <form
        className="wifi-auth-card"
        onSubmit={(e) => void handleSubmit(e)}
      >
        <div className="wifi-auth-header">
          <span className="wifi-auth-icon" aria-hidden="true">
            <WifiIcon strength={85} />
          </span>
          <div className="wifi-auth-heading">
            <h1 className="wifi-auth-title">Connect to Wi-Fi</h1>
            <p className="wifi-auth-subtitle">
              {target ? (
                <>
                  <span>{target.ssid}</span>
                  <span className="wifi-auth-sec">
                    <LockIcon /> {securityLabel(target.security)}
                  </span>
                </>
              ) : (
                "Select a network from the bar"
              )}
            </p>
          </div>
        </div>

        <label className="wifi-auth-field">
          <span className="wifi-auth-label">Password</span>
          <div className="wifi-auth-input-wrap">
            <input
              ref={inputRef}
              type={showPassword ? "text" : "password"}
              className="wifi-auth-input"
              placeholder="Enter Wi-Fi password"
              aria-label={
                target ? `Password for ${target.ssid}` : "Wi-Fi password"
              }
              autoFocus
              disabled={!target || busy}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
            <button
              type="button"
              className="bar-btn wifi-auth-toggle"
              aria-label={showPassword ? "Hide password" : "Show password"}
              disabled={!target || busy}
              onClick={() => setShowPassword((prev) => !prev)}
            >
              {showPassword ? "Hide" : "Show"}
            </button>
          </div>
        </label>

        {error && (
          <div className="wifi-error" role="alert">
            {error}
          </div>
        )}

        <div className="wifi-auth-actions">
          <button
            type="button"
            className="bar-btn wifi-auth-cancel"
            disabled={busy}
            onClick={dismiss}
          >
            Cancel
          </button>
          <button
            type="submit"
            className="bar-btn wifi-auth-submit"
            disabled={!target || !password || busy}
          >
            {busy ? "Connecting…" : "Connect"}
          </button>
        </div>
      </form>
    </main>
  );
}
