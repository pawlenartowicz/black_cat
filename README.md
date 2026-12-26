<p align="center"><img src="data/logo.svg" alt="Black Cat" width="480"></p>

# black_cat

Blocks a keyboard while a cat walks on it, and unblocks it once the cat is gone.

## Features

- Blocks only the keyboard the cat is on. The laptop's touchpad is blocked with its keyboard.
- Tested on 958 hours of real typing: about 1.7 false blocks per 100 hours at the default sensitivity. And many hours with my cat.
- Tactical pause: while typing looks suspicious, Enter, Backspace, Delete, Escape, Tab and F1–F12 are held back for 2 seconds, so a cat cannot send a half-written message or close anything important.
- Unlocks with a shortcut (Ctrl+Alt+L by default), from the tray menu, or by itself 15 seconds after the last key.
- Settings window for the sensitivity, the critical-key sensitivity, the unlock time and the shortcut, with a log of the last 100 blocks and tactical pauses. The log names the keys that set each off only if you turn that on, because they can be part of a password.
- Keys are scored in memory. If black_cat exits or crashes, the keyboards aren't blocked anymore

## Installation

Needs Linux on a 64-bit Intel or AMD computer, with GTK 4.6 and libadwaita 1.1 or newer (Ubuntu 22.04 or later) and a tray (on GNOME, the AppIndicator extension). Everything is in the [latest release](https://github.com/pawlenartowicz/black_cat/releases/latest).

### Ubuntu and Fedora

Run the command for your system, then start black_cat from the app menu. The same command updates it.

```sh
wget -qO- https://github.com/pawlenartowicz/black_cat/releases/latest/download/install.sh | sh     # Ubuntu
curl -fsSL https://github.com/pawlenartowicz/black_cat/releases/latest/download/install.sh | sh    # Fedora
```

Or download `black-cat.deb` or `black-cat.rpm` and install it yourself:

```sh
sudo apt install ./black-cat.deb    # Ubuntu
sudo dnf install ./black-cat.rpm    # Fedora
```

On Fedora with GNOME, black_cat runs without a visible icon until you turn on tray icons. Install the extension, log out and in again, then enable it:

```sh
sudo dnf install gnome-shell-extension-appindicator
gnome-extensions enable appindicatorsupport@rgcjonas.gmail.com    # after logging in again
```

To start black_cat when you log in:

```sh
mkdir -p ~/.config/autostart
cp /usr/share/applications/io.github.pawlenartowicz.BlackCat.desktop ~/.config/autostart/
```

Only black_cat gets access to the keyboards, not your other programs. Only the person sitting at the computer can start it, and it lets go of the keyboards when you switch to another user.

To uninstall, run `black_cat --quit`, then `sudo apt remove black-cat` or `sudo dnf remove black-cat`, and delete `~/.config/autostart/io.github.pawlenartowicz.BlackCat.desktop` if you made it.

### Other systems

1. Let your user read keyboards and write `/dev/uinput`, then restart the computer. This lets every program you run read the keyboards.

```sh
sudo usermod -aG input $USER
echo 'KERNEL=="uinput", SUBSYSTEM=="misc", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"' | sudo tee /etc/udev/rules.d/60-black_cat.rules
```

2. Download `black-cat.tar.gz`, unpack it into `~/.local` and start it:

```sh
tar xf black-cat.tar.gz -C ~/.local
black_cat
```

To uninstall, run `black_cat --quit`, then delete `~/.local/bin/black_cat`, `~/.local/bin/black_cat-settings`, `~/.local/share/licenses/black_cat/`, the `io.github.pawlenartowicz.BlackCat` files in `~/.local/share/applications/` and `~/.local/share/icons/`, and `/etc/udev/rules.d/60-black_cat.rules`.

---
**Paweł Lenartowicz** — [Personal site](https://pawlenartowicz.pl) · [GitHub](https://github.com/pawlenartowicz/) · [ORCID](https://orcid.org/0000-0002-6906-7217)
