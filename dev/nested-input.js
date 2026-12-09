// Drives the nested devkit shell through Mutter's RemoteDesktop API.
// Run after `. "$XDG_RUNTIME_DIR/notch-devkit.env"`. Refuses any other bus.
//   gjs -m dev/nested-input.js unsafe        turn on unsafe mode (enables org.gnome.Shell.Eval)
//   gjs -m dev/nested-input.js hovertest N   N hover open/close cycles over the clock
//   gjs -m dev/nested-input.js at X Y        move the pointer
//   gjs -m dev/nested-input.js click X Y     move the pointer and left-click
//   gjs -m dev/nested-input.js scroll X Y N  move the pointer and turn the wheel N steps (down)
// Keys are sent as evdev keycodes (US layout); keysyms are ignored by the nested shell.
// Clock position assumes the devkit's 1280x800 virtual monitor.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

const bus = Gio.DBus.session;
const addr = GLib.getenv('DBUS_SESSION_BUS_ADDRESS');
if (!addr || !addr.includes('/tmp/dbus-'))
    throw new Error(`refusing: not the nested bus (${addr})`);

function call(dest, path, iface, method, args = null, type = null) {
    return bus.call_sync(dest, path, iface, method, args, type ? new GLib.VariantType(type) : null,
        Gio.DBusCallFlags.NONE, -1, null);
}
const sleep = ms => new Promise(r => GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => { r(); return GLib.SOURCE_REMOVE; }));

const [session] = call('org.gnome.Mutter.RemoteDesktop', '/org/gnome/Mutter/RemoteDesktop',
    'org.gnome.Mutter.RemoteDesktop', 'CreateSession', null, '(o)').deepUnpack();
const S = (method, args = null) => call('org.gnome.Mutter.RemoteDesktop', session,
    'org.gnome.Mutter.RemoteDesktop.Session', method, args);
let stream = null;
if (['hovertest', 'at', 'click', 'scroll', 'pointer'].includes(ARGV[0])) {
    const sessionId = call('org.gnome.Mutter.RemoteDesktop', session, 'org.freedesktop.DBus.Properties', 'Get',
        new GLib.Variant('(ss)', ['org.gnome.Mutter.RemoteDesktop.Session', 'SessionId']), '(v)').deepUnpack()[0].deepUnpack();
    const [scSession] = call('org.gnome.Mutter.ScreenCast', '/org/gnome/Mutter/ScreenCast', 'org.gnome.Mutter.ScreenCast',
        'CreateSession', new GLib.Variant('(a{sv})', [{'remote-desktop-session-id': new GLib.Variant('s', sessionId)}]), '(o)').deepUnpack();
    [stream] = call('org.gnome.Mutter.ScreenCast', scSession, 'org.gnome.Mutter.ScreenCast.Session',
        'RecordMonitor', new GLib.Variant('(sa{sv})', ['Meta-0', {}]), '(o)').deepUnpack();
}
S('Start');
await sleep(500);

const KEYCODES = {
    q: 16, w: 17, e: 18, r: 19, t: 20, y: 21, u: 22, i: 23, o: 24, p: 25,
    a: 30, s: 31, d: 32, f: 33, g: 34, h: 35, j: 36, k: 37, l: 38,
    z: 44, x: 45, c: 46, v: 47, b: 48, n: 49, m: 50,
    ' ': 57, '.': 52, '=': 13, '-': 12, '1': 2,
};
const SHIFTED = {'_': 12, '+': 13};
async function code(kc, down) {
    S('NotifyKeyboardKeycode', new GLib.Variant('(ub)', [kc, down]));
}
async function tap(kc) {
    await code(kc, true);
    await code(kc, false);
    await sleep(30);
}
async function type(text) {
    for (const ch of text) {
        if (ch in SHIFTED) {
            await code(42, true);
            await tap(SHIFTED[ch]);
            await code(42, false);
        } else {
            await tap(KEYCODES[ch]);
        }
    }
}
function evalJs(code) {
    const [ok, out] = call('org.gnome.Shell', '/org/gnome/Shell', 'org.gnome.Shell', 'Eval',
        new GLib.Variant('(s)', [code]), '(bs)').deepUnpack();
    return ok ? out : null;
}
function panelOpen() {
    const [json] = call('io.github.jayantparashar10.Notch', '/io/github/jayantparashar10/Notch',
        'io.github.jayantparashar10.Notch.Control', 'GetSnapshot', null, '(s)').deepUnpack();
    return JSON.parse(json).panel_open;
}
async function moveTo(x, y) {
    S('NotifyPointerMotionAbsolute', new GLib.Variant('(sdd)', [stream, x, y]));
    await sleep(30);
}

const [cmd, arg] = ARGV;
try {
    if (cmd === 'unsafe') {
        await tap(1); // Escape, in case the overview is open
        await sleep(500);
        await code(56, true); // Alt
        await tap(60);        // F2
        await code(56, false);
        await sleep(800);
        await type('lg');
        await tap(28);        // Enter
        await sleep(1500);
        await type('global.context.unsafe_mode = true');
        await tap(28);
        await sleep(500);
        await tap(1);
        await sleep(300);
        print('eval now:', evalJs('1+1'));
    } else if (cmd === 'hovertest') {
        const n = Number(arg ?? 50);
        let pass = 0;
        for (let i = 1; i <= n; i++) {
            await moveTo(640, 600);           // away from clock and panel
            await sleep(700);
            const closedBefore = !panelOpen();
            await moveTo(640, 12);            // over the clock
            await sleep(450);
            const openOnClock = panelOpen();
            await moveTo(640, 100);           // down into the panel
            await sleep(600);
            const staysInPanel = panelOpen();
            await moveTo(640, 600);           // leave both
            await sleep(700);
            const closedAfter = !panelOpen() && evalJs('Main.layoutManager.uiGroup.get_children().find(a => a.style_class === "notch-panel").visible') === 'false';
            const ok = closedBefore && openOnClock && staysInPanel && closedAfter;
            if (ok) pass++;
            else print(`try ${i} FAIL closedBefore=${closedBefore} openOnClock=${openOnClock} staysInPanel=${staysInPanel} closedAfter=${closedAfter} pointer=${evalJs('global.get_pointer().slice(0,2)')}`);
        }
        print(`hover test: ${pass}/${n} passed`);
    } else if (cmd === 'at') {
        await moveTo(Number(arg), Number(ARGV[2]));
    } else if (cmd === 'click') {
        const BTN_LEFT = 0x110;
        await moveTo(Number(arg), Number(ARGV[2]));
        await sleep(100);
        S('NotifyPointerButton', new GLib.Variant('(ib)', [BTN_LEFT, true]));
        await sleep(50);
        S('NotifyPointerButton', new GLib.Variant('(ib)', [BTN_LEFT, false]));
        await sleep(100);
    } else if (cmd === 'scroll') {
        const VERTICAL = 0;
        await moveTo(Number(arg), Number(ARGV[2]));
        await sleep(100);
        // Mutter takes one wheel step per call.
        for (let i = 0; i < Number(ARGV[3]); i++) {
            S('NotifyPointerAxisDiscrete', new GLib.Variant('(ui)', [VERTICAL, 1]));
            await sleep(60);
        }
        await sleep(200);
    } else if (cmd === 'pointer') {
        await moveTo(Number(arg), 12);
        print('pointer', evalJs('global.get_pointer().slice(0,2)'));
    }
} finally {
    S('Stop');
}
