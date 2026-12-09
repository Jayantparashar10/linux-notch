import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const MAX_EVENTS = 4;
const DAY_MS = 24 * 60 * 60 * 1000;
const OTHER_MONTH_OPACITY = 110;

// The shell's own event source. Asking the calendar server for another time range would
// replace the clock menu's range (see docs/phase0-findings.md), so the notch only reads.
// Months outside the range the clock menu has loaded therefore show no event marks.
function shellEventSource() {
    return Main.panel.statusArea.dateMenu._eventSource;
}

function startOfDay(date) {
    return new Date(date.getFullYear(), date.getMonth(), date.getDate());
}

function sameDay(a, b) {
    return startOfDay(a).getTime() === startOfDay(b).getTime();
}

function formatTime(date) {
    return GLib.DateTime.new_from_unix_local(date.getTime() / 1000).format('%R');
}

export const CalendarWidget = GObject.registerClass(
class CalendarWidget extends St.BoxLayout {
    constructor() {
        super({
            style_class: 'notch-calendar',
            orientation: Clutter.Orientation.VERTICAL,
        });
        this._source = null;
        this._month = startOfDay(new Date());

        const header = new St.BoxLayout({style_class: 'notch-calendar-header'});
        const toggle = new St.Button({
            style_class: 'notch-media-button',
            child: new St.Icon({icon_name: 'x-office-calendar-symbolic'}),
        });
        toggle.connect('clicked', () => {
            this._grid.visible = !this._grid.visible;
            this._update();
        });
        header.add_child(toggle);
        this._today = new St.Label({style_class: 'notch-calendar-today', y_align: Clutter.ActorAlign.CENTER});
        header.add_child(this._today);
        this.add_child(header);

        this._events = new St.BoxLayout({
            style_class: 'notch-calendar-events',
            orientation: Clutter.Orientation.VERTICAL,
        });
        this.add_child(this._events);
        this._grid = this._buildGrid();
        this.add_child(this._grid);

        // The date menu replaces its event source when the session mode changes.
        Main.sessionMode.connectObject('updated', () => this._update(), this);
        this.connectObject('notify::mapped', () => {
            if (this.mapped) {
                this._update();
            } else {
                // Start from a closed calendar on this month the next time the notch opens.
                this._grid.hide();
                this._month = startOfDay(new Date());
            }
        }, this);
        this._update();
    }

    _buildGrid() {
        const grid = new St.BoxLayout({
            style_class: 'notch-month',
            orientation: Clutter.Orientation.VERTICAL,
            x_align: Clutter.ActorAlign.CENTER,
            visible: false,
        });
        const header = new St.BoxLayout({style_class: 'notch-month-header'});
        const button = (iconName, months) => {
            const b = new St.Button({
                style_class: 'notch-media-button',
                child: new St.Icon({icon_name: iconName}),
            });
            b.connect('clicked', () => {
                this._month = new Date(this._month.getFullYear(), this._month.getMonth() + months, 1);
                this._update();
            });
            return b;
        };
        header.add_child(button('go-previous-symbolic', -1));
        this._monthTitle = new St.Label({
            style_class: 'notch-month-title',
            x_expand: true,
            x_align: Clutter.ActorAlign.CENTER,
            y_align: Clutter.ActorAlign.CENTER,
        });
        header.add_child(this._monthTitle);
        header.add_child(button('go-next-symbolic', 1));
        grid.add_child(header);
        this._days = new St.Widget({layout_manager: new Clutter.GridLayout()});
        grid.add_child(this._days);
        return grid;
    }

    _update() {
        const source = shellEventSource();
        if (source !== this._source) {
            this._source?.disconnectObject(this);
            this._source = source;
            source.connectObject('changed', () => this._update(), this);
        }
        const now = new Date();
        this._today.text = now.toLocaleDateString(undefined, {weekday: 'long', day: 'numeric', month: 'long'});
        this._updateEvents(source, now);
        if (this._grid.visible)
            this._updateGrid(source, now);
    }

    // Events that have not ended yet, today and tomorrow, the next one first.
    _updateEvents(source, now) {
        const today = startOfDay(now);
        const tomorrow = new Date(today.getTime() + DAY_MS);
        const dayAfter = new Date(today.getTime() + 2 * DAY_MS);
        const events = source.getEvents(now, dayAfter)
            .filter(event => event.end > now)
            .slice(0, MAX_EVENTS);

        this._events.destroy_all_children();
        if (events.length === 0) {
            this._events.add_child(new St.Label({text: 'No events today or tomorrow', opacity: 180}));
            return;
        }
        for (const event of events) {
            const row = new St.BoxLayout({style_class: 'notch-calendar-event'});
            row.add_child(new St.Label({
                style_class: 'notch-calendar-when',
                text: this._when(event, now, tomorrow),
                opacity: 180,
            }));
            row.add_child(new St.Label({
                style_class: 'notch-calendar-summary',
                text: event.summary,
                x_expand: true,
            }));
            this._events.add_child(row);
        }
    }

    _updateGrid(source, now) {
        const year = this._month.getFullYear();
        const month = this._month.getMonth();
        this._monthTitle.text = this._month.toLocaleDateString(undefined, {month: 'long', year: 'numeric'});

        this._days.destroy_all_children();
        const layout = this._days.layout_manager;
        const weekStart = Shell.util_get_week_start();
        for (let column = 0; column < 7; column++) {
            // 1 January 2023 was a Sunday, so this is the day `weekStart + column`.
            const weekday = new Date(2023, 0, 1 + (weekStart + column) % 7);
            layout.attach(new St.Label({
                style_class: 'notch-month-day weekday',
                text: weekday.toLocaleDateString(undefined, {weekday: 'narrow'}),
            }), column, 0, 1, 1);
        }

        const offset = (new Date(year, month, 1).getDay() - weekStart + 7) % 7;
        const daysInMonth = new Date(year, month + 1, 0).getDate();
        const cells = Math.ceil((offset + daysInMonth) / 7) * 7;
        for (let i = 0; i < cells; i++) {
            const date = new Date(year, month, 1 - offset + i);
            const classes = ['notch-month-day'];
            if (sameDay(date, now))
                classes.push('today');
            if (source.hasEvents(date))
                classes.push('has-events');
            layout.attach(new St.Label({
                style_class: classes.join(' '),
                text: `${date.getDate()}`,
                opacity: date.getMonth() === month ? 255 : OTHER_MONTH_OPACITY,
            }), i % 7, 1 + Math.floor(i / 7), 1, 1);
        }
    }

    _when(event, now, tomorrow) {
        const allDay = event.end - event.date >= DAY_MS &&
            event.date.getTime() === startOfDay(event.date).getTime();
        const isTomorrow = event.date >= tomorrow;
        if (allDay)
            return isTomorrow ? 'Tomorrow' : 'All day';
        if (event.date <= now)
            return 'Now';
        return isTomorrow ? `Tomorrow ${formatTime(event.date)}` : formatTime(event.date);
    }
});
