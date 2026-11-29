//! NetworkManager state watcher & Wi-Fi controller via `zbus` on the system bus.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use async_io::Timer;
use futures_util::future::join_all;
use futures_util::stream::StreamExt;
use futures_util::FutureExt;
use serde::Serialize;
use zbus::proxy::CacheProperties;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

use crate::bridge::{reply_err, reply_ok, BridgeEvent, RedactedString, SendEvent};

const NM_BUS: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_IFACE: &str = "org.freedesktop.NetworkManager";
const NM_DEVICE_IFACE: &str = "org.freedesktop.NetworkManager.Device";
const NM_WIRELESS_IFACE: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const NM_AP_IFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";
const NM_ACTIVE_CONN_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const NM_SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";
const NM_SETTINGS_CONN_IFACE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const DBUS_BUS: &str = "org.freedesktop.DBus";
const DBUS_IFACE: &str = "org.freedesktop.DBus";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

const NM_DEVICE_TYPE_WIFI: u32 = 2;
const NM_AP_FLAGS_PRIVACY: u32 = 0x0001;
const NM_AP_SEC_KEY_MGMT_PSK: u32 = 0x0100;
const NM_AP_SEC_KEY_MGMT_802_1X: u32 = 0x0200;
const NM_AP_SEC_KEY_MGMT_SAE: u32 = 0x0400;

/// Device states in NetworkManager:
/// 30 = DISCONNECTED (managed & available), 40..=90 = PREPARE..SECONDARIES,
/// 100 = ACTIVATED.
const NM_DEVICE_STATE_DISCONNECTED: u32 = 30;
const NM_DEVICE_STATE_PREPARE: u32 = 40;
const NM_DEVICE_STATE_SECONDARIES: u32 = 90;
const NM_DEVICE_STATE_ACTIVATED: u32 = 100;

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager"
)]
trait NmManager {
    #[zbus(property)]
    fn set_wireless_enabled(&self, value: bool) -> zbus::Result<()>;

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
    fn disconnect(&self) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager.Device.Wireless",
    default_service = "org.freedesktop.NetworkManager"
)]
trait NmWireless {
    fn request_scan(&self, options: HashMap<&str, Value<'_>>) -> zbus::Result<()>;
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
    conn: Arc<Mutex<Option<Connection>>>,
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
                } else if !existing.connected && strength > existing.strength {
                    existing.ap_path = ap.path;
                }
                existing.strength = existing.strength.max(strength);
                existing.security = existing.security.max(ap.security);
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

async fn get_all_props(
    conn: &Connection,
    path: &str,
    iface: &str,
) -> Option<HashMap<String, OwnedValue>> {
    let reply = conn
        .call_method(Some(NM_BUS), path, Some(PROPS_IFACE), "GetAll", &(iface,))
        .await
        .ok()?;
    reply.body().deserialize::<HashMap<String, OwnedValue>>().ok()
}

fn prop_str(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    props.get(key).and_then(|v| match &**v {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    })
}

fn prop_bool(props: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    props.get(key).and_then(|v| match &**v {
        Value::Bool(b) => Some(*b),
        _ => None,
    })
}

fn prop_u32(props: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    props.get(key).and_then(|v| match &**v {
        Value::U32(n) => Some(*n),
        _ => None,
    })
}

fn prop_u8(props: &HashMap<String, OwnedValue>, key: &str) -> Option<u8> {
    props.get(key).and_then(|v| match &**v {
        Value::U8(n) => Some(*n),
        _ => None,
    })
}

fn prop_path(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    props.get(key).and_then(|v| match &**v {
        Value::ObjectPath(p) => Some(p.to_string()),
        _ => None,
    })
}

fn prop_paths(props: &HashMap<String, OwnedValue>, key: &str) -> Vec<String> {
    let Some(val) = props.get(key) else {
        return Vec::new();
    };
    let Value::Array(arr) = &**val else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| match item {
            Value::ObjectPath(p) => Some(p.to_string()),
            _ => None,
        })
        .collect()
}

fn prop_bytes(props: &HashMap<String, OwnedValue>, key: &str) -> Option<Vec<u8>> {
    props.get(key).and_then(|v| match &**v {
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr.iter() {
                if let Value::U8(b) = item {
                    out.push(*b);
                }
            }
            Some(out)
        }
        _ => None,
    })
}

fn extract_wifi_ssid_from_settings(
    settings: &HashMap<String, HashMap<String, OwnedValue>>,
) -> Option<String> {
    let conn_section = settings.get("connection")?;
    if prop_str(conn_section, "type").as_deref() != Some("802-11-wireless") {
        return None;
    }
    let wifi_section = settings.get("802-11-wireless")?;
    let bytes = prop_bytes(wifi_section, "ssid")?;
    let ssid = String::from_utf8_lossy(&bytes).into_owned();
    (!ssid.is_empty()).then_some(ssid)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TrackedPaths {
    primary_connection: Option<String>,
    active_ap: Option<String>,
    wifi_device: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignalAction {
    Ignore,
    Coalesce,
    Immediate,
}

fn classify_properties_changed(
    sig_path: Option<&str>,
    prop_iface: &str,
    changed_keys: &[&str],
    tracked: &TrackedPaths,
) -> SignalAction {
    match prop_iface {
        NM_IFACE => {
            if changed_keys.iter().any(|k| {
                matches!(
                    *k,
                    "Connectivity"
                        | "PrimaryConnection"
                        | "WirelessEnabled"
                        | "WirelessHardwareEnabled"
                        | "Devices"
                        | "ActiveConnections"
                )
            }) {
                SignalAction::Immediate
            } else {
                SignalAction::Ignore
            }
        }
        NM_ACTIVE_CONN_IFACE => {
            if tracked.primary_connection.as_deref() == sig_path
                && changed_keys
                    .iter()
                    .any(|k| matches!(*k, "Type" | "Id" | "SpecificObject" | "State"))
            {
                SignalAction::Immediate
            } else {
                SignalAction::Ignore
            }
        }
        NM_DEVICE_IFACE => {
            if tracked.wifi_device.as_deref() == sig_path
                && changed_keys.iter().any(|k| matches!(*k, "State" | "Interface"))
            {
                SignalAction::Immediate
            } else {
                SignalAction::Ignore
            }
        }
        NM_WIRELESS_IFACE => {
            if tracked.wifi_device.as_deref() != sig_path {
                return SignalAction::Ignore;
            }
            // Ignore periodic Bitrate ticks; refresh immediately on ActiveAccessPoint/LastScan
            if changed_keys
                .iter()
                .any(|k| matches!(*k, "ActiveAccessPoint" | "LastScan"))
            {
                SignalAction::Immediate
            } else if changed_keys.contains(&"AccessPoints") {
                SignalAction::Coalesce
            } else {
                SignalAction::Ignore
            }
        }
        NM_AP_IFACE => {
            // Ignore LastSeen timestamp ticks; coalesce Strength/Flags/Ssid updates
            if changed_keys
                .iter()
                .any(|k| matches!(*k, "Strength" | "Ssid" | "Flags" | "WpaFlags" | "RsnFlags"))
            {
                if tracked.active_ap.as_deref() == sig_path {
                    SignalAction::Immediate
                } else {
                    SignalAction::Coalesce
                }
            } else {
                SignalAction::Ignore
            }
        }
        _ => SignalAction::Ignore,
    }
}

fn is_saved_settings_signal(iface: Option<&str>, member: Option<&str>) -> bool {
    (matches!(iface, Some(NM_SETTINGS_IFACE))
        && matches!(member, Some("NewConnection" | "ConnectionRemoved")))
        || (matches!(iface, Some(NM_SETTINGS_CONN_IFACE)) && matches!(member, Some("Updated")))
}

fn classify_nm_signal(iface: Option<&str>, member: Option<&str>) -> SignalAction {
    if matches!(iface, Some(NM_WIRELESS_IFACE))
        && matches!(member, Some("AccessPointAdded" | "AccessPointRemoved"))
    {
        return SignalAction::Coalesce;
    }
    if is_saved_settings_signal(iface, member)
        || (matches!(iface, Some(NM_IFACE))
            && matches!(member, Some("DeviceAdded" | "DeviceRemoved")))
    {
        return SignalAction::Immediate;
    }
    SignalAction::Ignore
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
    let futs = paths.into_iter().map(|path| async move {
        let conn_proxy = NmSettingsConnectionProxy::builder(conn)
            .path(path.as_ref())
            .ok()?
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .ok()?;
        let settings = conn_proxy.get_settings().await.ok()?;
        let ssid = extract_wifi_ssid_from_settings(&settings)?;
        Some((ssid, path.to_string()))
    });
    for (ssid, path) in join_all(futs).await.into_iter().flatten() {
        saved.entry(ssid).or_default().push(path);
    }
    saved
}

fn wifi_device_priority(state: u32) -> u8 {
    if state == NM_DEVICE_STATE_ACTIVATED {
        3
    } else if (NM_DEVICE_STATE_PREPARE..=NM_DEVICE_STATE_SECONDARIES).contains(&state) {
        2
    } else if state >= NM_DEVICE_STATE_DISCONNECTED {
        1
    } else {
        0
    }
}

async fn select_wifi_device(conn: &Connection, device_paths: &[String]) -> Option<(String, u32, Option<String>)> {
    let futs = device_paths.iter().map(|path| async move {
        let props = get_all_props(conn, path, NM_DEVICE_IFACE).await?;
        if prop_u32(&props, "DeviceType") != Some(NM_DEVICE_TYPE_WIFI) {
            return None;
        }
        let state = prop_u32(&props, "State").unwrap_or(0);
        let iface = prop_str(&props, "Interface");
        Some((path.clone(), state, iface))
    });
    join_all(futs)
        .await
        .into_iter()
        .flatten()
        .max_by_key(|(_, state, _)| wifi_device_priority(*state))
}

async fn fetch_network_state(
    conn: &Connection,
    saved_connections: &HashMap<String, Vec<String>>,
) -> Option<(Connectivity, NetworkLink, WifiState, TrackedPaths)> {
    let nm_props = get_all_props(conn, NM_PATH, NM_IFACE).await?;
    let connectivity = map_connectivity(prop_u32(&nm_props, "Connectivity").unwrap_or(0));
    let primary_connection = normalize_dbus_path(prop_path(&nm_props, "PrimaryConnection"));
    let wireless_enabled = prop_bool(&nm_props, "WirelessEnabled").unwrap_or(false);
    let wireless_hw_enabled = prop_bool(&nm_props, "WirelessHardwareEnabled").unwrap_or(true);
    let device_paths = prop_paths(&nm_props, "Devices");

    let mut active_ap: Option<String> = None;
    let link = if let Some(ref primary) = primary_connection {
        if let Some(ac_props) = get_all_props(conn, primary, NM_ACTIVE_CONN_IFACE).await {
            let conn_type = prop_str(&ac_props, "Type");
            let conn_name = prop_str(&ac_props, "Id");
            let (ssid, strength) = if conn_type.as_deref() == Some("802-11-wireless") {
                let ap_path = normalize_dbus_path(prop_path(&ac_props, "SpecificObject"));
                active_ap = ap_path.clone();
                if let Some(ref ap) = ap_path {
                    if let Some(ap_props) = get_all_props(conn, ap, NM_AP_IFACE).await {
                        let ssid = prop_bytes(&ap_props, "Ssid")
                            .map(|b| String::from_utf8_lossy(&b).into_owned());
                        let strength = prop_u8(&ap_props, "Strength");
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

    if let Some((dev_path, dev_state, iface)) = select_wifi_device(conn, &device_paths).await {
        wifi.available = true;
        wifi.connecting =
            (NM_DEVICE_STATE_PREPARE..=NM_DEVICE_STATE_SECONDARIES).contains(&dev_state);
        wifi.device_path = Some(dev_path.clone());
        wifi.interface = iface;
        wifi_device_path = Some(dev_path.clone());

        if wireless_enabled && wireless_hw_enabled {
            if let Some(w_props) = get_all_props(conn, &dev_path, NM_WIRELESS_IFACE).await {
                let dev_active_ap = normalize_dbus_path(prop_path(&w_props, "ActiveAccessPoint"));
                if active_ap.is_none() {
                    active_ap = dev_active_ap.clone();
                }
                let is_activated = dev_state == NM_DEVICE_STATE_ACTIVATED;
                let active_ap_ref = if is_activated {
                    dev_active_ap.as_deref()
                } else {
                    None
                };
                let ap_paths = prop_paths(&w_props, "AccessPoints");
                let ap_futs = ap_paths.into_iter().map(|ap_path| async move {
                    let props = get_all_props(conn, &ap_path, NM_AP_IFACE).await?;
                    let ssid_bytes = prop_bytes(&props, "Ssid")?;
                    let ssid = String::from_utf8_lossy(&ssid_bytes).into_owned();
                    let strength = prop_u8(&props, "Strength").unwrap_or(0);
                    let flags = prop_u32(&props, "Flags").unwrap_or(0);
                    let wpa_flags = prop_u32(&props, "WpaFlags").unwrap_or(0);
                    let rsn_flags = prop_u32(&props, "RsnFlags").unwrap_or(0);
                    let active = active_ap_ref == Some(ap_path.as_str());
                    Some(RawAccessPoint {
                        path: ap_path,
                        ssid,
                        strength,
                        security: map_wifi_security(flags, wpa_flags, rsn_flags),
                        active,
                    })
                });
                let raw_aps: Vec<RawAccessPoint> = join_all(ap_futs)
                    .await
                    .into_iter()
                    .flatten()
                    .collect();
                wifi.networks = dedupe_and_sort_networks(raw_aps, saved_connections);
            }
        }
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
    let shared_conn = Arc::new(Mutex::new(None::<Connection>));
    let controller = NetworkController {
        conn: Arc::clone(&shared_conn),
    };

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
            *shared_conn.lock().unwrap() = Some(conn.clone());

            let nm_rule = MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(NM_BUS)
                .map(|b| b.build())
                .ok();
            let owner_rule = MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(DBUS_BUS)
                .and_then(|b| b.interface(DBUS_IFACE))
                .and_then(|b| b.member("NameOwnerChanged"))
                .and_then(|b| b.arg(0, NM_BUS))
                .map(|b| b.build())
                .ok();

            let mut nm_stream = match nm_rule {
                Some(r) => MessageStream::for_match_rule(r, &conn, Some(512)).await.ok(),
                None => None,
            };
            let mut owner_stream = match owner_rule {
                Some(r) => MessageStream::for_match_rule(r, &conn, Some(16)).await.ok(),
                None => None,
            };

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

            let mut pending_timer: Option<Timer> = None;
            let mut refresh_saved = false;

            loop {
                let should_refresh = futures_util::select! {
                    msg = async {
                        match owner_stream.as_mut() {
                            Some(s) => s.next().await,
                            None => futures_util::future::pending().await,
                        }
                    }.fuse() => {
                        match msg {
                            Some(Ok(msg)) => {
                                if let Ok((_name, _old, new_owner)) =
                                    msg.body().deserialize::<(String, String, String)>()
                                {
                                    pending_timer = None;
                                    if new_owner.is_empty() {
                                        saved_connections.clear();
                                        tracked = TrackedPaths::default();
                                        emit(
                                            false,
                                            Connectivity::Unknown,
                                            NetworkLink::None,
                                            WifiState::default(),
                                        );
                                        false
                                    } else {
                                        refresh_saved = true;
                                        true
                                    }
                                } else {
                                    false
                                }
                            }
                            Some(Err(err)) => {
                                eprintln!("webbar: network NameOwnerChanged stream error: {err}");
                                false
                            }
                            None => break,
                        }
                    }
                    msg = async {
                        match nm_stream.as_mut() {
                            Some(s) => s.next().await,
                            None => futures_util::future::pending().await,
                        }
                    }.fuse() => {
                        match msg {
                            Some(Ok(msg)) => {
                                let header = msg.header();
                                let iface = header.interface().map(|i| i.as_str());
                                let member = header.member().map(|m| m.as_str());
                                let sig_path = header.path().map(|p| p.as_str());

                                if is_saved_settings_signal(iface, member) {
                                    refresh_saved = true;
                                }

                                let action = if matches!(iface, Some(PROPS_IFACE))
                                    && matches!(member, Some("PropertiesChanged"))
                                {
                                    if let Ok((prop_iface, changed, invalidated)) = msg
                                        .body()
                                        .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                                    {
                                        let keys: Vec<&str> = changed
                                            .keys()
                                            .chain(invalidated.iter())
                                            .map(String::as_str)
                                            .collect();
                                        classify_properties_changed(sig_path, &prop_iface, &keys, &tracked)
                                    } else {
                                        SignalAction::Ignore
                                    }
                                } else {
                                    classify_nm_signal(iface, member)
                                };

                                match action {
                                    SignalAction::Immediate => {
                                        pending_timer = None;
                                        true
                                    }
                                    SignalAction::Coalesce => {
                                        if pending_timer.is_none() {
                                            pending_timer = Some(Timer::after(Duration::from_millis(250)));
                                        }
                                        false
                                    }
                                    SignalAction::Ignore => false,
                                }
                            }
                            Some(Err(err)) => {
                                eprintln!("webbar: network D-Bus stream error: {err}");
                                false
                            }
                            None => break,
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
                    } else {
                        tracked = TrackedPaths::default();
                        emit(
                            false,
                            Connectivity::Unknown,
                            NetworkLink::None,
                            WifiState::default(),
                        );
                    }
                }
            }
        });
    });

    controller
}

async fn get_connection(shared: &Arc<Mutex<Option<Connection>>>) -> Result<Connection, String> {
    if let Some(conn) = shared.lock().unwrap().clone() {
        return Ok(conn);
    }
    let conn = Connection::system().await.map_err(|e| e.to_string())?;
    *shared.lock().unwrap() = Some(conn.clone());
    Ok(conn)
}

async fn find_wifi_device_path(conn: &Connection) -> Result<OwnedObjectPath, String> {
    let nm_props = get_all_props(conn, NM_PATH, NM_IFACE)
        .await
        .ok_or_else(|| "NetworkManager unavailable".to_string())?;
    let device_paths = prop_paths(&nm_props, "Devices");
    let (dev_path, _, _) = select_wifi_device(conn, &device_paths)
        .await
        .ok_or_else(|| "No Wi-Fi adapter available".to_string())?;
    OwnedObjectPath::try_from(dev_path).map_err(|e| e.to_string())
}

impl NetworkController {
    fn run_rpc<F, Fut>(&self, req_id: u32, send: SendEvent, op: F)
    where
        F: FnOnce(Connection) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        let shared = Arc::clone(&self.conn);
        thread::spawn(move || {
            let res = async_io::block_on(async move {
                let conn = get_connection(&shared).await?;
                op(conn).await
            });
            match res {
                Ok(()) => reply_ok(&send, req_id),
                Err(err) => reply_err(&send, req_id, err),
            }
        });
    }

    pub fn set_wifi_enabled(&self, req_id: u32, enabled: bool, send: SendEvent) {
        self.run_rpc(req_id, send, move |conn| async move {
            let nm = NmManagerProxy::builder(&conn)
                .cache_properties(CacheProperties::No)
                .build()
                .await
                .map_err(|e| e.to_string())?;
            nm.set_wireless_enabled(enabled)
                .await
                .map_err(|e| e.to_string())
        });
    }

    pub fn scan(&self, req_id: u32, send: SendEvent) {
        self.run_rpc(req_id, send, move |conn| async move {
            let dev_path = find_wifi_device_path(&conn).await?;
            let wireless = NmWirelessProxy::builder(&conn)
                .path(dev_path.as_ref())
                .map_err(|e| e.to_string())?
                .cache_properties(CacheProperties::No)
                .build()
                .await
                .map_err(|e| e.to_string())?;
            match wireless.request_scan(HashMap::new()).await {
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
        });
    }

    pub fn connect(
        &self,
        req_id: u32,
        ssid: String,
        password: Option<RedactedString>,
        send: SendEvent,
    ) {
        self.run_rpc(req_id, send, move |conn| async move {
            if ssid.is_empty() {
                return Err("SSID must not be empty".to_string());
            }
            let dev_path = find_wifi_device_path(&conn).await?;
            let nm = NmManagerProxy::builder(&conn)
                .cache_properties(CacheProperties::No)
                .build()
                .await
                .map_err(|e| e.to_string())?;

            // Find strongest matching AP for this SSID via concurrent GetAll
            let mut best_ap: Option<(OwnedObjectPath, u8, WifiSecurity, bool)> = None;
            if let Some(w_props) = get_all_props(&conn, dev_path.as_str(), NM_WIRELESS_IFACE).await
            {
                let ap_paths = prop_paths(&w_props, "AccessPoints");
                let target = ssid.as_str();
                let ap_futs = ap_paths.into_iter().map(|ap_path| {
                    let conn = &conn;
                    async move {
                        let props = get_all_props(conn, &ap_path, NM_AP_IFACE).await?;
                        let bytes = prop_bytes(&props, "Ssid")?;
                        if String::from_utf8_lossy(&bytes) != target {
                            return None;
                        }
                        let strength = prop_u8(&props, "Strength").unwrap_or(0);
                        let flags = prop_u32(&props, "Flags").unwrap_or(0);
                        let wpa_flags = prop_u32(&props, "WpaFlags").unwrap_or(0);
                        let rsn_flags = prop_u32(&props, "RsnFlags").unwrap_or(0);
                        let obj_path = OwnedObjectPath::try_from(ap_path).ok()?;
                        Some((
                            obj_path,
                            strength,
                            map_wifi_security(flags, wpa_flags, rsn_flags),
                            is_sae_only(wpa_flags, rsn_flags),
                        ))
                    }
                });
                for entry in join_all(ap_futs).await.into_iter().flatten() {
                    if best_ap.as_ref().is_none_or(|(_, s, _, _)| entry.1 > *s) {
                        best_ap = Some(entry);
                    }
                }
            }

            let root_path = ObjectPath::try_from("/").map_err(|e| e.to_string())?;
            let specific_object: ObjectPath<'_> = best_ap
                .as_ref()
                .map(|(p, _, _, _)| p.as_ref())
                .unwrap_or(root_path);
            let saved_map = fetch_saved_wifi_connections(&conn).await;
            let saved = saved_map.get(&ssid).cloned().unwrap_or_default();

            // If no password supplied, try saved profile first
            if password.is_none() {
                if let Some(saved_path) = saved.first() {
                    let saved_obj =
                        ObjectPath::try_from(saved_path.as_str()).map_err(|e| e.to_string())?;
                    nm.activate_connection(&saved_obj, &dev_path.as_ref(), &specific_object)
                        .await
                        .map_err(|e| e.to_string())?;
                    return Ok(());
                }
                let Some((_, _, sec, _)) = best_ap else {
                    return Err(format!("Network '{ssid}' is no longer in range"));
                };
                if matches!(sec, WifiSecurity::Enterprise) {
                    return Err(
                        "Enterprise networks require configuration in NetworkManager".to_string(),
                    );
                }
                if matches!(sec, WifiSecurity::Wpa | WifiSecurity::Wpa3 | WifiSecurity::Wep) {
                    return Err("Password required for this network".to_string());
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
                sec_section.insert(
                    "key-mgmt",
                    Value::from(if sae_only { "sae" } else { "wpa-psk" }),
                );
                sec_section.insert("psk", Value::from(psk.0.as_str()));
                settings.insert("802-11-wireless-security", sec_section);
            }

            // Create and activate the new profile first so a rejected password never
            // destroys an existing working profile; clean up older duplicates after.
            let (new_conn_path, _) = nm
                .add_and_activate_connection(settings, &dev_path.as_ref(), &specific_object)
                .await
                .map_err(|e| e.to_string())?;

            if password.is_some() {
                for old_path in saved {
                    if old_path == new_conn_path.as_str() {
                        continue;
                    }
                    if let Ok(old_conn) = NmSettingsConnectionProxy::builder(&conn)
                        .path(old_path.as_str())
                        .map(|b| b.cache_properties(CacheProperties::No))
                    {
                        if let Ok(proxy) = old_conn.build().await {
                            let _ = proxy.delete().await;
                        }
                    }
                }
            }

            Ok(())
        });
    }

    pub fn disconnect(&self, req_id: u32, send: SendEvent) {
        self.run_rpc(req_id, send, move |conn| async move {
            let dev_path = find_wifi_device_path(&conn).await?;
            let dev = NmDeviceProxy::builder(&conn)
                .path(dev_path.as_ref())
                .map_err(|e| e.to_string())?
                .cache_properties(CacheProperties::No)
                .build()
                .await
                .map_err(|e| e.to_string())?;
            dev.disconnect().await.map_err(|e| e.to_string())
        });
    }

    pub fn forget(&self, req_id: u32, ssid: String, send: SendEvent) {
        self.run_rpc(req_id, send, move |conn| async move {
            let saved_map = fetch_saved_wifi_connections(&conn).await;
            let saved = saved_map.get(&ssid).cloned().unwrap_or_default();
            if saved.is_empty() {
                return Err(format!("No saved connection found for {ssid}"));
            }
            for path in saved {
                let conn_proxy = NmSettingsConnectionProxy::builder(&conn)
                    .path(path.as_str())
                    .map_err(|e| e.to_string())?
                    .cache_properties(CacheProperties::No)
                    .build()
                    .await
                    .map_err(|e| e.to_string())?;
                conn_proxy.delete().await.map_err(|e| e.to_string())?;
            }
            Ok(())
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
    fn dedupes_and_sorts_wifi_networks_order_independently() {
        let mut saved = HashMap::new();
        saved.insert(
            "Office".to_string(),
            vec!["/org/freedesktop/NetworkManager/Settings/2".to_string()],
        );
        saved.insert(
            "HomeNet".to_string(),
            vec!["/org/freedesktop/NetworkManager/Settings/1".to_string()],
        );

        let home_24 = RawAccessPoint {
            path: "/ap/home-24".into(),
            ssid: "HomeNet".into(),
            strength: 62,
            security: WifiSecurity::Wpa,
            active: true,
        };
        let home_5 = RawAccessPoint {
            path: "/ap/home-5".into(),
            ssid: "HomeNet".into(),
            strength: 88,
            security: WifiSecurity::Wpa3,
            active: false,
        };

        let forward = dedupe_and_sort_networks(
            vec![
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
                home_24.clone(),
                home_5.clone(),
                RawAccessPoint {
                    path: "/ap/office".into(),
                    ssid: "Office".into(),
                    strength: 50,
                    security: WifiSecurity::Wpa,
                    active: false,
                },
            ],
            &saved,
        );
        let reversed = dedupe_and_sort_networks(vec![home_5, home_24], &saved);

        assert_eq!(forward.len(), 3);
        assert_eq!(forward[0].ssid, "HomeNet");
        assert!(forward[0].connected);
        assert!(forward[0].known);
        assert_eq!(forward[0].ap_path, "/ap/home-24");
        assert_eq!(forward[0].strength, 88);
        assert_eq!(forward[0].security, WifiSecurity::Wpa3);
        assert_eq!(reversed[0], forward[0]);

        assert_eq!(forward[1].ssid, "Office");
        assert!(!forward[1].connected);
        assert!(forward[1].known);
        assert_eq!(forward[2].ssid, "Cafe");
        assert!(!forward[2].known);
        assert_eq!(forward[2].security, WifiSecurity::Open);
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

    #[test]
    fn filters_noisy_nm_properties_and_coalesces_ap_bursts() {
        let tracked = TrackedPaths {
            primary_connection: Some("/org/freedesktop/NetworkManager/ActiveConnection/1".into()),
            active_ap: Some("/org/freedesktop/NetworkManager/AccessPoint/1".into()),
            wifi_device: Some("/org/freedesktop/NetworkManager/Devices/2".into()),
        };

        assert_eq!(
            classify_nm_signal(Some(NM_WIRELESS_IFACE), Some("AccessPointAdded")),
            SignalAction::Coalesce
        );

        // Bitrate ticks on Wi-Fi device and LastSeen ticks on APs are ignored
        assert_eq!(
            classify_properties_changed(
                Some("/org/freedesktop/NetworkManager/Devices/2"),
                NM_WIRELESS_IFACE,
                &["Bitrate"],
                &tracked,
            ),
            SignalAction::Ignore
        );
        assert_eq!(
            classify_properties_changed(
                Some("/org/freedesktop/NetworkManager/AccessPoint/99"),
                NM_AP_IFACE,
                &["LastSeen"],
                &tracked,
            ),
            SignalAction::Ignore
        );

        // LastScan on Wi-Fi device refreshes immediately; neighbor AP strength coalesces
        assert_eq!(
            classify_properties_changed(
                Some("/org/freedesktop/NetworkManager/Devices/2"),
                NM_WIRELESS_IFACE,
                &["LastScan"],
                &tracked,
            ),
            SignalAction::Immediate
        );
        assert_eq!(
            classify_properties_changed(
                Some("/org/freedesktop/NetworkManager/AccessPoint/99"),
                NM_AP_IFACE,
                &["Strength"],
                &tracked,
            ),
            SignalAction::Coalesce
        );
    }
}
