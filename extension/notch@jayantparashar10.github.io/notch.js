import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {EventEmitter} from 'resource:///org/gnome/shell/misc/signals.js';

const OPEN_DELAY_MS = 150;
const CLOSE_DELAY_MS = 300;
const ANIMATION_MS = 250;
const PALETTE_FADE_MS = 400;

// Emits 'open-changed' when it starts opening or closing.
export class Notch extends EventEmitter {
    constructor(service, widgets, settings) {
        super();
        this._service = service;
        this._isOpen = false;
        // Kept open while an agent waits for Allow or Deny.
        this._pinned = false;
        this._timeoutId = 0;
        this._clock = Main.panel.statusArea.dateMenu;

        this._panel = new St.Widget({
            style_class: 'notch-panel',
            layout_manager: new Clutter.BinLayout(),
            reactive: true,
            track_hover: true,
            visible: false,
        });
        this._background = this._newBackground(null);
        this._panel.add_child(this._background);
        this._content = new St.BoxLayout({
            style_class: 'notch-content',
            orientation: Clutter.Orientation.VERTICAL,
            x_expand: true,
            y_expand: true,
        });
        this._panel.add_child(this._content);
        this._widgets = widgets;
        this._order = Object.keys(widgets);
        for (const widget of Object.values(widgets))
            this._content.add_child(widget);
        this._notice = new St.Label({
            style_class: 'notch-notice',
            text: 'Notch was updated: log out and back in to finish.\nIf this stays, run notchctl update.',
        });
        this._settings = settings;
        this._compatible = true;
        this._showingSettings = false;
        this._gear = new St.Button({
            style_class: 'notch-settings-button',
            child: new St.Icon({icon_name: 'emblem-system-symbolic'}),
            x_expand: true,
            y_expand: true,
            x_align: Clutter.ActorAlign.END,
            y_align: Clutter.ActorAlign.START,
        });
        this._gear.connect('clicked', () => {
            this._showingSettings = !this._showingSettings;
            this._refresh();
        });
        this._panel.add_child(this._gear);
        // Below the top bar, so the panel slides out from behind it.
        Main.layoutManager.addChrome(this._panel);
        Main.layoutManager.uiGroup.set_child_below_sibling(this._panel, Main.layoutManager.panelBox);

        this._clock.connectObject('notify::hover', () => this._onHoverChanged(), this);
        this._panel.connectObject('notify::hover', () => this._onHoverChanged(), this);
        this._clock.menu.connectObject('open-state-changed', (menu, isOpen) => {
            if (isOpen)
                this._close();
        }, this);
        global.display.connectObject('in-fullscreen-changed', () => {
            if (Main.layoutManager.primaryMonitor.inFullscreen)
                this._close();
            else
                this._onHoverChanged();
        }, this);
        service.connectObject(
            'palette-changed', (s, palette) => this._setPalette(palette),
            'ui-changed', (s, ui) => this._setOrder(ui.widget_order),
            'compatible-changed', (s, compatible) => this._setCompatible(compatible),
            'agents-changed', (s, agents) => {
                this._pinned = (agents?.approvals.length ?? 0) > 0;
                this._onHoverChanged();
            },
            this);
    }

    get isOpen() {
        return this._isOpen;
    }

    // For layers drawn over the background and under the widgets.
    addOverlay(actor) {
        this._panel.insert_child_below(actor, this._content);
    }

    // Shows the named widgets in this order; the others are taken out of the panel.
    _setOrder(order) {
        this._order = order;
        this._refresh();
    }

    _setCompatible(compatible) {
        this._compatible = compatible;
        this._refresh();
    }

    // The panel shows one of: the "log out" notice, the settings, or the widgets.
    _refresh() {
        this._content.remove_all_children();
        this._gear.visible = this._compatible;
        if (!this._compatible) {
            this._content.add_child(this._notice);
        } else if (this._showingSettings) {
            this._content.add_child(this._settings);
        } else {
            for (const name of this._order) {
                if (this._widgets[name])
                    this._content.add_child(this._widgets[name]);
            }
        }
    }

    _newBackground(palette) {
        return new St.Widget({
            style_class: 'notch-background',
            style: palette ? `background-color: ${palette.background};` : null,
            x_expand: true,
            y_expand: true,
        });
    }

    // Fades the new background in over the old one.
    _setPalette(palette) {
        const old = this._background;
        this._background = this._newBackground(palette);
        this._background.opacity = 0;
        this._panel.insert_child_above(this._background, old);
        this._background.ease({
            opacity: 255,
            duration: PALETTE_FADE_MS,
            mode: Clutter.AnimationMode.EASE_OUT_QUAD,
            onComplete: () => old.destroy(),
        });
        this._content.style = palette ? `color: ${palette.text};` : null;
    }

    _onHoverChanged() {
        this._clearTimeout();
        const hovered = this._clock.hover || this._panel.hover || this._pinned;
        const wantOpen = hovered && !this._clock.menu.isOpen &&
            !Main.layoutManager.primaryMonitor.inFullscreen;
        if (wantOpen === this._isOpen)
            return;

        this._timeoutId = GLib.timeout_add(GLib.PRIORITY_DEFAULT,
            wantOpen ? OPEN_DELAY_MS : CLOSE_DELAY_MS, () => {
                this._timeoutId = 0;
                if (wantOpen)
                    this._open();
                else
                    this._close();
                return GLib.SOURCE_REMOVE;
            });
    }

    _open() {
        this._isOpen = true;
        this._service.setPanelOpen(true);

        const [clockX] = this._clock.get_transformed_position();
        const [, panelY] = Main.panel.get_transformed_position();
        this._panel.set_position(
            Math.round(clockX + (this._clock.width - this._panel.width) / 2),
            panelY + Main.panel.height);

        this._panel.remove_all_transitions();
        if (!this._panel.visible) {
            this._panel.translation_y = -this._panel.height;
            this._panel.show();
        }
        this._panel.ease({
            translation_y: 0,
            duration: ANIMATION_MS,
            mode: Clutter.AnimationMode.EASE_OUT_QUAD,
        });
        this.emit('open-changed');
    }

    _close() {
        this._clearTimeout();
        if (!this._isOpen)
            return;
        this._isOpen = false;
        this._service.setPanelOpen(false);

        this._panel.remove_all_transitions();
        this._panel.ease({
            translation_y: -this._panel.height,
            duration: ANIMATION_MS,
            mode: Clutter.AnimationMode.EASE_OUT_QUAD,
            onComplete: () => {
                this._panel.hide();
                // The next time the notch opens it shows the widgets again.
                if (this._showingSettings) {
                    this._showingSettings = false;
                    this._refresh();
                }
            },
        });
        this.emit('open-changed');
    }

    _clearTimeout() {
        if (this._timeoutId) {
            GLib.source_remove(this._timeoutId);
            this._timeoutId = 0;
        }
    }

    destroy() {
        this._clearTimeout();
        if (this._isOpen)
            this._service.setPanelOpen(false);
        this._clock.disconnectObject(this);
        this._clock.menu.disconnectObject(this);
        global.display.disconnectObject(this);
        this._service.disconnectObject(this);
        // Widgets left out of the order are not in the panel, so destroy each one.
        for (const widget of Object.values(this._widgets))
            widget.destroy();
        this._notice.destroy();
        this._settings.destroy();
        this._panel.destroy();
    }
}
