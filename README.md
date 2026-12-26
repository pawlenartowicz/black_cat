<p align="center"><img src="data/logo.svg" alt="Black Cat" width="480"></p>

# Black Cat

Blocks a keyboard while a cat walks on it, and unblocks it once the cat is gone.

## Features

- Blocks only the keyboard the cat is on. The laptop's touchpad is blocked with its keyboard.
- Tested on 958 hours of real typing: about 1.7 false blocks per 100 hours at the default sensitivity. And many hours with my cat.
- Tactical pause: while typing looks suspicious, Enter, Backspace, Delete, Escape, Tab and F1–F12 are held back for 2 seconds, so a cat cannot send a half-written message or close anything important.
- Unlocks with a shortcut (Ctrl+Alt+L by default), from the tray menu, or by itself 15 seconds after the last key.
- Settings window for the sensitivity, the critical-key sensitivity, the unlock time and the shortcut, with a log of the last 100 blocks and tactical pauses. The log names the keys that set each off only if you turn that on, because they can be part of a password.
- Keys are scored in memory. If black_cat exits or crashes, the keyboards aren't blocked anymore

## Installation

black_cat needs a 64-bit Intel or AMD computer. All files are in the [latest release](https://github.com/pawlenartowicz/black_cat/releases/latest).

- [Ubuntu, Debian, Linux Mint](#ubuntu-debian-linux-mint)
- [Fedora](#fedora)
- [Other distributions](#other-distributions): openSUSE, Arch and others

Only black_cat gets access to the keyboards, not your other programs. Only the person sitting at the computer can start it, and it lets go of the keyboards when you switch to another user.

### Ubuntu, Debian, Linux Mint

For Ubuntu 22.04, Debian 12, Linux Mint 22 or newer.

1. Install it:

   ```sh
   wget -qO- https://github.com/pawlenartowicz/black_cat/releases/latest/download/install.sh | sh
   ```

   On Ubuntu, without the terminal: download [black-cat.deb](https://github.com/pawlenartowicz/black_cat/releases/latest/download/black-cat.deb), double-click it and press Install. Ubuntu warns about every package from outside its own store.

2. Start black_cat from the app menu. A small cat appears in the panel. If it doesn't, as on Debian with GNOME, add the [AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/).

3. To start it every time you log in:

   ```sh
   mkdir -p ~/.config/autostart
   cp /usr/share/applications/io.github.pawlenartowicz.BlackCat.desktop ~/.config/autostart/
   ```

To update, run `black_cat --quit`, repeat step 1 and start it again.

To uninstall:

```sh
black_cat --quit
rm -f ~/.config/autostart/io.github.pawlenartowicz.BlackCat.desktop
sudo apt remove black-cat
```

### Fedora

1. Install it:

   ```sh
   curl -fsSL https://github.com/pawlenartowicz/black_cat/releases/latest/download/install.sh | sh
   ```

2. Start black_cat from the app menu. A small cat appears in the top bar.

   **No cat in the top bar?** GNOME on Fedora hides tray icons. Install the extension that shows them:

   ```sh
   sudo dnf install gnome-shell-extension-appindicator
   ```

   Log out and in again, turn it on, then start black_cat again:

   ```sh
   gnome-extensions enable appindicatorsupport@rgcjonas.gmail.com
   ```

3. To start it every time you log in:

   ```sh
   mkdir -p ~/.config/autostart
   cp /usr/share/applications/io.github.pawlenartowicz.BlackCat.desktop ~/.config/autostart/
   ```

To update, run `black_cat --quit`, repeat step 1 and start it again.

To uninstall:

```sh
black_cat --quit
rm -f ~/.config/autostart/io.github.pawlenartowicz.BlackCat.desktop
sudo dnf remove black-cat
```

### Other distributions

If your desktop is GNOME and no cat appears in the top bar, add the [AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/).

**openSUSE Tumbleweed:** download [black-cat.rpm](https://github.com/pawlenartowicz/black_cat/releases/latest/download/black-cat.rpm) and install it with the command below. Then follow the steps for [Fedora](#fedora) from step 2. To uninstall, use `sudo zypper remove black-cat` in place of the `dnf` command.

```sh
sudo zypper install --allow-unsigned-rpm ./black-cat.rpm
```

**Arch and others** with systemd, glibc 2.35, GTK 4.6 and libadwaita 1.1 or newer:

1. Install GTK 4 and libadwaita. On Arch:

   ```sh
   sudo pacman -S --needed gtk4 libadwaita
   ```

2. Download [black-cat.tar.gz](https://github.com/pawlenartowicz/black_cat/releases/latest/download/black-cat.tar.gz), unpack it, and let black_cat read the keyboards:

   ```sh
   sudo tar xf black-cat.tar.gz -C /usr/local --no-same-owner
   sudo chgrp input /usr/local/bin/black_cat
   sudo chmod 2755 /usr/local/bin/black_cat
   echo 'KERNEL=="uinput", SUBSYSTEM=="misc", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"' | sudo tee /etc/udev/rules.d/60-black_cat.rules
   ```

3. Restart the computer, then start black_cat from the app menu.

4. To start it every time you log in:

   ```sh
   mkdir -p ~/.config/autostart
   cp /usr/local/share/applications/io.github.pawlenartowicz.BlackCat.desktop ~/.config/autostart/
   ```

To update, run `black_cat --quit`, repeat step 2 and start it again.

To uninstall:

```sh
black_cat --quit
rm -f ~/.config/autostart/io.github.pawlenartowicz.BlackCat.desktop
sudo rm /usr/local/bin/black_cat /usr/local/bin/black_cat-settings
sudo rm /usr/local/share/applications/io.github.pawlenartowicz.BlackCat.desktop
sudo rm /usr/local/share/icons/hicolor/16x16/apps/io.github.pawlenartowicz.BlackCat.png
sudo rm -r /usr/local/share/licenses/black_cat
sudo rm /etc/udev/rules.d/60-black_cat.rules
```

---
**Paweł Lenartowicz** — [Personal site](https://pawlenartowicz.pl) · [GitHub](https://github.com/pawlenartowicz/) · [ORCID](https://orcid.org/0000-0002-6906-7217)
