#!/usr/bin/env python3
"""Drive `mcli` in a pseudo-terminal and read its screen back as text: the TUI's tests.

    screen.py [--size 80x24] [--bin PATH] STEP...

Each STEP is keys to type (`j`, `enter`, `esc`, `tab`, `space`, `up`, `down`, `left`,
`right`, `/`, any other text as typed), `wait:SECONDS`, `shot` (print the screen), or
`expect:TEXT` (fail unless the screen shows it). Standard library only, so it runs in
the engine's test container as it is.
"""
import os, pty, re, select, sys, time, unicodedata

KEYS = {"enter": "\r", "esc": "\x1b", "tab": "\t", "backtab": "\x1b[Z", "space": " ", "up": "\x1b[A", "down": "\x1b[B",
        "right": "\x1b[C", "left": "\x1b[D", "pgdn": "\x1b[6~", "pgup": "\x1b[5~", "home": "\x1b[H", "end": "\x1b[F",
        "backspace": "\x7f", "ctrl-c": "\x03", "ctrl-u": "\x15", "ctrl-r": "\x12"}

class Screen:
    def __init__(self, w, h):
        self.w, self.h = w, h
        self.grid = [[" "] * w for _ in range(h)]
        self.x = self.y = 0
        self.pending = ""
    def feed(self, text):
        # A sequence cut between two reads waits for the rest.
        text = self.pending + text
        self.pending = ""
        cut = text.rfind("\x1b")
        if cut != -1 and not re.match(r"\x1b\[[?0-9;]*[A-Za-z~]", text[cut:]):
            text, self.pending = text[:cut], text[cut:]
        i = 0
        while i < len(text):
            c = text[i]
            if c == "\x1b":
                m = re.match(r"\x1b\[([?0-9;]*)([A-Za-z~])", text[i:])
                if m:
                    params, final = m.group(1), m.group(2)
                    if final == "H":
                        parts = [int(p) if p else 1 for p in params.split(";")] if params else [1, 1]
                        self.y, self.x = parts[0] - 1, (parts[1] - 1 if len(parts) > 1 else 0)
                    elif final == "J" and params == "2":
                        self.grid = [[" "] * self.w for _ in range(self.h)]
                    i += len(m.group(0))
                    continue
                i += 1
                continue
            if c in "\r\n":
                i += 1
                continue
            wide = unicodedata.east_asian_width(c) in "WF"
            if 0 <= self.y < self.h and 0 <= self.x < self.w:
                self.grid[self.y][self.x] = c
                if wide and self.x + 1 < self.w:
                    self.grid[self.y][self.x + 1] = ""
            self.x += 2 if wide else 1
            i += 1
    def text(self):
        return "\n".join("".join(row).rstrip() for row in self.grid)

def main():
    args = sys.argv[1:]
    w, h, binary = 80, 24, os.environ.get("MCLI", "mcli")
    while args and args[0].startswith("--"):
        flag = args.pop(0)
        if flag == "--size":
            w, h = map(int, args.pop(0).split("x"))
        elif flag == "--bin":
            binary = args.pop(0)
    pid, fd = pty.fork()
    if pid == 0:
        os.environ.update({"TERM": "xterm-256color", "COLUMNS": str(w), "LINES": str(h)})
        os.execvp(binary, [binary, "tui"])
    import fcntl, struct, termios
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", h, w, 0, 0))
    screen = Screen(w, h)
    def pump(seconds):
        end = time.time() + seconds
        while True:
            left = end - time.time()
            if left <= 0:
                return
            ready, _, _ = select.select([fd], [], [], left)
            if ready:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return
                if not data:
                    return
                screen.feed(data.decode("utf-8", "replace"))
    pump(1.5)
    failed = False
    for step in args:
        if step.startswith("wait:"):
            pump(float(step[5:]))
        elif step == "shot":
            print("+" + "-" * w + "+")
            for line in screen.text().split("\n"):
                print("|" + line.ljust(w) + "|")
            print("+" + "-" * w + "+")
        elif step.startswith("expect:"):
            want = step[7:]
            if want not in screen.text():
                print(f"MISSING: {want!r}")
                failed = True
        else:
            os.write(fd, KEYS.get(step, step).encode())
            pump(0.6)
    os.write(fd, b"q")
    pump(0.5)
    sys.exit(1 if failed else 0)

main()
