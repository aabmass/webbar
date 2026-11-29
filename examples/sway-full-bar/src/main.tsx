/// <reference types="vite/client" />
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { WifiAuthDialog } from "./components/WifiAuthDialog";
import { installDevMocks } from "@webbar/sway-full-bar-shared/devMocks";
import { WIFI_AUTH_SURFACE_ID } from "@webbar/sway-full-bar-shared/network";
import "@webbar/sway-full-bar-shared/styles/bar.css";

if (import.meta.env.DEV) {
  installDevMocks();
}

const isWifiAuth = window.webbar.surface === WIFI_AUTH_SURFACE_ID;

createRoot(document.getElementById("root")!).render(
  <StrictMode>{isWifiAuth ? <WifiAuthDialog /> : <App />}</StrictMode>,
);
