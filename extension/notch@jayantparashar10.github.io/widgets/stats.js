import Clutter from 'gi://Clutter';
import GObject from 'gi://GObject';
import St from 'gi://St';

const CORE_BAR_HEIGHT = 14;

function percent(value) {
    return `${Math.round(value)}%`;
}

function share(part, whole) {
    return percent(whole > 0 ? 100 * part / whole : 0);
}

function bytes(n) {
    if (n >= 2 ** 30)
        return `${(n / 2 ** 30).toFixed(1)}G`;
    if (n >= 2 ** 20)
        return `${(n / 2 ** 20).toFixed(1)}M`;
    return `${Math.round(n / 2 ** 10)}K`;
}

function degrees(celsius) {
    return celsius === null ? '' : `${Math.round(celsius)}°`;
}

export const StatsWidget = GObject.registerClass(
class StatsWidget extends St.BoxLayout {
    constructor(service) {
        super({
            style_class: 'notch-stats',
            orientation: Clutter.Orientation.VERTICAL,
            visible: false,
        });

        this._cores = new St.BoxLayout({style_class: 'notch-stats-cores'});
        this.add_child(this._cores);

        const columns = new St.BoxLayout({style_class: 'notch-stats-columns'});
        this.add_child(columns);
        this._cpu = this._column(columns, 'CPU');
        this._ram = this._column(columns, 'RAM');
        this._swap = this._column(columns, 'SWAP');
        this._nvidia = this._column(columns, 'GPU');
        this._igpu = this._column(columns, 'iGPU');
        this._net = this._column(columns, 'NET');
        this._disk = this._column(columns, 'DISK');

        service.connectObject('stats-changed', (s, stats) => this._update(stats), this);
    }

    _column(parent, name) {
        const box = new St.BoxLayout({
            style_class: 'notch-stats-column',
            orientation: Clutter.Orientation.VERTICAL,
            x_expand: true,
        });
        box.add_child(new St.Label({style_class: 'notch-stats-name', text: name, opacity: 160}));
        box.value = new St.Label({style_class: 'notch-stats-value'});
        box.detail = new St.Label({style_class: 'notch-stats-detail', opacity: 160});
        box.add_child(box.value);
        box.add_child(box.detail);
        parent.add_child(box);
        return box;
    }

    _set(column, value, detail) {
        column.value.text = value;
        column.detail.text = detail;
    }

    _setGpu(column, gpu) {
        column.visible = gpu !== null;
        if (gpu)
            this._set(column, percent(gpu.busy_percent), degrees(gpu.temp_c));
    }

    _update(stats) {
        this.visible = stats !== null;
        if (!stats)
            return;

        this._updateCores(stats.cpu_cores);
        this._set(this._cpu, percent(stats.cpu_percent), degrees(stats.cpu_temp_c));
        this._set(this._ram, share(stats.mem_used, stats.mem_total), bytes(stats.mem_used));
        this._swap.visible = stats.swap_total > 0;
        this._set(this._swap, share(stats.swap_used, stats.swap_total), bytes(stats.swap_used));
        this._setGpu(this._nvidia, stats.nvidia);
        this._setGpu(this._igpu, stats.igpu);
        this._set(this._net, `↓${bytes(stats.net_rx_per_s)}`, `↑${bytes(stats.net_tx_per_s)}`);
        this._set(this._disk, share(stats.disk_used, stats.disk_total),
            `${bytes(stats.disk_total - stats.disk_used)} free`);
    }

    _updateCores(cores) {
        while (this._cores.get_n_children() < cores.length) {
            this._cores.add_child(new St.Widget({
                style_class: 'notch-stats-core',
                y_align: Clutter.ActorAlign.END,
                x_expand: true,
            }));
        }
        this._cores.get_children().forEach((bar, i) => {
            bar.height = Math.max(1, Math.round(CORE_BAR_HEIGHT * (cores[i] ?? 0) / 100));
        });
    }
});
