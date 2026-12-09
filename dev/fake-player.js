// A minimal MPRIS player for tests: gjs -m dev/fake-player.js TRACK...
// Each TRACK is "title|artist|artUrl" (artUrl may be empty). Next/Previous cycle through them.
// Prints every method call. Refuses to run on the real session bus.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

if (!GLib.getenv('DBUS_SESSION_BUS_ADDRESS')?.includes('/tmp/dbus-'))
    throw new Error('refusing: not the nested bus');

const XML = `
<node>
  <interface name="org.mpris.MediaPlayer2">
    <property name="Identity" type="s" access="read"/>
  </interface>
  <interface name="org.mpris.MediaPlayer2.Player">
    <method name="PlayPause"/>
    <method name="Next"/>
    <method name="Previous"/>
    <property name="PlaybackStatus" type="s" access="read"/>
    <property name="Metadata" type="a{sv}" access="read"/>
    <property name="Position" type="x" access="read"/>
  </interface>
</node>`;

const tracks = ARGV.map(arg => arg.split('|'));
let index = 0;
let playing = true;

function metadata() {
    const [title, artist, artUrl] = tracks[index];
    const md = {
        'xesam:title': new GLib.Variant('s', title),
        'xesam:artist': new GLib.Variant('as', [artist]),
        'mpris:length': new GLib.Variant('x', 180_000_000),
    };
    if (artUrl)
        md['mpris:artUrl'] = new GLib.Variant('s', artUrl);
    return new GLib.Variant('a{sv}', md);
}

const player = {
    get PlaybackStatus() {
        return playing ? 'Playing' : 'Paused';
    },
    get Metadata() {
        return metadata();
    },
    get Position() {
        return 1_000_000;
    },
    PlayPause() {
        print('call PlayPause');
        playing = !playing;
        changed({PlaybackStatus: new GLib.Variant('s', player.PlaybackStatus)});
    },
    Next() {
        print('call Next');
        index = (index + 1) % tracks.length;
        changed({Metadata: metadata()});
    },
    Previous() {
        print('call Previous');
        index = (index + tracks.length - 1) % tracks.length;
        changed({Metadata: metadata()});
    },
};

const info = Gio.DBusNodeInfo.new_for_xml(XML);
const root = Gio.DBusExportedObject.wrapJSObject(info.interfaces[0], {Identity: 'Fake Player'});
const exported = Gio.DBusExportedObject.wrapJSObject(info.interfaces[1], player);
root.export(Gio.DBus.session, '/org/mpris/MediaPlayer2');
exported.export(Gio.DBus.session, '/org/mpris/MediaPlayer2');

function changed(props) {
    Gio.DBus.session.emit_signal(null, '/org/mpris/MediaPlayer2', 'org.freedesktop.DBus.Properties',
        'PropertiesChanged', new GLib.Variant('(sa{sv}as)', ['org.mpris.MediaPlayer2.Player', props, []]));
}

Gio.bus_own_name(Gio.BusType.SESSION, 'org.mpris.MediaPlayer2.notchfake', Gio.BusNameOwnerFlags.NONE,
    null, () => print('ready'), null);
new GLib.MainLoop(null, false).run();
