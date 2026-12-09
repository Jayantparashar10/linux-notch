import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

import {NotchService} from './dbus.js';
import {Glow} from './glow.js';
import {Notch} from './notch.js';
import {AgentsWidget} from './widgets/agents.js';
import {CalendarWidget} from './widgets/calendar.js';
import {DockerWidget} from './widgets/docker.js';
import {MediaWidget} from './widgets/media.js';
import {SettingsView} from './widgets/settings.js';
import {StatsWidget} from './widgets/stats.js';

export default class NotchExtension extends Extension {
    enable() {
        this._service = new NotchService();
        this._notch = new Notch(this._service, {
            media: new MediaWidget(this._service),
            agents: new AgentsWidget(this._service),
            stats: new StatsWidget(this._service),
            calendar: new CalendarWidget(),
            docker: new DockerWidget(this._service),
        }, new SettingsView(this._service, this.metadata));
        this._glow = new Glow(this._service, this._notch);
    }

    disable() {
        this._glow.destroy();
        this._glow = null;
        this._notch.destroy();
        this._notch = null;
        this._service.destroy();
        this._service = null;
    }
}
