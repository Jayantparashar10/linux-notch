import Clutter from 'gi://Clutter';
import GObject from 'gi://GObject';
import St from 'gi://St';

const MAX_ROWS = 5;

export const DockerWidget = GObject.registerClass(
class DockerWidget extends St.BoxLayout {
    constructor(service) {
        super({
            style_class: 'notch-docker',
            orientation: Clutter.Orientation.VERTICAL,
            visible: false,
        });
        this._service = service;
        this._layout = null;
        this._rows = [];
        service.connectObject('docker-changed', (s, docker) => this._update(docker), this);
    }

    _update(docker) {
        const containers = docker?.containers.slice(0, MAX_ROWS) ?? [];
        this.visible = Boolean(docker?.error) || containers.length > 0;

        // Rebuilding on every poll would destroy a button under the pointer,
        // so rows are rebuilt only when containers start, stop, appear or go.
        const layout = docker?.error ?? containers.map(c => `${c.id}:${c.running}`).join();
        if (layout !== this._layout) {
            this._layout = layout;
            this.destroy_all_children();
            this._rows = docker?.error ? [] : containers.map(container => this._row(container));
            if (docker?.error)
                this.add_child(new St.Label({text: docker.error, opacity: 180}));
        }
        this._rows.forEach((row, i) => this._fill(row, containers[i]));
    }

    _row(container) {
        const actor = new St.BoxLayout({style_class: 'notch-docker-row'});
        actor.add_child(new St.Widget({
            style_class: container.running ? 'notch-docker-dot running' : 'notch-docker-dot',
            y_align: Clutter.ActorAlign.CENTER,
        }));
        const text = new St.BoxLayout({
            orientation: Clutter.Orientation.VERTICAL,
            x_expand: true,
            y_align: Clutter.ActorAlign.CENTER,
        });
        const row = {
            name: new St.Label({style_class: 'notch-docker-name'}),
            detail: new St.Label({style_class: 'notch-docker-detail', opacity: 160}),
            cpu: new St.Label({style_class: 'notch-docker-cpu', y_align: Clutter.ActorAlign.CENTER}),
        };
        text.add_child(row.name);
        text.add_child(row.detail);
        actor.add_child(text);
        actor.add_child(row.cpu);

        const id = container.id;
        if (container.running) {
            actor.add_child(this._button('view-refresh-symbolic', () => this._service.dockerRestart(id)));
            actor.add_child(this._button('media-playback-stop-symbolic', () => this._service.dockerStop(id)));
        } else {
            actor.add_child(this._button('media-playback-start-symbolic', () => this._service.dockerStart(id)));
        }
        this.add_child(actor);
        return row;
    }

    _fill(row, container) {
        row.name.text = container.name;
        row.detail.text = `${container.image} · ${container.status}`;
        row.cpu.text = container.cpu_percent === null ? '' : `${Math.round(container.cpu_percent)}%`;
    }

    _button(iconName, onClicked) {
        const button = new St.Button({
            style_class: 'notch-media-button',
            child: new St.Icon({icon_name: iconName}),
            y_align: Clutter.ActorAlign.CENTER,
        });
        button.connect('clicked', onClicked);
        return button;
    }
});
