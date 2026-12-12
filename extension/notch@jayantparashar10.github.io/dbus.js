import Gio from 'gi://Gio';

import {EventEmitter} from 'resource:///org/gnome/shell/misc/signals.js';

const BUS_NAME = 'io.github.jayantparashar10.Notch';
// Must equal notch_core::CONTRACT in the notchd this extension was built with.
const CONTRACT = 2;
const OBJECT_PATH = '/io/github/jayantparashar10/Notch';

const CONTROL_XML = `
<node>
  <interface name="io.github.jayantparashar10.Notch.Control">
    <method name="SetPanelOpen">
      <arg type="b" name="open" direction="in"/>
    </method>
    <method name="GetSnapshot">
      <arg type="s" name="snapshot" direction="out"/>
    </method>
    <signal name="ConfigChanged">
      <arg type="s" name="json"/>
    </signal>
  </interface>
</node>`;

const MEDIA_XML = `
<node>
  <interface name="io.github.jayantparashar10.Notch.Media">
    <method name="PlayPause"/>
    <method name="Next"/>
    <method name="Previous"/>
    <signal name="MediaChanged">
      <arg type="s" name="json"/>
    </signal>
    <signal name="PaletteChanged">
      <arg type="s" name="json"/>
    </signal>
  </interface>
</node>`;

const STATS_XML = `
<node>
  <interface name="io.github.jayantparashar10.Notch.Stats">
    <signal name="StatsUpdated">
      <arg type="s" name="json"/>
    </signal>
  </interface>
</node>`;

const AGENTS_XML = `
<node>
  <interface name="io.github.jayantparashar10.Notch.Agents">
    <method name="Decide">
      <arg type="s" name="request_id" direction="in"/>
      <arg type="s" name="behavior" direction="in"/>
    </method>
    <signal name="AgentsChanged">
      <arg type="s" name="json"/>
    </signal>
  </interface>
</node>`;

const UPDATE_XML = `
<node>
  <interface name="io.github.jayantparashar10.Notch.Update">
    <method name="GetStatus">
      <arg type="s" name="json" direction="out"/>
    </method>
    <method name="SetAutomatic">
      <arg type="b" name="on" direction="in"/>
    </method>
    <method name="CheckNow"/>
    <method name="InstallNow"/>
    <signal name="UpdateChanged">
      <arg type="s" name="json"/>
    </signal>
  </interface>
</node>`;

const DOCKER_XML = `
<node>
  <interface name="io.github.jayantparashar10.Notch.Docker">
    <method name="Start">
      <arg type="s" name="id" direction="in"/>
    </method>
    <method name="Stop">
      <arg type="s" name="id" direction="in"/>
    </method>
    <method name="Restart">
      <arg type="s" name="id" direction="in"/>
    </method>
    <signal name="ContainersChanged">
      <arg type="s" name="json"/>
    </signal>
  </interface>
</node>`;

// Emits 'compatible-changed' (false while notchd and this extension disagree on the contract),
// 'update-changed', 'ui-changed', 'media-changed', 'palette-changed', 'stats-changed', 'agents-changed'
// and 'docker-changed' with the parsed JSON. All but 'ui-changed' get null when notchd stops.
export class NotchService extends EventEmitter {
    constructor() {
        super();
        this._panelOpen = false;
        this._compatible = true;
        this._control = null;
        this._media = null;
        this._stats = null;
        this._agents = null;
        this._docker = null;
        this._update = null;
        this._cancellable = new Gio.Cancellable();

        const flags = Gio.DBusProxyFlags.DO_NOT_LOAD_PROPERTIES | Gio.DBusProxyFlags.DO_NOT_AUTO_START;
        const ControlProxy = Gio.DBusProxy.makeProxyWrapper(CONTROL_XML);
        const MediaProxy = Gio.DBusProxy.makeProxyWrapper(MEDIA_XML);
        const StatsProxy = Gio.DBusProxy.makeProxyWrapper(STATS_XML);
        const AgentsProxy = Gio.DBusProxy.makeProxyWrapper(AGENTS_XML);
        const DockerProxy = Gio.DBusProxy.makeProxyWrapper(DOCKER_XML);
        const UpdateProxy = Gio.DBusProxy.makeProxyWrapper(UPDATE_XML);
        Promise.all([
            ControlProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
            MediaProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
            StatsProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
            AgentsProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
            DockerProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
            UpdateProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
        ]).then(([control, media, stats, agents, docker, update]) => {
            this._control = control;
            this._media = media;
            this._stats = stats;
            this._agents = agents;
            this._docker = docker;
            this._update = update;
            // Data from a notchd built for a different contract is not passed on.
            const relay = (proxy, signal, event) => proxy.connectSignal(signal, (p, sender, [json]) => {
                if (this._compatible)
                    this.emit(event, JSON.parse(json));
            });
            this._configChangedId = relay(control, 'ConfigChanged', 'ui-changed');
            this._mediaChangedId = relay(media, 'MediaChanged', 'media-changed');
            this._paletteChangedId = relay(media, 'PaletteChanged', 'palette-changed');
            this._statsUpdatedId = relay(stats, 'StatsUpdated', 'stats-changed');
            this._agentsChangedId = relay(agents, 'AgentsChanged', 'agents-changed');
            this._containersChangedId = relay(docker, 'ContainersChanged', 'docker-changed');
            this._updateChangedId = relay(update, 'UpdateChanged', 'update-changed');
            // notchd started or restarted: send it our state and read its state.
            control.connectObject('notify::g-name-owner', () => this._sync(), this);
            this._sync();
        }).catch(e => {
            if (!e.matches(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
                logError(e, 'notch: cannot create D-Bus proxies');
        });
    }

    setPanelOpen(open) {
        this._panelOpen = open;
        if (this._control?.g_name_owner)
            this._control.SetPanelOpenAsync(open).catch(() => {});
    }

    playPause() {
        this._media?.PlayPauseAsync().catch(() => {});
    }

    next() {
        this._media?.NextAsync().catch(() => {});
    }

    previous() {
        this._media?.PreviousAsync().catch(() => {});
    }

    // behavior is 'allow' or 'deny'. A request that already ended is gone from the next update.
    decide(requestId, behavior) {
        this._agents?.DecideAsync(requestId, behavior).catch(() => {});
    }

    // Docker reports failures (for example "no such container") in the next list.
    dockerStart(id) {
        this._docker?.StartAsync(id).catch(() => {});
    }

    dockerStop(id) {
        this._docker?.StopAsync(id).catch(() => {});
    }

    dockerRestart(id) {
        this._docker?.RestartAsync(id).catch(() => {});
    }

    // The App Update tab's status, or null when notchd cannot be asked.
    async getUpdateStatus() {
        if (!this._update?.g_name_owner || !this._compatible)
            return null;
        try {
            const [json] = await this._update.GetStatusAsync();
            return JSON.parse(json);
        } catch {
            return null;
        }
    }

    // These resolve when notchd has acted, and reject with notchd's message when it cannot.
    setAutomaticUpdates(on) {
        return this._callUpdate('SetAutomaticAsync', on);
    }

    checkForUpdates() {
        return this._callUpdate('CheckNowAsync');
    }

    installUpdate() {
        return this._callUpdate('InstallNowAsync');
    }

    async _callUpdate(method, ...args) {
        if (!this._update?.g_name_owner)
            throw new Error('The notch service is not running');
        try {
            await this._update[method](...args);
        } catch (e) {
            // Keep notchd's own message, without the D-Bus error name in front of it.
            Gio.DBusError.strip_remote_error(e);
            throw e;
        }
    }

    async _sync() {
        if (!this._control.g_name_owner) {
            this.emit('media-changed', null);
            this.emit('palette-changed', null);
            this.emit('stats-changed', null);
            this.emit('agents-changed', null);
            this.emit('docker-changed', null);
            this.emit('update-changed', null);
            return;
        }
        this.setPanelOpen(this._panelOpen);
        try {
            const [json] = await this._control.GetSnapshotAsync();
            const snapshot = JSON.parse(json);
            const compatible = snapshot.contract === CONTRACT;
            if (compatible !== this._compatible) {
                this._compatible = compatible;
                this.emit('compatible-changed', compatible);
            }
            if (!compatible)
                return;
            this.emit('ui-changed', snapshot.ui);
            this.emit('media-changed', snapshot.media);
            this.emit('palette-changed', snapshot.palette);
            this.emit('stats-changed', snapshot.stats);
            this.emit('agents-changed', snapshot.agents);
            this.emit('docker-changed', snapshot.docker);
            this.emit('update-changed', await this.getUpdateStatus());
        } catch {
            // notchd went away between the owner change and the call; the next owner change syncs.
        }
    }

    destroy() {
        this._cancellable.cancel();
        this._control?.disconnectObject(this);
        this._control?.disconnectSignal(this._configChangedId);
        this._media?.disconnectSignal(this._mediaChangedId);
        this._media?.disconnectSignal(this._paletteChangedId);
        this._stats?.disconnectSignal(this._statsUpdatedId);
        this._agents?.disconnectSignal(this._agentsChangedId);
        this._docker?.disconnectSignal(this._containersChangedId);
        this._update?.disconnectSignal(this._updateChangedId);
        this._control = null;
        this._media = null;
        this._stats = null;
        this._agents = null;
        this._docker = null;
        this._update = null;
    }
}
