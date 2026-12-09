import Clutter from 'gi://Clutter';
import GObject from 'gi://GObject';
import Pango from 'gi://Pango';
import St from 'gi://St';

const SOURCE_NAMES = {
    claude: 'Claude Code',
    codex: 'Codex',
};

const STATE_NAMES = {
    working: 'Working',
    needs_approval: 'Needs approval',
    finished: 'Finished',
    error: 'Error',
};

export const AgentsWidget = GObject.registerClass(
class AgentsWidget extends St.BoxLayout {
    constructor(service) {
        super({
            style_class: 'notch-agents-widget',
            orientation: Clutter.Orientation.VERTICAL,
            visible: false,
        });
        this._service = service;
        this._approvalIds = '';
        this._approvals = new St.BoxLayout({
            style_class: 'notch-approvals',
            orientation: Clutter.Orientation.VERTICAL,
        });
        this._sessions = new St.BoxLayout({
            style_class: 'notch-agents',
            orientation: Clutter.Orientation.VERTICAL,
        });
        this.add_child(this._approvals);
        this.add_child(this._sessions);
        service.connectObject('agents-changed', (s, agents) => this._update(agents), this);
    }

    _update(agents) {
        const approvals = agents?.approvals ?? [];
        const sessions = agents?.sessions ?? [];
        this.visible = approvals.length > 0 || sessions.length > 0;

        // Rebuilt only when requests come or go, so a button never vanishes under the pointer.
        const ids = approvals.map(a => a.request_id).join();
        if (ids !== this._approvalIds) {
            this._approvalIds = ids;
            this._approvals.destroy_all_children();
            for (const approval of approvals)
                this._approvals.add_child(this._approvalCard(approval));
        }

        this._sessions.destroy_all_children();
        for (const session of sessions) {
            const row = new St.BoxLayout({style_class: 'notch-agent'});
            row.add_child(new St.Widget({
                style_class: 'notch-agent-dot',
                style: `background-color: ${session.color};`,
                y_align: Clutter.ActorAlign.CENTER,
            }));
            row.add_child(new St.Label({
                style_class: 'notch-agent-project',
                text: session.project || session.source,
                y_align: Clutter.ActorAlign.CENTER,
            }));
            row.add_child(new St.Label({
                style_class: 'notch-agent-state',
                text: STATE_NAMES[session.state] ?? session.state,
                opacity: 180,
                x_expand: true,
                x_align: Clutter.ActorAlign.END,
                y_align: Clutter.ActorAlign.CENTER,
            }));
            this._sessions.add_child(row);
        }
    }

    _approvalCard(approval) {
        const card = new St.BoxLayout({
            style_class: 'notch-approval',
            orientation: Clutter.Orientation.VERTICAL,
        });
        const who = SOURCE_NAMES[approval.source] ?? approval.source;
        const where = approval.project ? ` in ${approval.project}` : '';
        card.add_child(new St.Label({
            style_class: 'notch-approval-title',
            text: `${who} wants to use ${approval.tool}${where}`,
        }));
        // notchd sends the body as Pango markup (Markdown already converted). Long requests,
        // such as a plan, scroll inside the card so the buttons stay in view.
        const body = new St.Label({style_class: 'notch-approval-body'});
        body.clutter_text.line_wrap = true;
        body.clutter_text.line_wrap_mode = Pango.WrapMode.WORD_CHAR;
        // An ellipsized label asks for one line at least, which leaves the view nothing to scroll.
        body.clutter_text.ellipsize = Pango.EllipsizeMode.NONE;
        body.clutter_text.set_markup(approval.body);
        const content = new St.BoxLayout({orientation: Clutter.Orientation.VERTICAL});
        content.add_child(body);
        card.add_child(new St.ScrollView({
            style_class: 'notch-approval-scroll',
            hscrollbar_policy: St.PolicyType.NEVER,
            vscrollbar_policy: St.PolicyType.AUTOMATIC,
            overlay_scrollbars: true,
            child: content,
        }));

        const buttons = new St.BoxLayout({style_class: 'notch-approval-buttons', x_align: Clutter.ActorAlign.END});
        for (const [label, behavior] of [['Deny', 'deny'], ['Allow', 'allow']]) {
            const button = new St.Button({
                style_class: `notch-approval-button ${behavior}`,
                label,
            });
            button.connect('clicked', () => this._service.decide(approval.request_id, behavior));
            buttons.add_child(button);
        }
        card.add_child(buttons);
        return card;
    }
});
