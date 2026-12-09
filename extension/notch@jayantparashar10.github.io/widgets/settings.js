import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import St from 'gi://St';

import {Switch} from 'resource:///org/gnome/shell/ui/popupMenu.js';

export const SettingsView = GObject.registerClass(
class SettingsView extends St.BoxLayout {
    constructor(service, metadata) {
        super({
            style_class: 'notch-settings',
            orientation: Clutter.Orientation.VERTICAL,
        });
        this._service = service;
        this._metadata = metadata;
        // Set while the switch is moved to match notchd, so that is not sent back as a request.
        this._syncing = false;

        const tabs = new St.BoxLayout({style_class: 'notch-tabs'});
        this.add_child(tabs);
        this._pages = new St.Widget({layout_manager: new Clutter.BinLayout()});
        this.add_child(this._pages);
        this._tabs = [
            ['About', this._buildAbout()],
            ['App Update', this._buildUpdates()],
        ].map(([label, page]) => {
            const button = new St.Button({style_class: 'notch-tab', label});
            button.connect('clicked', () => this._select(button));
            tabs.add_child(button);
            this._pages.add_child(page);
            return [button, page];
        });
        this._select(this._tabs[0][0]);

        service.connectObject('update-changed', (s, status) => this._show(status), this);
        this.connectObject('notify::mapped', () => {
            if (this.mapped)
                this._refresh();
        }, this);
    }

    _select(selected) {
        for (const [button, page] of this._tabs) {
            page.visible = button === selected;
            if (button === selected)
                button.add_style_pseudo_class('checked');
            else
                button.remove_style_pseudo_class('checked');
        }
    }

    _buildAbout() {
        const page = new St.BoxLayout({
            style_class: 'notch-settings-page',
            orientation: Clutter.Orientation.VERTICAL,
            x_expand: true,
        });
        page.add_child(new St.Label({style_class: 'notch-settings-title', text: 'Linux Notch'}));
        page.add_child(new St.Label({
            text: `Notch display ${this._metadata['version-name'] ?? ''}`,
            opacity: 200,
        }));
        this._serviceVersion = new St.Label({opacity: 200});
        page.add_child(this._serviceVersion);
        this._restartNote = new St.Label({text: 'Log out and back in to finish updating the display.', visible: false});
        page.add_child(this._restartNote);

        const link = new St.Button({
            style_class: 'notch-link',
            label: this._metadata.url.replace('https://', ''),
            x_align: Clutter.ActorAlign.START,
        });
        link.connect('clicked', () => Gio.AppInfo.launch_default_for_uri(this._metadata.url, null));
        page.add_child(link);
        page.add_child(new St.Label({text: 'Made by Jayant Parashar', opacity: 160}));
        return page;
    }

    _buildUpdates() {
        const page = new St.BoxLayout({
            style_class: 'notch-settings-page',
            orientation: Clutter.Orientation.VERTICAL,
            x_expand: true,
        });
        this._automaticRow = new St.BoxLayout({style_class: 'notch-settings-row'});
        this._automaticRow.add_child(new St.Label({
            text: 'Download and install updates automatically',
            x_expand: true,
            y_align: Clutter.ActorAlign.CENTER,
        }));
        this._switch = new Switch(false);
        this._switch.connect('notify::state', () => {
            if (!this._syncing)
                this._act(() => this._service.setAutomaticUpdates(this._switch.state));
        });
        this._automaticRow.add_child(this._switch);
        page.add_child(this._automaticRow);

        this._state = new St.Label({style_class: 'notch-settings-state'});
        this._state.clutter_text.line_wrap = true;
        page.add_child(this._state);

        const buttons = new St.BoxLayout({style_class: 'notch-settings-buttons'});
        this._checkButton = new St.Button({style_class: 'notch-approval-button', label: 'Check now'});
        this._checkButton.connect('clicked', () => this._act(() => this._service.checkForUpdates()));
        this._installButton = new St.Button({style_class: 'notch-approval-button allow'});
        this._installButton.connect('clicked', () => this._act(() => this._service.installUpdate()));
        buttons.add_child(this._checkButton);
        buttons.add_child(this._installButton);
        page.add_child(buttons);
        this._buttons = buttons;
        return page;
    }

    async _refresh() {
        this._show(await this._service.getUpdateStatus());
    }

    // Runs one request; notchd's answer arrives as 'update-changed', a refusal is shown here.
    async _act(request) {
        try {
            await request();
        } catch (e) {
            await this._refresh();
            this._state.text = e.message;
        }
    }

    _show(status) {
        if (!status) {
            this._serviceVersion.text = 'The notch service is not running';
            this._automaticRow.hide();
            this._buttons.hide();
            this._state.text = '';
            return;
        }
        this._serviceVersion.text = `Notch service ${status.version}`;
        this._restartNote.visible = status.version !== this._metadata['version-name'];

        const managed = status.automatic === null;
        this._automaticRow.visible = !managed;
        this._buttons.visible = !managed;
        if (managed) {
            this._state.text = 'Installed from the linux-notch package; update it with apt.';
            return;
        }

        this._syncing = true;
        this._switch.state = status.automatic;
        this._syncing = false;

        const busy = status.busy !== null;
        this._checkButton.reactive = !busy;
        this._installButton.visible = status.update_available && !busy;
        this._installButton.label = `Install ${status.latest}`;
        this._state.text = this._describe(status);
    }

    _describe(status) {
        if (status.busy === 'checking')
            return 'Checking for updates…';
        if (status.busy === 'installing')
            return 'Installing the update…';
        if (status.update_available)
            return `Version ${status.latest} is available.`;
        if (status.error)
            return `The last check failed: ${status.error}.`;
        if (status.checked_at === null)
            return 'Not checked yet.';
        const checked = GLib.DateTime.new_from_unix_local(status.checked_at).format('%e %b, %R');
        return `Up to date. Last checked ${checked.trim()}.`;
    }
});
