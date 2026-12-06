import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Pango from 'gi://Pango';
import St from 'gi://St';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import {Slider} from 'resource:///org/gnome/shell/ui/slider.js';

const HELPER = '/usr/local/libexec/resource-sidebar-cpu';

export class CpuMenu {
    constructor(path) {
        this._cancellable = new Gio.Cancellable();
        this.button = new St.Button({
            style_class: 'rs-cpu-button', can_focus: true, x_expand: true, y_expand: true,
            x_align: Clutter.ActorAlign.END, y_align: Clutter.ActorAlign.END,
            accessible_name: 'Límite de frecuencia de CPU',
            child: new St.Icon({gicon: Gio.icon_new_for_string(`${path}/icons/cpu-limit.svg`), icon_size: 16}),
        });
        this.menu = new PopupMenu.PopupMenu(this.button, 0.9, St.Side.TOP);
        this.menu.actor.add_style_class_name('rs-cpu-menu');
        Main.uiGroup.add_child(this.menu.actor);
        this.menu.actor.hide();
        this._manager = new PopupMenu.PopupMenuManager(this.button);
        this._manager.addMenu(this.menu);

        const item = new PopupMenu.PopupBaseMenuItem({can_focus: false, activate: false, hover: false});
        const content = new St.BoxLayout({vertical: true, x_expand: true, style_class: 'rs-cpu-menu-content'});
        content.add_child(new St.Label({text: 'Límite de frecuencia de CPU', style_class: 'rs-cpu-menu-title'}));
        const controls = new St.BoxLayout({style_class: 'rs-cpu-menu-controls'});
        controls.add_child(new St.Label({text: '50%', y_align: Clutter.ActorAlign.CENTER}));
        this._slider = new Slider(1);
        this._slider.accessible_name = 'Porcentaje del máximo de CPU';
        controls.add_child(this._slider);
        controls.add_child(new St.Label({text: '100%', y_align: Clutter.ActorAlign.CENTER}));
        this._value = new St.Label({text: '100%', y_align: Clutter.ActorAlign.CENTER, style_class: 'rs-cpu-percent'});
        controls.add_child(this._value);
        content.add_child(controls);
        this._message = new St.Label({style_class: 'rs-cpu-message'});
        this._message.clutter_text.line_wrap = true;
        this._message.clutter_text.ellipsize = Pango.EllipsizeMode.NONE;
        content.add_child(this._message);
        this._applyButton = new St.Button({label: 'Aplicar', can_focus: true,
            style_class: 'button rs-cpu-apply', x_align: Clutter.ActorAlign.END});
        content.add_child(this._applyButton);
        item.add_child(content);
        this.menu.addMenuItem(item);

        this._slider.connect('notify::value', () => this._updateControls());
        this._applyButton.connect('clicked', () => this._apply());
        this.button.connect('clicked', () => this.menu.toggle());
        this.menu.connect('open-state-changed', (_menu, open) => {
            if (open && !this._busy)
                this._readStatus();
        });
    }

    get isOpen() {
        return this.menu.isOpen;
    }

    close() {
        this.menu.close();
    }

    _percent() {
        return 50 + Math.round(50 * this._slider.value);
    }

    _updateControls() {
        const enabled = this._ready && !this._busy;
        this._slider.reactive = this._slider.can_focus = Boolean(enabled);
        this._applyButton.reactive = this._applyButton.can_focus =
            Boolean(enabled && (this._current.mixed || this._percent() !== this._current.percent));
        this._value.text = `${this._percent()}%`;
    }

    _showStatus(status) {
        this._current = status;
        this._ready = true;
        this._slider.value = Math.max(0, (status.percent - 50) / 50);
        const first = Math.round(status.min_khz / 1000);
        const last = Math.round(status.max_khz / 1000);
        this._message.text = first === last
            ? `Límite configurado: ${last} MHz`
            : `Límites configurados: ${first}–${last} MHz`;
        this._updateControls();
    }

    _readStatus() {
        if (this._reading)
            return;
        this._ready = false;
        this._updateControls();
        if (!GLib.file_test(HELPER, GLib.FileTest.IS_EXECUTABLE)) {
            this._message.text = 'Instala el control de CPU para usar el deslizador.';
            return;
        }
        this._message.text = 'Leyendo el límite actual…';
        this._reading = true;
        this._run([HELPER, 'status'], status => {
            this._reading = false;
            this._showStatus(status);
        }, error => {
            this._reading = false;
            this._message.text = error;
        });
    }

    _apply() {
        if (!this._applyButton.reactive)
            return;
        this._busy = true;
        this._updateControls();
        this._message.text = 'Aplicando…';
        this._run(['/usr/bin/pkexec', HELPER, 'apply', String(this._percent())], status => {
            this._busy = false;
            this._showStatus(status);
            if (!this.menu.isOpen)
                Main.notify('Límite de frecuencia de CPU', this._message.text);
        }, error => {
            this._busy = false;
            this._message.text = error;
            this._updateControls();
            if (!this.menu.isOpen)
                Main.notifyError('Límite de frecuencia de CPU', error);
        });
    }

    _run(argv, success, failure) {
        const flags = Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_PIPE;
        const cancellable = this._cancellable;
        try {
            const process = Gio.Subprocess.new(argv, flags);
            process.communicate_utf8_async(null, cancellable, (source, result) => {
                if (cancellable.is_cancelled())
                    return;
                try {
                    const [, stdout, stderr] = source.communicate_utf8_finish(result);
                    if (!source.get_successful()) {
                        const cancelled = source.get_if_exited() && source.get_exit_status() === 126;
                        failure(cancelled ? 'Autorización cancelada.' : stderr.trim() || 'No se pudo ajustar el límite.');
                        return;
                    }
                    success(JSON.parse(stdout));
                } catch (error) {
                    failure(error.message);
                }
            });
        } catch (error) {
            failure(error.message);
        }
    }

    destroy() {
        this._cancellable.cancel();
        this.menu.destroy();
    }
}
