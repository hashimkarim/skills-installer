"""Runs a command in a terminal of its own and types at it.

argv[1]: JSON of argv, cwd, env, cols, rows and steps, each [what must be on
screen first, what to type then]. Prints JSON: what came out before each step
and after the last, how many steps it came to, and the exit code (minus the signal; null when it was still
running at the end). On Windows it needs pywinpty and pyte."""
import json, os, re, subprocess, sys, time

class Unix:
    def __init__(self, job):
        import pty
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            self.resize(job["cols"], job["rows"], 0)
            os.chdir(job["cwd"])
            os.execvpe(job["argv"][0], job["argv"], job["env"])
    def resize(self, cols, rows, fd=None):
        import fcntl, struct, termios
        fcntl.ioctl(self.fd if fd is None else fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    def read(self):
        """What has come, None for nothing yet, or empty at the end."""
        import select
        if not select.select([self.fd], [], [], 0.02)[0]: return None
        try: return os.read(self.fd, 65536)
        except OSError: return b""
    def write(self, keys): os.write(self.fd, keys.encode())
    def code(self):
        done, status = os.waitpid(self.pid, os.WNOHANG)
        return os.waitstatus_to_exitcode(status) if done else None
    def kill(self):
        import signal
        os.kill(self.pid, signal.SIGKILL); os.waitpid(self.pid, 0)

class Windows:
    def __init__(self, job):
        import pyte, winpty
        self.screen = pyte.Screen(job["cols"], job["rows"])
        self.shown = pyte.Stream(self.screen)
        self.pty = winpty.PTY(job["cols"], job["rows"], backend=winpty.Backend.ConPTY)
        env = "".join(f"{k}={v}\0" for k, v in job["env"].items()) + "\0"
        self.pty.spawn(job["argv"][0], cmdline=" " + subprocess.list2cmdline(job["argv"][1:]), cwd=job["cwd"], env=env)
        self.over = None
    def resize(self, cols, rows): self.pty.set_size(cols, rows); self.screen.resize(rows, cols)
    def read(self):
        try: got = self.pty.read(blocking=False)
        except Exception: return b""
        if got:
            # After a resize Windows asks where the cursor is, and holds everything back until it is told.
            if "\x1b[6n" in got: self.pty.write(f"\x1b[{self.screen.cursor.y + 1};{self.screen.cursor.x + 1}R")
            self.shown.feed(re.sub(r"\x1b\[\d*[cnt]", "", got))
            return got.encode()
        # The terminal goes on for a moment after its program.
        if not self.pty.isalive():
            self.over = self.over or time.time()
            if time.time() - self.over > 0.5: return b""
        time.sleep(0.01)
    def write(self, keys): self.pty.write(keys)
    def code(self): return None if self.pty.isalive() else self.pty.get_exitstatus()
    def kill(self): os.kill(self.pty.pid, 9)

job = json.loads(sys.argv[1])
term = (Windows if os.name == "nt" else Unix)(job)
ended = False
def read(until, quiet, limit):
    """What comes until `until` has been seen and nothing more has come for `quiet` seconds.
    A key that changes nothing is given two seconds: a busy machine can take one to show what a key did."""
    global ended
    raw, start = b"", time.time()
    last = start
    while not ended and time.time() - start < limit:
        got = term.read()
        if got is not None:
            if not got: ended = True
            raw += got
            last = time.time()
        elif time.time() - last > quiet and (raw or time.time() - start > 2) and until in re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", raw.decode("utf-8", "replace")): break
    else:
        if not ended and until != "\0": sys.exit(f"{until!r} never came: {ascii(raw.decode('utf-8', 'replace')[-600:])}")
    return raw.decode("utf-8", "replace")

out, typed = [], 0
for see, keys in job["steps"]:
    out.append(read(see, 0.5 if os.name == "nt" else 0.25, 60))
    if ended: break
    typed += 1
    if isinstance(keys, list): term.resize(*keys)
    else: term.write(keys)
out.append(read("\0", 1e9, 60))
code = None
for _ in range(100):
    code = term.code()
    if code is not None: break
    time.sleep(0.02)
if code is None: term.kill()
print(json.dumps({"out": out, "typed": typed, "code": code}))
