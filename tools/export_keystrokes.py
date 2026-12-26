"""Export typing from the 136M Keystrokes dataset for the detector's human check.

    export_keystrokes.py Keystrokes.zip OUT.txt [EVERY]

Keeps participants who typed on a physical QWERTY keyboard (full or laptop),
every EVERY-th of them by participant id (default 8). Writes one line per typed
sentence: space-separated `evdev_code,press_ms,release_ms`, times relative to
the sentence's first press. Keys without an evdev equivalent are left out, and
sentences with broken timestamps are skipped. So are sentences with a lost
key-up: a key other than Shift, Ctrl or Alt with three or more presses starting
inside its hold. The browser then logs the release late, a hold the kernel
never reports. Caps Lock is left out because browsers report its toggle, not
its press and release. Holds of 1 s or more on keys other than modifiers,
Backspace, Delete and arrows are also lost key-ups unless the typed text shows
the auto-repeat (three of that character in a row); such sentences are skipped.

The dataset (userinterfaces.aalto.fi/136Mkeystrokes) is free for non-commercial
use with attribution: Dhakal, Feit, Kristensson, Oulasvirta. Observations on
Typing from 136 Million Keystrokes. CHI 2018. doi:10.1145/3173574.3174220
"""

import csv
import io
import sys
import zipfile
from itertools import groupby

# JavaScript keyCode to Linux evdev code.
EVDEV = {
    8: 14,  # Backspace
    9: 15,  # Tab
    13: 28,  # Enter
    16: 42,  # Shift
    17: 29,  # Ctrl
    18: 56,  # Alt
    27: 1,  # Escape
    32: 57,  # Space
    37: 105,  # Left
    38: 103,  # Up
    39: 106,  # Right
    40: 108,  # Down
    46: 111,  # Delete
    186: 39,  # ;
    187: 13,  # =
    188: 51,  # ,
    189: 12,  # -
    190: 52,  # .
    191: 53,  # /
    192: 41,  # `
    219: 26,  # [
    220: 43,  # backslash
    221: 27,  # ]
    222: 40,  # '
}
EVDEV.update({48 + i: code for i, code in enumerate([11, 2, 3, 4, 5, 6, 7, 8, 9, 10])})  # 0-9
EVDEV.update({ord(c): code for c, code in zip("QWERTYUIOP", range(16, 26))})
EVDEV.update({ord(c): code for c, code in zip("ASDFGHJKL", range(30, 39))})
EVDEV.update({ord(c): code for c, code in zip("ZXCVBNM", range(44, 51))})


MODIFIERS = {42, 29, 56}
# JavaScript keyCodes of keys people hold on purpose: modifiers, Backspace, Delete, arrows.
HELD = {16, 17, 18, 8, 46, 37, 38, 39, 40}


def participants(archive, every):
    with archive.open("Keystrokes/files/metadata_participants.txt") as f:
        rows = csv.DictReader(io.TextIOWrapper(f, encoding="utf-8", errors="replace"), delimiter="\t")
        keep = sorted(
            int(r["PARTICIPANT_ID"])
            for r in rows
            if r["KEYBOARD_TYPE"] in ("full", "laptop") and r["LAYOUT"] == "qwerty"
        )
    return keep[::every]


def sentences(archive, pid):
    try:
        f = archive.open(f"Keystrokes/files/{pid}_keystrokes.txt")
    except KeyError:
        return
    text = io.TextIOWrapper(f, encoding="utf-8", errors="replace")
    header = next(text).rstrip("\n").split("\t")
    col = {name: i for i, name in enumerate(header)}
    rows = (line.rstrip("\n").split("\t") for line in text)
    rows = (r for r in rows if len(r) == len(header))
    for _, group in groupby(rows, key=lambda r: r[col["TEST_SECTION_ID"]]):
        keys = []
        for r in group:
            try:
                press, release, code = int(r[col["PRESS_TIME"]]), int(r[col["RELEASE_TIME"]]), int(r[col["KEYCODE"]])
            except ValueError:
                keys = None
                break
            if not 0 <= release - press <= 30_000:
                keys = None
                break
            letter, typed = r[col["LETTER"]].lower(), r[col["USER_INPUT"]].lower()
            if release - press >= 1000 and code not in HELD and (len(letter) != 1 or letter * 3 not in typed):
                keys = None
                break
            if code in EVDEV:
                keys.append((press, release, EVDEV[code]))
        if keys:
            keys.sort()
            if any(
                code not in MODIFIERS and sum(p < q < r for q, _, _ in keys) >= 3 for p, r, code in keys
            ):
                continue
            start = keys[0][0]
            yield " ".join(f"{code},{p - start},{r - start}" for p, r, code in keys)


def main():
    path, out = sys.argv[1], sys.argv[2]
    every = int(sys.argv[3]) if len(sys.argv) > 3 else 8
    with zipfile.ZipFile(path) as archive, open(out, "w") as f:
        for pid in participants(archive, every):
            for line in sentences(archive, pid):
                f.write(line + "\n")


if __name__ == "__main__":
    main()
