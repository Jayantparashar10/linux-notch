import Gio from 'gi://Gio';

import {EventEmitter} from 'resource:///org/gnome/shell/misc/signals.js';

const BUS_NAME = 'io.github.jayantparashar10.Notch';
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

// Emits 'ui-changed', 'media-changed', 'palette-changed', 'stats-changed', 'agents-changed'
// and 'docker-changed' with the parsed JSON. All but 'ui-changed' get null when notchd stops.
export class NotchService extends EventEmitter {
    constructor() {
        super();
        this._panelOpen = false;
        this._control = null;
        this._media = null;
        this._stats = null;
        this._agents = null;
        this._docker = null;
        this._cancellable = new Gio.Cancellable();

        const flags = Gio.DBusProxyFlags.DO_NOT_LOAD_PROPERTIES | Gio.DBusProxyFlags.DO_NOT_AUTO_START;
        const ControlProxy = Gio.DBusProxy.makeProxyWrapper(CONTROL_XML);
        const MediaProxy = Gio.DBusProxy.makeProxyWrapper(MEDIA_XML);
        const StatsProxy = Gio.DBusProxy.makeProxyWrapper(STATS_XML);
        const AgentsProxy = Gio.DBusProxy.makeProxyWrapper(AGENTS_XML);
        const DockerProxy = Gio.DBusProxy.makeProxyWrapper(DOCKER_XML);
        Promise.all([
            ControlProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
            MediaProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
            StatsProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
            AgentsProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
            DockerProxy.newAsync(Gio.DBus.session, BUS_NAME, OBJECT_PATH, this._cancellable, flags),
        ]).then(([control, media, stats, agents, docker]) => {
            this._control = control;
            this._media = media;
            this._stats = stats;
            this._agents = agents;
            this._docker = docker;
            this._configChangedId = control.connectSignal('ConfigChanged',
                (proxy, sender, [json]) => this.emit('ui-changed', JSON.parse(json)));
            this._mediaChangedId = media.connectSignal('MediaChanged',
                (proxy, sender, [json]) => this.emit('media-changed', JSON.parse(json)));
            this._paletteChangedId = media.connectSignal('PaletteChanged',
                (proxy, sender, [json]) => this.emit('palette-changed', JSON.parse(json)));
            this._statsUpdatedId = stats.connectSignal('StatsUpdated',
                (proxy, sender, [json]) => this.emit('stats-changed', JSON.parse(json)));
            this._agentsChangedId = agents.connectSignal('AgentsChanged',
                (proxy, sender, [json]) => this.emit('agents-changed', JSON.parse(json)));
            this._containersChangedId = docker.connectSignal('ContainersChanged',
                (proxy, sender, [json]) => this.emit('docker-changed', JSON.parse(json)));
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

    async _sync() {
        if (!this._control.g_name_owner) {
            this.emit('media-changed', null);
            this.emit('palette-changed', null);
            this.emit('stats-changed', null);
            this.emit('agents-changed', null);
            this.emit('docker-changed', null);
            return;
        }
        this.setPanelOpen(this._panelOpen);
        try {
            const [json] = await this._control.GetSnapshotAsync();
            const snapshot = JSON.parse(json);
            this.emit('ui-changed', snapshot.ui);
            this.emit('media-changed', snapshot.media);
            this.emit('palette-changed', snapshot.palette);
            this.emit('stats-changed', snapshot.stats);
            this.emit('agents-changed', snapshot.agents);
            this.emit('docker-changed', snapshot.docker);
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
        this._control = null;
        this._media = null;
        this._stats = null;
        this._agents = null;
        this._docker = null;
    }
}
