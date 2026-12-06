#!/usr/bin/env bash
set -euo pipefail
source_dir="$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
helper=/usr/local/libexec/resource-sidebar-cpu
policy=/usr/share/polkit-1/actions/local.resource-sidebar.cpu.policy
rule=/etc/polkit-1/rules.d/49-resource-sidebar-cpu.rules

if [[ "$(id -u)" != 0 ]]; then
    echo 'Ejecuta con sudo para instalar o quitar el control de CPU.' >&2
    exit 1
fi
if [[ $# == 1 && $1 == --remove ]]; then
    rm -f -- "$rule" "$policy" "$helper"
    echo 'Control de CPU desinstalado.'
    exit 0
fi
if [[ $# != 0 ]]; then
    if [[ $# != 2 || $1 != --allow-user || ! $2 =~ ^[a-z_][a-z_0-9-]*$ ]] || ! id -- "$2" >/dev/null 2>&1 || [[ "$(id -u -- "$2")" == 0 ]]; then
        echo 'Uso: sudo bash cpu-control/install.sh [--allow-user USUARIO | --remove]' >&2
        exit 1
    fi
fi

install -D -o root -g root -m 0755 -- "$source_dir/resource-sidebar-cpu" "$helper"
install -D -o root -g root -m 0644 -- "$source_dir/local.resource-sidebar.cpu.policy" "$policy"
if [[ $# == 2 ]]; then
    temporary_rule="$(mktemp)"
    trap 'rm -f -- "$temporary_rule"' EXIT
    cat > "$temporary_rule" <<EOF
polkit.addRule(function(action, subject) {
    if (action.id === 'local.resource-sidebar.cpu.set-limit' &&
        subject.user === '$2' && subject.local && subject.active) {
        return polkit.Result.YES;
    }
});
EOF
    install -D -o root -g root -m 0644 -- "$temporary_rule" "$rule"
else
    rm -f -- "$rule"
fi
echo 'Control de CPU instalado.'
