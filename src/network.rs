//! NetworkManager state watcher & Wi-Fi controller via `zbus` on the system bus.

use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use async_io::Timer;
use futures_util::stream::StreamExt;
use futures_util::FutureExt;
use serde::Serialize;
use zbus::proxy::CacheProperties;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

use crate::bridge::{reply_err, reply_ok, BridgeEvent, RedactedString, SendEvent};

const NM_BUS: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const NM_WIRELESS_IFACE: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const NM_SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

const NM_DEVICE_TYPE_WIFI: u32 = 2;
const NM_AP_FLAGS_PRIVACY: u32 = 0x0001;
const NM_AP_SEC_KEY_MGMT_PSK: u32 = 0x0100;
const NM_AP_SEC_KEY_MGMT_802_1X: u32 = 0x0200;
const NM_AP_SEC_KEY_MGMT_SAE: u32 = 0x0400;

/// Device states 40 (PREPARE) through 90 (SECONDARIES) represent an active
/// connection attempt in NetworkManager.
const NM_DEVICE_STATE_PREPARE: u32 = 40;
const NM_DEVICE_STATE_SECONDARIES: u32 = 90;

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager"
)]
trait NmManager {
    #[zbus(property)]
    fn connectivity(&self) -> zbus::Result<u32>;

    #[zbus(property)]
    fn primary_connection(&self) -> zbus::Result<OwnedObjectPath>;

    #[zbus(property)]
    fn wireless_enabled(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn set_wireless_enabled(&self, value: bool) -> zbus::Result<()>;

    #[zbus(property)]
    fn wireless_hardware_enabled(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn devices(&self) -> zbus::Result<Vec<OwnedObjectPath>>;

    fn activate_connection(
        &self,
        connection: &ObjectPath<'_>,
        device: &ObjectPath<'_>,
        specific_object: &ObjectPath<'_>,
    ) -> zbus::Result<OwnedObjectPath>;

    fn add_and_activate_connection(
        &self,
        connection: HashMap<&str, HashMap<&str, Value<'_>>>,
        device: &ObjectPath<'_>,
        specific_object: &ObjectPath<'_>,
    ) -> zbus::Result<(OwnedObjectPath, OwnedObjectPath)>;
}

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager.Device",
    default_service = "org.freedesktop.NetworkManager"
)]
trait NmDevice {
    #[zbus(property)]
    fn device_type(&self) -> zbus::Result<u32>;

    #[zbus(property)]
    fn interface(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn state(&self) -> zbus::Result<u32>;

    fn disconnect(&self) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager.Device.Wireless",
    default_service = "org.freedesktop.NetworkManager"
)]
trait NmWireless {
    #[zbus(property)]
    fn active_access_point(&self) -> zbus::Result<OwnedObjectPath>;

    #[zbus(property)]
    fn access_points(&self) -> zbus::Result<Vec<OwnedObjectPath>>;

    fn request_scan(&self, options: HashMap<&str, Value<'_>>) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager.AccessPoint",
    default_service = "org.freedesktop.NetworkManager"
)]
trait NmAccessPoint {
    #[zbus(property)]
    fn ssid(&self) -> zbus::Result<Vec<u8>>;

    #[zbus(property)]
    fn strength(&self) -> zbus::Result<u8>;

    #[zbus(property)]
    fn flags(&self) -> zbus::Result<u32>;

    #[zbus(property)]
    fn wpa_flags(&self) -> zbus::Result<u32>;

    #[zbus(property)]
    fn rsn_flags(&self) -> zbus::Result<u32>;
}

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager.Connection.Active",
    default_service = "org.freedesktop.NetworkManager"
)]
trait NmActiveConnection {
    #[zbus(property, name = "Type")]
    fn conn_type(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn id(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn specific_object(&self) -> zbus::Result<OwnedObjectPath>;
}

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager.Settings",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager/Settings"
)]
trait NmSettings {
    fn list_connections(&self) -> zbus::Result<Vec<OwnedObjectPath>>;
}

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager.Settings.Connection",
    default_service = "org.freedesktop.NetworkManager"
)]
trait NmSettingsConnection {
    fn get_settings(&self) -> zbus::Result<HashMap<String, HashMap<String, OwnedValue>>>;
    fn delete(&self) -> zbus::Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../preload/src/generated/")]
#[serde(rename_all = "lowercase")]
pub enum Connectivity {
    Unknown,
    None,
    Portal,
    Limited,
    Full,
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../preload/src/generated/")]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum NetworkLink {
    Wifi {
        name: String,
        ssid: String,
        strength: f64,
    },
    Wired {
        name: String,
    },
    Other {
        name: String,
    },
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../preload/src/generated/")]
#[serde(rename_all = "lowercase")]
pub enum WifiSecurity {
    Open,
    Wep,
    Wpa,
    Wpa3,
    Enterprise,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../preload/src/generated/")]
pub struct WifiNetwork {
    pub ssid: String,
    pub ap_path: String,
    pub strength: u8,
    pub security: WifiSecurity,
    pub connected: bool,
    pub known: bool,
    pub connection_path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../preload/src/generated/")]
pub struct WifiState {
    pub available: bool,
    pub enabled: bool,
    pub hardware_enabled: bool,
    pub connecting: bool,
    pub device_path: Option<String>,
    pub interface: Option<String>,
    pub networks: Vec<WifiNetwork>,
}

#[derive(Clone, Default)]
pub struct NetworkController {
    _marker: (),
}

pub fn map_connectivity(raw: u32) -> Connectivity {
    match raw {
        1 => Connectivity::None,
        2 => Connectivity::Portal,
        3 => Connectivity::Limited,
        4 => Connectivity::Full,
        _ => Connectivity::Unknown,
    }
}

pub fn map_link(
    conn_type: Option<&str>,
    name: Option<String>,
    wifi_ssid: Option<String>,
    wifi_strength: Option<u8>,
) -> NetworkLink {
    let Some(kind) = conn_type else {
        return NetworkLink::None;
    };
    let name = name.unwrap_or_default();
    match kind {
        "802-11-wireless" => NetworkLink::Wifi {
            ssid: wifi_ssid.unwrap_or_else(|| name.clone()),
            name,
            strength: f64::from(wifi_strength.unwrap_or(0).min(100)) / 100.0,
        },
        "802-3-ethernet" => NetworkLink::Wired { name },
        _ => NetworkLink::Other { name },
    }
}

pub fn map_wifi_security(flags: u32, wpa_flags: u32, rsn_flags: u32) -> WifiSecurity {
    let combined = wpa_flags | rsn_flags;
    if combined & NM_AP_SEC_KEY_MGMT_802_1X != 0 {
        WifiSecurity::Enterprise
    } else if rsn_flags & NM_AP_SEC_KEY_MGMT_SAE != 0 {
        WifiSecurity::Wpa3
    } else if combined != 0 {
        WifiSecurity::Wpa
    } else if flags & NM_AP_FLAGS_PRIVACY != 0 {
        WifiSecurity::Wep
    } else {
        WifiSecurity::Open
    }
}

fn is_sae_only(wpa_flags: u32, rsn_flags: u32) -> bool {
    (rsn_flags & NM_AP_SEC_KEY_MGMT_SAE != 0)
        && (rsn_flags & NM_AP_SEC_KEY_MGMT_PSK == 0)
        && (wpa_flags & NM_AP_SEC_KEY_MGMT_PSK == 0)
}

#[derive(Debug, Clone)]
pub struct RawAccessPoint {
    pub path: String,
    pub ssid: String,
    pub strength: u8,
    pub security: WifiSecurity,
    pub active: bool,
}

pub fn dedupe_and_sort_networks(
    aps: Vec<RawAccessPoint>,
    saved_connections: &HashMap<String, Vec<String>>,
) -> Vec<WifiNetwork> {
    let mut by_ssid: HashMap<String, WifiNetwork> = HashMap::new();

    for ap in aps {
        if ap.ssid.is_empty() {
            continue;
        }
        let strength = ap.strength.min(100);
        let saved_path = saved_connections
            .get(&ap.ssid)
            .and_then(|paths| paths.first().cloned());
        let known = saved_path.is_some();

        match by_ssid.get_mut(&ap.ssid) {
            Some(existing) => {
                if ap.active {
                    existing.connected = true;
                    existing.ap_path = ap.path;
                    existing.strength = strength;
                    existing.security = existing.security.max(ap.security);
                } else {
                    if !existing.connected && strength > existing.strength {
                        existing.ap_path = ap.path;
                    }
                    if strength > existing.strength {
                        existing.strength = strength;
                    }
                    existing.security = existing.security.max(ap.security);
                }
            }
            None => {
                by_ssid.insert(
                    ap.ssid.clone(),
                    WifiNetwork {
                        ssid: ap.ssid,
                        ap_path: ap.path,
                        strength,
                        security: ap.security,
                        connected: ap.active,
                        known,
                        connection_path: saved_path,
                    },
                );
            }
        }
    }

    let mut networks: Vec<WifiNetwork> = by_ssid.into_values().collect();
    networks.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.known.cmp(&a.known))
            .then_with(|| b.strength.cmp(&a.strength))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    networks
}

fn normalize_dbus_path(raw: Option<String>) -> Option<String> {
    raw.filter(|p| !p.is_empty() && p != "/")
}

fn extract_wifi_ssid_from_settings(
    settings: &HashMap<String, HashMap<String, OwnedValue>>,
) -> Option<String> {
    let conn_section = settings.get("connection")?;
    let conn_type = match conn_section.get("type").map(|v| &**v) {
        Some(Value::Str(s)) => s.as_str(),
        _ => return None,
    };
    if conn_type != "802-11-wireless" {
        return None;
    }
    let wifi_section = settings.get("802-11-wireless")?;
    let ssid_val = wifi_section.get("ssid")?;
    match &**ssid_val {
        Value::Array(arr) => {
            let mut bytes = Vec::with_capacity(arr.len());
            for item in arr.iter() {
                if let Value::U8(b) = item {
                    bytes.push(*b);
                }
            }
            let ssid = String::from_utf8_lossy(&bytes).into_owned();
            if ssid.is_empty() {
                None
            } else {
                Some(ssid)
            }
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TrackedPaths {
    primary_connection: Option<String>,
    active_ap: Option<String>,
    wifi_device: Option<String>,
}

fn is_immediate_nm_signal(
    iface: Option<&str>,
    member: Option<&str>,
    path: Option<&str>,
    tracked: &TrackedPaths,
) -> bool {
    if matches!(iface, Some(NM_SETTINGS_IFACE)) {
        return matches!(member, Some("NewConnection" | "ConnectionRemoved"));
    }
    let Some(path) = path else {
        return true;
    };
    path == NM_PATH
        || path == NM_SETTINGS_PATH
        || tracked.primary_connection.as_deref() == Some(path)
        || tracked.wifi_device.as_deref() == Some(path)
        || tracked.active_ap.as_deref() == Some(path)
}

fn is_coalesced_wifi_signal(iface: Option<&str>, member: Option<&str>, path: Option<&str>) -> bool {
    if matches!(iface, Some(NM_WIRELESS_IFACE))
        && matches!(member, Some("AccessPointAdded" | "AccessPointRemoved"))
    {
        return true;
    }
    matches!(iface, Some(PROPS_IFACE))
        && path.is_some_and(|p| p.starts_with("/org/freedesktop/NetworkManager/AccessPoint/"))
}

async fn fetch_saved_wifi_connections(conn: &Connection) -> HashMap<String, Vec<String>> {
    let mut saved: HashMap<String, Vec<String>> = HashMap::new();
    let Ok(settings_proxy) = NmSettingsProxy::builder(conn)
        .cache_properties(CacheProperties::No)
        .build()
        .await
    else {
        return saved;
    };
    let Ok(paths) = settings_proxy.list_connections().await else {
        return saved;
    };
    for path in paths {
        let Ok(conn_proxy) = NmSettingsConnectionProxy::builder(conn)
            .path(path.as_ref())
            .map(|b| b.cache_properties(CacheProperties::No))
        else {
            continue;
        };
        let Ok(conn_proxy) = conn_proxy.build().await else {
            continue;
        };
        let Ok(settings) = conn_proxy.get_settings().await else {
            continue;
        };
        if let Some(ssid) = extract_wifi_ssid_from_settings(&settings) {
            saved.entry(ssid).or_default().push(path.to_string());
        }
    }
    saved
}

async fn fetch_network_state(
    conn: &Connection,
    saved_connections: &HashMap<String, Vec<String>>,
) -> Option<(Connectivity, NetworkLink, WifiState, TrackedPaths)> {
    let nm = NmManagerProxy::builder(conn)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .ok()?;

    let connectivity = map_connectivity(nm.connectivity().await.ok()?);
    let primary_connection =
        normalize_dbus_path(nm.primary_connection().await.ok().map(|p| p.to_string()));
    let wireless_enabled = nm.wireless_enabled().await.unwrap_or(false);
    let wireless_hw_enabled = nm.wireless_hardware_enabled().await.unwrap_or(true);
    let devices = nm.devices().await.unwrap_or_default();

    let mut active_ap: Option<String> = None;
    let link = if let Some(ref primary) = primary_connection {
        if let Ok(ac) = NmActiveConnectionProxy::builder(conn)
            .path(primary.as_str())
            .ok()?
            .cache_properties(CacheProperties::No)
            .build()
            .await
        {
            let conn_type = ac.conn_type().await.ok();
            let conn_name = ac.id().await.ok();
            let (ssid, strength) = if conn_type.as_deref() == Some("802-11-wireless") {
                let ap_path =
                    normalize_dbus_path(ac.specific_object().await.ok().map(|p| p.to_string()));
                active_ap = ap_path.clone();
                if let Some(ref ap) = ap_path {
                    if let Ok(ap_proxy) = NmAccessPointProxy::builder(conn)
                        .path(ap.as_str())
                        .ok()?
                        .cache_properties(CacheProperties::No)
                        .build()
                        .await
                    {
                        let ssid = ap_proxy
                            .ssid()
                            .await
                            .ok()
                            .map(|b| String::from_utf8_lossy(&b).into_owned());
                        let strength = ap_proxy.strength().await.ok();
                        (ssid, strength)
                    } else {
                        (None, None)
                    }
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            };
            map_link(conn_type.as_deref(), conn_name, ssid, strength)
        } else {
            NetworkLink::None
        }
    } else {
        NetworkLink::None
    };

    let mut wifi = WifiState {
        available: false,
        enabled: wireless_enabled,
        hardware_enabled: wireless_hw_enabled,
        connecting: false,
        device_path: None,
        interface: None,
        networks: Vec::new(),
    };
    let mut wifi_device_path: Option<String> = None;

    for dev_path in devices {
        let Ok(builder) = NmDeviceProxy::builder(conn).path(dev_path.as_ref()) else {
            continue;
        };
        let Ok(dev) = builder.cache_properties(CacheProperties::No).build().await else {
            continue;
        };
        if dev.device_type().await.ok() != Some(NM_DEVICE_TYPE_WIFI) {
            continue;
        }
        let dev_path_str = dev_path.to_string();
        let dev_state = dev.state().await.unwrap_or(0);
        let iface = dev.interface().await.ok();
        wifi.available = true;
        wifi.connecting = (NM_DEVICE_STATE_PREPARE..=NM_DEVICE_STATE_SECONDARIES).contains(&dev_state);
        wifi.device_path = Some(dev_path_str.clone());
        wifi.interface = iface;
        wifi_device_path = Some(dev_path_str);

        if wireless_enabled && wireless_hw_enabled {
            if let Ok(w_builder) = NmWirelessProxy::builder(conn).path(dev_path.as_ref()) {
                if let Ok(wireless) = w_builder.cache_properties(CacheProperties::No).build().await
                {
                    let dev_active_ap = normalize_dbus_path(
                        wireless
                            .active_access_point()
                            .await
                            .ok()
                            .map(|p| p.to_string()),
                    );
                    if active_ap.is_none() {
                        active_ap = dev_active_ap.clone();
                    }
                    let ap_paths = wireless.access_points().await.unwrap_or_default();
                    let mut raw_aps = Vec::with_capacity(ap_paths.len());
                    for ap_path in ap_paths {
                        let Ok(ap_builder) =
                            NmAccessPointProxy::builder(conn).path(ap_path.as_ref())
                        else {
                            continue;
                        };
                        let Ok(ap_proxy) = ap_builder
                            .cache_properties(CacheProperties::No)
                            .build()
                            .await
                        else {
                            continue;
                        };
                        let Ok(ssid_bytes) = ap_proxy.ssid().await else {
                            continue;
                        };
                        let ssid = String::from_utf8_lossy(&ssid_bytes).into_owned();
                        let strength = ap_proxy.strength().await.unwrap_or(0);
                        let flags = ap_proxy.flags().await.unwrap_or(0);
                        let wpa_flags = ap_proxy.wpa_flags().await.unwrap_or(0);
                        let rsn_flags = ap_proxy.rsn_flags().await.unwrap_or(0);
                        let path_str = ap_path.to_string();
                        let active = dev_active_ap.as_deref() == Some(path_str.as_str());
                        raw_aps.push(RawAccessPoint {
                            path: path_str,
                            ssid,
                            strength,
                            security: map_wifi_security(flags, wpa_flags, rsn_flags),
                            active,
                        });
                    }
                    wifi.networks = dedupe_and_sort_networks(raw_aps, saved_connections);
                }
            }
        }
        break;
    }

    Some((
        connectivity,
        link,
        wifi,
        TrackedPaths {
            primary_connection,
            active_ap,
            wifi_device: wifi_device_path,
        },
    ))
}

pub fn spawn(send: SendEvent) -> NetworkController {
    thread::spawn(move || {
        async_io::block_on(async move {
            let conn = match Connection::system().await {
                Ok(c) => c,
                Err(err) => {
                    eprintln!("webbar: system D-Bus unavailable for network: {err}");
                    send(BridgeEvent::NetworkState {
                        available: false,
                        connectivity: Connectivity::Unknown,
                        link: NetworkLink::None,
                        wifi: WifiState::default(),
                    });
                    return;
                }
            };

            let Ok(rule) = MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(NM_BUS)
                .map(|b| b.build())
            else {
                return;
            };

            let mut stream = MessageStream::for_match_rule(rule, &conn, Some(128))
                .await
                .ok();

            let mut last: Option<(bool, Connectivity, NetworkLink, WifiState)> = None;
            let mut emit = |available: bool,
                            connectivity: Connectivity,
                            link: NetworkLink,
                            wifi: WifiState| {
                if last.as_ref().is_some_and(|(a, c, l, w)| {
                    *a == available && *c == connectivity && l == &link && w == &wifi
                }) {
                    return;
                }
                last = Some((available, connectivity, link.clone(), wifi.clone()));
                send(BridgeEvent::NetworkState {
                    available,
                    connectivity,
                    link,
                    wifi,
                });
            };

            let mut saved_connections = fetch_saved_wifi_connections(&conn).await;
            let mut tracked = if let Some((connectivity, link, wifi, next_tracked)) =
                fetch_network_state(&conn, &saved_connections).await
            {
                emit(true, connectivity, link, wifi);
                next_tracked
            } else {
                emit(
                    false,
                    Connectivity::Unknown,
                    NetworkLink::None,
                    WifiState::default(),
                );
                TrackedPaths::default()
            };

            let Some(ref mut stream) = stream else {
                return;
            };

            let mut pending_timer: Option<Timer> = None;
            let mut refresh_saved = false;

            loop {
                let should_refresh = futures_util::select! {
                    msg = stream.next().fuse() => {
                        let Some(Ok(msg)) = msg else { break; };
                        let header = msg.header();
                        let iface = header.interface().map(|i| i.as_str());
                        let member = header.member().map(|m| m.as_str());
                        let sig_path = header.path().map(|p| p.as_str());

                        if matches!(iface, Some(NM_SETTINGS_IFACE))
                            && matches!(member, Some("NewConnection" | "ConnectionRemoved"))
                        {
                            refresh_saved = true;
                        }

                        if is_immediate_nm_signal(iface, member, sig_path, &tracked) {
                            pending_timer = None;
                            true
                        } else if is_coalesced_wifi_signal(iface, member, sig_path) {
                            if pending_timer.is_none() {
                                pending_timer = Some(Timer::after(Duration::from_millis(250)));
                            }
                            false
                        } else {
                            false
                        }
                    }
                    _ = async {
                        match pending_timer.as_mut() {
                            Some(t) => {
                                t.await;
                            }
                            None => futures_util::future::pending::<()>().await,
                        }
                    }.fuse() => {
                        pending_timer = None;
                        true
                    }
                };

                if should_refresh {
                    if refresh_saved {
                        saved_connections = fetch_saved_wifi_connections(&conn).await;
                        refresh_saved = false;
                    }
                    if let Some((connectivity, link, wifi, next_tracked)) =
                        fetch_network_state(&conn, &saved_connections).await
                    {
                        tracked = next_tracked;
                        emit(true, connectivity, link, wifi);
                    }
                }
            }
        });
    });

    NetworkController { _marker: () }
}

fn find_wifi_device_blocking(
    conn: &zbus::blocking::Connection,
) -> Result<(NmManagerProxyBlocking<'_>, OwnedObjectPath), String> {
    let nm = NmManagerProxyBlocking::builder(conn)
        .cache_properties(CacheProperties::No)
        .build()
        .map_err(|e| e.to_string())?;
    let devices = nm.devices().map_err(|e| e.to_string())?;
    for dev_path in devices {
        let is_wifi = {
            let dev = NmDeviceProxyBlocking::builder(conn)
                .path(dev_path.as_ref())
                .map_err(|e| e.to_string())?
                .cache_properties(CacheProperties::No)
                .build()
                .map_err(|e| e.to_string())?;
            dev.device_type().ok() == Some(NM_DEVICE_TYPE_WIFI)
        };
        if is_wifi {
            return Ok((nm, dev_path));
        }
    }
    Err("No Wi-Fi adapter available".to_string())
}

fn find_saved_wifi_connections_blocking(
    conn: &zbus::blocking::Connection,
    target_ssid: &str,
) -> Result<Vec<OwnedObjectPath>, String> {
    let settings_proxy = NmSettingsProxyBlocking::builder(conn)
        .cache_properties(CacheProperties::No)
        .build()
        .map_err(|e| e.to_string())?;
    let mut matches = Vec::new();
    for path in settings_proxy
        .list_connections()
        .map_err(|e| e.to_string())?
    {
        let matched = {
            let Ok(conn_proxy) = NmSettingsConnectionProxyBlocking::builder(conn)
                .path(path.as_ref())
                .and_then(|b| b.cache_properties(CacheProperties::No).build())
            else {
                continue;
            };
            let Ok(settings) = conn_proxy.get_settings() else {
                continue;
            };
            extract_wifi_ssid_from_settings(&settings).as_deref() == Some(target_ssid)
        };
        if matched {
            matches.push(path);
        }
    }
    Ok(matches)
}

impl NetworkController {
    pub fn set_wifi_enabled(&self, req_id: u32, enabled: bool, send: SendEvent) {
        thread::spawn(move || {
            let res = (|| -> Result<(), String> {
                let conn = zbus::blocking::Connection::system().map_err(|e| e.to_string())?;
                let nm = NmManagerProxyBlocking::builder(&conn)
                    .cache_properties(CacheProperties::No)
                    .build()
                    .map_err(|e| e.to_string())?;
                nm.set_wireless_enabled(enabled)
                    .map_err(|e| e.to_string())?;
                Ok(())
            })();
            match res {
                Ok(()) => reply_ok(&send, req_id),
                Err(err) => reply_err(&send, req_id, err),
            }
        });
    }

    pub fn scan(&self, req_id: u32, send: SendEvent) {
        thread::spawn(move || {
            let res = (|| -> Result<(), String> {
                let conn = zbus::blocking::Connection::system().map_err(|e| e.to_string())?;
                let (_nm, dev_path) = find_wifi_device_blocking(&conn)?;
                let wireless = NmWirelessProxyBlocking::builder(&conn)
                    .path(dev_path.as_ref())
                    .map_err(|e| e.to_string())?
                    .cache_properties(CacheProperties::No)
                    .build()
                    .map_err(|e| e.to_string())?;
                match wireless.request_scan(HashMap::new()) {
                    Ok(()) => Ok(()),
                    Err(err) => {
                        let msg = err.to_string();
                        if msg.contains("Scanning not allowed immediately")
                            || msg.contains("AlreadyInProgress")
                        {
                            Ok(())
                        } else {
                            Err(msg)
                        }
                    }
                }
            })();
            match res {
                Ok(()) => reply_ok(&send, req_id),
                Err(err) => reply_err(&send, req_id, err),
            }
        });
    }

    pub fn connect(
        &self,
        req_id: u32,
        ssid: String,
        password: Option<RedactedString>,
        send: SendEvent,
    ) {
        thread::spawn(move || {
            let res = (|| -> Result<(), String> {
                if ssid.is_empty() {
                    return Err("SSID must not be empty".to_string());
                }
                let conn = zbus::blocking::Connection::system().map_err(|e| e.to_string())?;
                let (nm, dev_path) = find_wifi_device_blocking(&conn)?;
                let wireless = NmWirelessProxyBlocking::builder(&conn)
                    .path(dev_path.as_ref())
                    .map_err(|e| e.to_string())?
                    .cache_properties(CacheProperties::No)
                    .build()
                    .map_err(|e| e.to_string())?;

                // Find strongest matching AP for this SSID to determine path & security
                let mut best_ap: Option<(OwnedObjectPath, u8, WifiSecurity, bool)> = None;
                for ap_path in wireless.access_points().unwrap_or_default() {
                    let Ok(ap) = NmAccessPointProxyBlocking::builder(&conn)
                        .path(ap_path.as_ref())
                        .and_then(|b| b.cache_properties(CacheProperties::No).build())
                    else {
                        continue;
                    };
                    let Ok(bytes) = ap.ssid() else { continue };
                    if String::from_utf8_lossy(&bytes) != ssid {
                        continue;
                    }
                    let strength = ap.strength().unwrap_or(0);
                    let flags = ap.flags().unwrap_or(0);
                    let wpa_flags = ap.wpa_flags().unwrap_or(0);
                    let rsn_flags = ap.rsn_flags().unwrap_or(0);
                    let security = map_wifi_security(flags, wpa_flags, rsn_flags);
                    let sae_only = is_sae_only(wpa_flags, rsn_flags);
                    drop(ap);
                    if best_ap.as_ref().is_none_or(|(_, s, _, _)| strength > *s) {
                        best_ap = Some((ap_path, strength, security, sae_only));
                    }
                }

                let root_path = ObjectPath::try_from("/").map_err(|e| e.to_string())?;
                let specific_object: ObjectPath<'_> = best_ap
                    .as_ref()
                    .map(|(p, _, _, _)| p.as_ref())
                    .unwrap_or(root_path);
                let saved = find_saved_wifi_connections_blocking(&conn, &ssid)?;

                // If no password supplied, try saved profile first
                if password.is_none() {
                    if let Some(saved_path) = saved.first() {
                        nm.activate_connection(
                            &saved_path.as_ref(),
                            &dev_path.as_ref(),
                            &specific_object,
                        )
                        .map_err(|e| e.to_string())?;
                        return Ok(());
                    }
                    let sec = best_ap.as_ref().map(|(_, _, s, _)| *s);
                    if matches!(sec, Some(WifiSecurity::Enterprise)) {
                        return Err(
                            "Enterprise networks require configuration in NetworkManager"
                                .to_string(),
                        );
                    }
                    if matches!(
                        sec,
                        Some(WifiSecurity::Wpa | WifiSecurity::Wpa3 | WifiSecurity::Wep)
                    ) {
                        return Err("Password required for this network".to_string());
                    }
                }

                // If user provided a new password for an already-saved SSID, replace old profile(s)
                if password.is_some() {
                    for old_path in saved {
                        if let Ok(old_conn) = NmSettingsConnectionProxyBlocking::builder(&conn)
                            .path(old_path.as_ref())
                            .and_then(|b| b.cache_properties(CacheProperties::No).build())
                        {
                            let _ = old_conn.delete();
                        }
                    }
                }

                let mut conn_section: HashMap<&str, Value<'_>> = HashMap::new();
                conn_section.insert("type", Value::from("802-11-wireless"));
                conn_section.insert("id", Value::from(ssid.as_str()));

                let mut wifi_section: HashMap<&str, Value<'_>> = HashMap::new();
                wifi_section.insert("ssid", Value::from(ssid.as_bytes().to_vec()));
                wifi_section.insert("mode", Value::from("infrastructure"));

                let mut settings: HashMap<&str, HashMap<&str, Value<'_>>> = HashMap::new();
                settings.insert("connection", conn_section);
                settings.insert("802-11-wireless", wifi_section);

                if let Some(ref psk) = password {
                    let sae_only = best_ap.as_ref().is_some_and(|(_, _, _, sae)| *sae);
                    let mut sec_section: HashMap<&str, Value<'_>> = HashMap::new();
                    sec_section.insert("key-mgmt", Value::from(if sae_only { "sae" } else { "wpa-psk" }));
                    sec_section.insert("psk", Value::from(psk.0.as_str()));
                    settings.insert("802-11-wireless-security", sec_section);
                }

                nm.add_and_activate_connection(settings, &dev_path.as_ref(), &specific_object)
                    .map_err(|e| e.to_string())?;
                Ok(())
            })();
            match res {
                Ok(()) => reply_ok(&send, req_id),
                Err(err) => reply_err(&send, req_id, err),
            }
        });
    }

    pub fn disconnect(&self, req_id: u32, send: SendEvent) {
        thread::spawn(move || {
            let res = (|| -> Result<(), String> {
                let conn = zbus::blocking::Connection::system().map_err(|e| e.to_string())?;
                let (_nm, dev_path) = find_wifi_device_blocking(&conn)?;
                let dev = NmDeviceProxyBlocking::builder(&conn)
                    .path(dev_path.as_ref())
                    .map_err(|e| e.to_string())?
                    .cache_properties(CacheProperties::No)
                    .build()
                    .map_err(|e| e.to_string())?;
                dev.disconnect().map_err(|e| e.to_string())?;
                Ok(())
            })();
            match res {
                Ok(()) => reply_ok(&send, req_id),
                Err(err) => reply_err(&send, req_id, err),
            }
        });
    }

    pub fn forget(&self, req_id: u32, ssid: String, send: SendEvent) {
        thread::spawn(move || {
            let res = (|| -> Result<(), String> {
                let conn = zbus::blocking::Connection::system().map_err(|e| e.to_string())?;
                let saved = find_saved_wifi_connections_blocking(&conn, &ssid)?;
                if saved.is_empty() {
                    return Err(format!("No saved connection found for {ssid}"));
                }
                for path in saved {
                    let conn_proxy = NmSettingsConnectionProxyBlocking::builder(&conn)
                        .path(path.as_ref())
                        .map_err(|e| e.to_string())?
                        .cache_properties(CacheProperties::No)
                        .build()
                        .map_err(|e| e.to_string())?;
                    conn_proxy.delete().map_err(|e| e.to_string())?;
                }
                Ok(())
            })();
            match res {
                Ok(()) => reply_ok(&send, req_id),
                Err(err) => reply_err(&send, req_id, err),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_connectivity_values() {
        assert_eq!(map_connectivity(1), Connectivity::None);
        assert_eq!(map_connectivity(2), Connectivity::Portal);
        assert_eq!(map_connectivity(3), Connectivity::Limited);
        assert_eq!(map_connectivity(4), Connectivity::Full);
        assert_eq!(map_connectivity(99), Connectivity::Unknown);
    }

    #[test]
    fn maps_wifi_and_wired_links() {
        assert_eq!(
            map_link(
                Some("802-11-wireless"),
                Some("Home".into()),
                Some("HomeNet".into()),
                Some(75),
            ),
            NetworkLink::Wifi {
                name: "Home".into(),
                ssid: "HomeNet".into(),
                strength: 0.75,
            }
        );
        assert_eq!(
            map_link(Some("802-3-ethernet"), Some("eth0".into()), None, None),
            NetworkLink::Wired {
                name: "eth0".into(),
            }
        );
        assert_eq!(map_link(None, None, None, None), NetworkLink::None);
    }

    #[test]
    fn maps_wifi_security_flags() {
        assert_eq!(map_wifi_security(0, 0, 0), WifiSecurity::Open);
        assert_eq!(
            map_wifi_security(NM_AP_FLAGS_PRIVACY, 0, 0),
            WifiSecurity::Wep
        );
        assert_eq!(
            map_wifi_security(NM_AP_FLAGS_PRIVACY, NM_AP_SEC_KEY_MGMT_PSK, 0),
            WifiSecurity::Wpa
        );
        assert_eq!(
            map_wifi_security(
                NM_AP_FLAGS_PRIVACY,
                0,
                NM_AP_SEC_KEY_MGMT_PSK | NM_AP_SEC_KEY_MGMT_SAE
            ),
            WifiSecurity::Wpa3
        );
        assert_eq!(
            map_wifi_security(NM_AP_FLAGS_PRIVACY, 0, NM_AP_SEC_KEY_MGMT_802_1X),
            WifiSecurity::Enterprise
        );
        assert!(is_sae_only(0, NM_AP_SEC_KEY_MGMT_SAE));
        assert!(!is_sae_only(
            0,
            NM_AP_SEC_KEY_MGMT_PSK | NM_AP_SEC_KEY_MGMT_SAE
        ));
    }

    #[test]
    fn dedupes_and_sorts_wifi_networks() {
        let mut saved = HashMap::new();
        saved.insert(
            "Office".to_string(),
            vec!["/org/freedesktop/NetworkManager/Settings/2".to_string()],
        );
        saved.insert(
            "HomeNet".to_string(),
            vec!["/org/freedesktop/NetworkManager/Settings/1".to_string()],
        );

        let aps = vec![
            RawAccessPoint {
                path: "/ap/hidden".into(),
                ssid: "".into(),
                strength: 99,
                security: WifiSecurity::Open,
                active: false,
            },
            RawAccessPoint {
                path: "/ap/cafe".into(),
                ssid: "Cafe".into(),
                strength: 95,
                security: WifiSecurity::Open,
                active: false,
            },
            RawAccessPoint {
                path: "/ap/home-24".into(),
                ssid: "HomeNet".into(),
                strength: 62,
                security: WifiSecurity::Wpa,
                active: true,
            },
            RawAccessPoint {
                path: "/ap/home-5".into(),
                ssid: "HomeNet".into(),
                strength: 88,
                security: WifiSecurity::Wpa3,
                active: false,
            },
            RawAccessPoint {
                path: "/ap/office".into(),
                ssid: "Office".into(),
                strength: 50,
                security: WifiSecurity::Wpa,
                active: false,
            },
        ];

        let result = dedupe_and_sort_networks(aps, &saved);
        assert_eq!(result.len(), 3);
        // Connected first, keeping active AP path while taking best strength & security
        assert_eq!(result[0].ssid, "HomeNet");
        assert!(result[0].connected);
        assert!(result[0].known);
        assert_eq!(result[0].ap_path, "/ap/home-24");
        assert_eq!(result[0].strength, 88);
        assert_eq!(result[0].security, WifiSecurity::Wpa3);
        // Saved second even if weaker than unknown AP
        assert_eq!(result[1].ssid, "Office");
        assert!(!result[1].connected);
        assert!(result[1].known);
        // Unknown sorted by strength
        assert_eq!(result[2].ssid, "Cafe");
        assert!(!result[2].known);
        assert_eq!(result[2].security, WifiSecurity::Open);
    }

    #[test]
    fn normalizes_empty_and_root_dbus_paths() {
        assert_eq!(normalize_dbus_path(None), None);
        assert_eq!(normalize_dbus_path(Some(String::new())), None);
        assert_eq!(normalize_dbus_path(Some("/".into())), None);
        assert_eq!(
            normalize_dbus_path(Some(
                "/org/freedesktop/NetworkManager/ActiveConnection/3".into()
            )),
            Some("/org/freedesktop/NetworkManager/ActiveConnection/3".into())
        );
    }
}
