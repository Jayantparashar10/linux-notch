import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import St from 'gi://St';

const BAR_COUNT = 5;
const BAR_STEP_MS = 200;
const BAR_MIN_HEIGHT = 3;
const BAR_MAX_HEIGHT = 18;

export const MediaWidget = GObject.registerClass(
class MediaWidget extends St.BoxLayout {
    constructor(service) {
        super({style_class: 'notch-media', visible: false});

        this._placeholder = new St.Icon({icon_name: 'audio-x-generic-symbolic'});
        this._art = new St.Bin({style_class: 'notch-media-art', child: this._placeholder});
        this.add_child(this._art);

        const info = new St.BoxLayout({
            orientation: Clutter.Orientation.VERTICAL,
            style_class: 'notch-media-info',
            x_expand: true,
        });
        this.add_child(info);

        this._title = new St.Label({style_class: 'notch-media-title'});
        this._artist = new St.Label({style_class: 'notch-media-artist', opacity: 180});
        info.add_child(this._title);
        info.add_child(this._artist);

        // The fill spans the track and is scaled to the played share, so it is right
        // whatever the track's width is at the moment the position arrives.
        this._track = new St.Widget({
            style_class: 'notch-media-track',
            layout_manager: new Clutter.BinLayout(),
            x_expand: true,
        });
        this._fill = new St.Widget({style_class: 'notch-media-fill', x_expand: true, scale_x: 0});
        this._fill.set_pivot_point(0, 0.5);
        this._track.add_child(this._fill);
        info.add_child(this._track);

        const controls = new St.BoxLayout({style_class: 'notch-media-controls'});
        info.add_child(controls);
        controls.add_child(this._button('media-skip-backward-symbolic', () => service.previous()));
        this._playPause = this._button('media-playback-start-symbolic', () => service.playPause());
        controls.add_child(this._playPause);
        controls.add_child(this._button('media-skip-forward-symbolic', () => service.next()));

        this._bars = new St.BoxLayout({
            style_class: 'notch-media-bars',
            x_expand: true,
            x_align: Clutter.ActorAlign.END,
            y_align: Clutter.ActorAlign.CENTER,
        });
        for (let i = 0; i < BAR_COUNT; i++) {
            this._bars.add_child(new St.Widget({
                style_class: 'notch-media-bar',
                y_align: Clutter.ActorAlign.END,
                height: BAR_MIN_HEIGHT,
            }));
        }
        controls.add_child(this._bars);
        this._playing = false;
        this._barsId = 0;

        this.connectObject('notify::mapped', () => this._syncBars(), this);
        this.connect('destroy', () => this._stopBars());
        service.connectObject(
            'media-changed', (s, media) => this._update(media),
            'palette-changed', (s, palette) => this._setAccent(palette?.accent),
            this);
    }

    _button(iconName, onClicked) {
        const button = new St.Button({
            style_class: 'notch-media-button',
            child: new St.Icon({icon_name: iconName}),
        });
        button.connect('clicked', onClicked);
        return button;
    }

    _update(media) {
        this.visible = media !== null;
        if (!media) {
            this._playing = false;
            this._syncBars();
            return;
        }

        this._title.text = media.title;
        this._artist.text = media.artist;
        this._playPause.child.icon_name = media.playing
            ? 'media-playback-pause-symbolic'
            : 'media-playback-start-symbolic';
        this._playing = media.playing;
        this._syncBars();

        this._placeholder.visible = !media.art_path;
        this._art.style = media.art_path
            ? `background-image: url("file://${media.art_path}");`
            : null;

        this._fill.scale_x = media.length_us > 0
            ? Math.min(media.position_us / media.length_us, 1)
            : 0;
    }

    _setAccent(accent) {
        const style = accent ? `background-color: ${accent};` : null;
        this._fill.style = style;
        for (const bar of this._bars.get_children())
            bar.style = style;
    }

    // The bars are simulated: they move while something plays and the notch is showing.
    _syncBars() {
        const animate = this._playing && this.mapped;
        if (animate && !this._barsId) {
            this._stepBars();
            this._barsId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, BAR_STEP_MS, () => {
                this._stepBars();
                return GLib.SOURCE_CONTINUE;
            });
        } else if (!animate && this._barsId) {
            this._stopBars();
            for (const bar of this._bars.get_children())
                bar.ease({height: BAR_MIN_HEIGHT, duration: BAR_STEP_MS});
        }
    }

    _stepBars() {
        for (const bar of this._bars.get_children()) {
            bar.ease({
                height: BAR_MIN_HEIGHT + Math.random() * (BAR_MAX_HEIGHT - BAR_MIN_HEIGHT),
                duration: BAR_STEP_MS,
                mode: Clutter.AnimationMode.EASE_OUT_QUAD,
            });
        }
    }

    _stopBars() {
        if (this._barsId) {
            GLib.source_remove(this._barsId);
            this._barsId = 0;
        }
    }
});
