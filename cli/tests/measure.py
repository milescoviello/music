#!/usr/bin/env python3
"""How light the TUI is: milliseconds to its first full frame, its memory, and its CPU
over ten seconds of nothing happening. `measure.py BINARY [SECONDS]`."""
import os, pty, select, sys, time
binary = sys.argv[1]
idle = float(sys.argv[2]) if len(sys.argv) > 2 else 10
start = time.time()
pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm-256color"
    os.execvp(binary, [binary, "tui"])
import fcntl, struct, termios
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
seen = b""
first = None
while time.time() - start < 10:
    r, _, _ = select.select([fd], [], [], 0.05)
    if r:
        seen += os.read(fd, 65536)
        if first is None and b"Jump Back In" in seen:
            first = time.time() - start
            break
def ticks():
    fields = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])
def rss():
    for line in open(f"/proc/{pid}/status"):
        if line.startswith("VmRSS"):
            return line.split()[1] + " kB"
time.sleep(2)
before, began = ticks(), time.time()
while time.time() - began < idle:
    r, _, _ = select.select([fd], [], [], 0.2)
    if r:
        os.read(fd, 65536)
used = (ticks() - before) / os.sysconf("SC_CLK_TCK")
print(f"first frame with Home: {first*1000:.0f} ms" if first else "first frame: not seen")
print(f"memory: {rss()}")
print(f"CPU over {idle:.0f} s idle: {used:.2f} s ({100*used/idle:.2f}%)")
os.write(fd, b"q")
time.sleep(0.3)
