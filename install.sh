#!/bin/sh
# Installs or updates black_cat from its latest GitHub release, on Ubuntu, Debian and Fedora.
set -eu

# Called on the last line, so a download that breaks off runs nothing.
main() {
    repo=https://github.com/pawlenartowicz/black_cat
    files=$repo/releases/latest/download

    if [ "$(uname -m)" != x86_64 ]; then
        echo "black_cat has packages only for 64-bit Intel and AMD computers." >&2
        exit 1
    fi

    # -y: a question would read its answer from this script when it comes through a pipe.
    if command -v apt-get >/dev/null; then
        dir=$(mktemp -d)
        trap 'rm -rf "$dir"' EXIT
        # apt reads the package as its own user.
        chmod 755 "$dir"
        if command -v curl >/dev/null; then
            curl -fL -o "$dir/black-cat.deb" "$files/black-cat.deb"
        else
            wget -O "$dir/black-cat.deb" "$files/black-cat.deb"
        fi
        sudo apt-get install -y "$dir/black-cat.deb"
    elif command -v dnf >/dev/null; then
        sudo dnf install -y "$files/black-cat.rpm"
    else
        echo "This script knows only apt and dnf. For other systems, see $repo#other-distributions" >&2
        exit 1
    fi

    echo
    echo "black_cat is installed. Start it from the app menu. Ctrl+Alt+L unlocks a blocked keyboard."
    echo "If it was already running, run black_cat --quit first."
    echo "GNOME on Fedora shows its icon only with the AppIndicator extension."
}

main
