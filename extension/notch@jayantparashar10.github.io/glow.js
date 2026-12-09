import Clutter from 'gi://Clutter';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const FLASH_MS = 1200;
const PULSE_MIN_OPACITY = 70;

// Draws the glow notchd sends: a line at the top centre while the notch is closed,
// its border while it is open. Over fullscreen windows only an urgent glow is shown.
export class Glow {
    constructor(service, notch) {
        this._service = service;
        this._notch = notch;
        this._glow = null;

        this._line = new St.Widget({style_class: 'notch-glow-line', visible: false});
        Main.layoutManager.addTopChrome(this._line);
        this._border = new St.Widget({
            style_class: 'notch-glow-border',
            x_expand: true,
            y_expand: true,
            visible: false,
        });
        notch.addOverlay(this._border);

        service.connectObject('agents-changed', (s, agents) => {
            this._glow = agents?.glow ?? null;
            this._sync();
        }, this);
        notch.connectObject('open-changed', () => this._sync(), this);
        global.display.connectObject('in-fullscreen-changed', () => this._sync(), this);
    }

    _sync() {
        for (const actor of [this._line, this._border]) {
            actor.remove_all_transitions();
            actor.hide();
        }
        const glow = this._glow;
        if (!glow)
            return;
        if (!this._notch.isOpen && !glow.urgent && Main.layoutManager.primaryMonitor.inFullscreen)
            return;

        let actor;
        if (this._notch.isOpen) {
            actor = this._border;
            actor.style = `border-color: ${glow.color};`;
        } else {
            actor = this._line;
            actor.style = `background-color: ${glow.color}; box-shadow: 0 0 12px 3px ${glow.color};`;
            const monitor = Main.layoutManager.primaryMonitor;
            actor.set_position(Math.round(monitor.x + (monitor.width - actor.width) / 2), monitor.y);
        }
        actor.opacity = 255;
        actor.show();

        if (glow.flash) {
            // A flash plays once; reopening or closing the notch does not repeat it.
            this._glow = null;
            actor.ease({
                opacity: 0,
                duration: FLASH_MS,
                mode: Clutter.AnimationMode.EASE_OUT_QUAD,
                onComplete: () => actor.hide(),
            });
        } else {
            actor.ease({
                opacity: PULSE_MIN_OPACITY,
                duration: glow.period_ms / 2,
                mode: Clutter.AnimationMode.EASE_IN_OUT_SINE,
                autoReverse: true,
                repeatCount: -1,
            });
        }
    }

    destroy() {
        this._service.disconnectObject(this);
        this._notch.disconnectObject(this);
        global.display.disconnectObject(this);
        this._line.destroy();
        this._border.destroy();
    }
}
