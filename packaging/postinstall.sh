#!/bin/sh
set -e

# Set here and not in the package, because the input group's number differs between systems.
# In this order: chgrp clears the setgid bit.
chgrp input /usr/bin/black_cat
chmod 2755 /usr/bin/black_cat

# Applies the udev rule without a restart. Fails harmlessly where no udev runs, as in a container.
modprobe uinput 2>/dev/null || true
udevadm control --reload 2>/dev/null || true
udevadm trigger --subsystem-match=misc --sysname-match=uinput 2>/dev/null || true
