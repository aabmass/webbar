/// <reference types="vite/client" />
import { mount } from "svelte";
import { installDevMocks } from "@webbar/sway-full-bar-shared/devMocks";
import { WIFI_AUTH_SURFACE_ID } from "@webbar/sway-full-bar-shared/network";
import "@webbar/sway-full-bar-shared/styles/theme.css";
import "./styles/base.css";
import App from "./App.svelte";
import WifiAuthDialog from "./components/WifiAuthDialog.svelte";

if (import.meta.env.DEV) {
  installDevMocks();
}

const isWifiAuth = window.webbar.surface === WIFI_AUTH_SURFACE_ID;

mount(isWifiAuth ? WifiAuthDialog : App, {
  target: document.getElementById("root")!,
});
