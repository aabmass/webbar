#!/usr/bin/env python3
"""Minimal org.freedesktop.NetworkManager D-Bus service on an isolated system bus."""

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

NM_BUS = "org.freedesktop.NetworkManager"
NM_PATH = "/org/freedesktop/NetworkManager"
NM_IFACE = "org.freedesktop.NetworkManager"
DEV_IFACE = "org.freedesktop.NetworkManager.Device"
WIFI_IFACE = "org.freedesktop.NetworkManager.Device.Wireless"
AP_IFACE = "org.freedesktop.NetworkManager.AccessPoint"
AC_IFACE = "org.freedesktop.NetworkManager.Connection.Active"
SETTINGS_PATH = "/org/freedesktop/NetworkManager/Settings"
SETTINGS_IFACE = "org.freedesktop.NetworkManager.Settings"
SETTINGS_CONN_IFACE = "org.freedesktop.NetworkManager.Settings.Connection"
PROPS_IFACE = "org.freedesktop.DBus.Properties"

NM_DEVICE_TYPE_WIFI = 2
NM_AP_FLAGS_PRIVACY = 0x0001
NM_AP_SEC_KEY_MGMT_PSK = 0x0100
NM_AP_SEC_KEY_MGMT_SAE = 0x0400

DBusGMainLoop(set_as_default=True)


def ssid_bytes(name):
    return dbus.Array([dbus.Byte(b) for b in name.encode("utf-8")], signature="y")


class MockAccessPoint(dbus.service.Object):
    def __init__(self, bus, path, ssid, strength, flags, wpa_flags, rsn_flags):
        super().__init__(bus, path)
        self.path = path
        self.ssid = ssid
        self.strength = strength
        self.flags = flags
        self.wpa_flags = wpa_flags
        self.rsn_flags = rsn_flags

    def props(self):
        return dbus.Dictionary(
            {
                "Ssid": ssid_bytes(self.ssid),
                "Strength": dbus.Byte(self.strength),
                "Flags": dbus.UInt32(self.flags),
                "WpaFlags": dbus.UInt32(self.wpa_flags),
                "RsnFlags": dbus.UInt32(self.rsn_flags),
            },
            signature="sv",
        )

    @dbus.service.method(PROPS_IFACE, in_signature="ss", out_signature="v")
    def Get(self, interface, prop):
        return self.props()[prop]

    @dbus.service.method(PROPS_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        return self.props()


class MockSettingsConnection(dbus.service.Object):
    def __init__(self, bus, path, ssid, manager):
        super().__init__(bus, path)
        self.path = path
        self.ssid = ssid
        self.manager = manager

    @dbus.service.method(SETTINGS_CONN_IFACE, in_signature="", out_signature="a{sa{sv}}")
    def GetSettings(self):
        return dbus.Dictionary(
            {
                "connection": dbus.Dictionary(
                    {
                        "id": dbus.String(self.ssid),
                        "type": dbus.String("802-11-wireless"),
                    },
                    signature="sv",
                ),
                "802-11-wireless": dbus.Dictionary(
                    {"ssid": ssid_bytes(self.ssid)},
                    signature="sv",
                ),
            },
            signature="sa{sv}",
        )

    @dbus.service.method(SETTINGS_CONN_IFACE, in_signature="", out_signature="")
    def Delete(self):
        self.manager.delete_saved_connection(self.path)


class MockSettings(dbus.service.Object):
    def __init__(self, bus, manager):
        super().__init__(bus, SETTINGS_PATH)
        self.manager = manager

    @dbus.service.method(SETTINGS_IFACE, in_signature="", out_signature="ao")
    def ListConnections(self):
        return dbus.Array(
            [dbus.ObjectPath(p) for p in self.manager.saved_connections.keys()],
            signature="o",
        )

    @dbus.service.signal(SETTINGS_IFACE, signature="o")
    def NewConnection(self, path):
        pass

    @dbus.service.signal(SETTINGS_IFACE, signature="o")
    def ConnectionRemoved(self, path):
        pass


class MockActiveConnection(dbus.service.Object):
    def __init__(self, bus, path, manager):
        super().__init__(bus, path)
        self.path = path
        self.manager = manager

    def props(self):
        ap = self.manager.active_ap
        return dbus.Dictionary(
            {
                "Type": dbus.String("802-11-wireless"),
                "Id": dbus.String(ap.ssid if ap else ""),
                "SpecificObject": dbus.ObjectPath(ap.path if ap else "/"),
            },
            signature="sv",
        )

    @dbus.service.method(PROPS_IFACE, in_signature="ss", out_signature="v")
    def Get(self, interface, prop):
        return self.props()[prop]

    @dbus.service.method(PROPS_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        return self.props()


class MockWifiDevice(dbus.service.Object):
    def __init__(self, bus, path, manager):
        super().__init__(bus, path)
        self.path = path
        self.manager = manager

    def dev_props(self):
        connected = self.manager.wireless_enabled and self.manager.active_ap is not None
        return dbus.Dictionary(
            {
                "DeviceType": dbus.UInt32(NM_DEVICE_TYPE_WIFI),
                "Interface": dbus.String("wlan0"),
                "State": dbus.UInt32(100 if connected else 30),
            },
            signature="sv",
        )

    def wifi_props(self):
        ap_path = (
            self.manager.active_ap.path
            if (self.manager.wireless_enabled and self.manager.active_ap is not None)
            else "/"
        )
        aps = (
            [dbus.ObjectPath(ap.path) for ap in self.manager.aps]
            if self.manager.wireless_enabled
            else []
        )
        return dbus.Dictionary(
            {
                "ActiveAccessPoint": dbus.ObjectPath(ap_path),
                "AccessPoints": dbus.Array(aps, signature="o"),
            },
            signature="sv",
        )

    @dbus.service.method(PROPS_IFACE, in_signature="ss", out_signature="v")
    def Get(self, interface, prop):
        if interface == WIFI_IFACE:
            return self.wifi_props()[prop]
        return self.dev_props()[prop]

    @dbus.service.method(PROPS_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        if interface == WIFI_IFACE:
            return self.wifi_props()
        return self.dev_props()

    @dbus.service.signal(PROPS_IFACE, signature="sa{sv}as")
    def PropertiesChanged(self, interface, changed, invalidated):
        pass

    @dbus.service.method(DEV_IFACE, in_signature="", out_signature="")
    def Disconnect(self):
        self.manager.disconnect_wifi()

    @dbus.service.method(WIFI_IFACE, in_signature="a{sv}", out_signature="")
    def RequestScan(self, options):
        self.PropertiesChanged(
            WIFI_IFACE,
            dbus.Dictionary(
                {"AccessPoints": self.wifi_props()["AccessPoints"]},
                signature="sv",
            ),
            dbus.Array([], signature="s"),
        )


class MockNetworkManager(dbus.service.Object):
    def __init__(self, bus):
        super().__init__(bus, NM_PATH)
        self.bus = bus
        self.wireless_enabled = True
        self.wireless_hw_enabled = True
        self.next_conn_id = 1
        self.saved_connections = {}

        self.aps = [
            MockAccessPoint(
                bus,
                "/org/freedesktop/NetworkManager/AccessPoint/1",
                "HomeNet",
                88,
                NM_AP_FLAGS_PRIVACY,
                0,
                NM_AP_SEC_KEY_MGMT_PSK | NM_AP_SEC_KEY_MGMT_SAE,
            ),
            MockAccessPoint(
                bus,
                "/org/freedesktop/NetworkManager/AccessPoint/2",
                "Office",
                72,
                NM_AP_FLAGS_PRIVACY,
                NM_AP_SEC_KEY_MGMT_PSK,
                0,
            ),
            MockAccessPoint(
                bus,
                "/org/freedesktop/NetworkManager/AccessPoint/3",
                "CoffeeShop",
                64,
                NM_AP_FLAGS_PRIVACY,
                NM_AP_SEC_KEY_MGMT_PSK,
                0,
            ),
            MockAccessPoint(
                bus,
                "/org/freedesktop/NetworkManager/AccessPoint/4",
                "GuestWiFi",
                48,
                0,
                0,
                0,
            ),
        ]
        self.active_ap = self.aps[0]
        self.device = MockWifiDevice(bus, "/org/freedesktop/NetworkManager/Devices/2", self)
        self.active_conn = MockActiveConnection(
            bus, "/org/freedesktop/NetworkManager/ActiveConnection/1", self
        )
        self.settings = MockSettings(bus, self)

        self.add_saved_connection("HomeNet", emit=False)
        self.add_saved_connection("Office", emit=False)

    def add_saved_connection(self, ssid, emit=True):
        for existing in self.saved_connections.values():
            if existing.ssid == ssid:
                return existing.path
        path = f"/org/freedesktop/NetworkManager/Settings/{self.next_conn_id}"
        self.next_conn_id += 1
        conn_obj = MockSettingsConnection(self.bus, path, ssid, self)
        self.saved_connections[path] = conn_obj
        if emit:
            self.settings.NewConnection(dbus.ObjectPath(path))
        return path

    def delete_saved_connection(self, path):
        conn_obj = self.saved_connections.pop(path, None)
        if conn_obj is None:
            return
        conn_obj.remove_from_connection()
        if self.active_ap is not None and self.active_ap.ssid == conn_obj.ssid:
            self.active_ap = None
        self.settings.ConnectionRemoved(dbus.ObjectPath(path))
        self.emit_manager_changed()

    def disconnect_wifi(self):
        self.active_ap = None
        self.emit_manager_changed()

    def props(self):
        connected = self.wireless_enabled and self.active_ap is not None
        return dbus.Dictionary(
            {
                "Connectivity": dbus.UInt32(4 if connected else 1),
                "PrimaryConnection": dbus.ObjectPath(
                    self.active_conn.path if connected else "/"
                ),
                "WirelessEnabled": dbus.Boolean(self.wireless_enabled),
                "WirelessHardwareEnabled": dbus.Boolean(self.wireless_hw_enabled),
                "Devices": dbus.Array([dbus.ObjectPath(self.device.path)], signature="o"),
            },
            signature="sv",
        )

    def emit_manager_changed(self):
        self.PropertiesChanged(NM_IFACE, self.props(), dbus.Array([], signature="s"))
        self.device.PropertiesChanged(
            WIFI_IFACE, self.device.wifi_props(), dbus.Array([], signature="s")
        )

    @dbus.service.signal(PROPS_IFACE, signature="sa{sv}as")
    def PropertiesChanged(self, interface, changed, invalidated):
        pass

    @dbus.service.method(PROPS_IFACE, in_signature="ss", out_signature="v")
    def Get(self, interface, prop):
        return self.props()[prop]

    @dbus.service.method(PROPS_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        return self.props()

    @dbus.service.method(PROPS_IFACE, in_signature="ssv", out_signature="")
    def Set(self, interface, prop, value):
        if interface == NM_IFACE and prop == "WirelessEnabled":
            self.wireless_enabled = bool(value)
            if not self.wireless_enabled:
                self.active_ap = None
            elif self.active_ap is None:
                self.active_ap = self.aps[0]
            self.emit_manager_changed()

    @dbus.service.method(NM_IFACE, in_signature="ooo", out_signature="o")
    def ActivateConnection(self, connection, device, specific_object):
        conn_obj = self.saved_connections.get(str(connection))
        target_ssid = conn_obj.ssid if conn_obj else None
        for ap in self.aps:
            if ap.path == str(specific_object) or (target_ssid and ap.ssid == target_ssid):
                self.active_ap = ap
                break
        self.emit_manager_changed()
        return dbus.ObjectPath(self.active_conn.path)

    @dbus.service.method(NM_IFACE, in_signature="a{sa{sv}}oo", out_signature="oo")
    def AddAndActivateConnection(self, settings, device, specific_object):
        wifi_sec = settings.get("802-11-wireless", {})
        raw_ssid = wifi_sec.get("ssid", [])
        ssid = bytes(int(b) for b in raw_ssid).decode("utf-8", errors="replace")
        conn_path = self.add_saved_connection(ssid, emit=True)
        for ap in self.aps:
            if ap.path == str(specific_object) or ap.ssid == ssid:
                self.active_ap = ap
                break
        self.emit_manager_changed()
        return dbus.ObjectPath(conn_path), dbus.ObjectPath(self.active_conn.path)


def main():
    bus = dbus.SystemBus(private=True)
    _manager = MockNetworkManager(bus)
    _bus_name = dbus.service.BusName(NM_BUS, bus)
    GLib.MainLoop().run()


if __name__ == "__main__":
    main()
