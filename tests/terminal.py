"""Runs a command in a terminal of its own and types at it.

argv[1]: JSON of argv, cwd, env, cols, rows and steps, each [what must be on
screen first, what to type then]. Prints JSON: what came out before each step
and after the last, how many steps it came to, and the exit code (minus the signal; null when it was still
running at the end)."""
import fcntl, json, os, pty, re, select, signal, struct, sys, termios, time

job = json.loads(sys.argv[1])
pid, fd = pty.fork()
if pid == 0:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", job["rows"], job["cols"], 0, 0))
    os.chdir(job["cwd"])
    os.execvpe(job["argv"][0], job["argv"], job["env"])

ended = False
def read(until, quiet, limit):
    """What comes until `until` has been seen and nothing more has come for `quiet` seconds."""
    global ended
    raw, start = b"", time.time()
    last = start
    while not ended and time.time() - start < limit:
        if select.select([fd], [], [], 0.02)[0]:
            try: got = os.read(fd, 65536)
            except OSError: got = b""
            if not got: ended = True
            raw += got
            last = time.time()
        elif time.time() - last > quiet and until in re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", raw.decode("utf-8", "replace")): break
    return raw.decode("utf-8", "replace")

out, typed = [], 0
for see, keys in job["steps"]:
    out.append(read(see, 0.25, 15))
    if ended: break
    typed += 1
    if isinstance(keys, list): fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", keys[1], keys[0], 0, 0))
    else: os.write(fd, keys.encode())
out.append(read("\0", 1e9, 15))
code = None
for _ in range(100):
    done, status = os.waitpid(pid, os.WNOHANG)
    if done: code = os.waitstatus_to_exitcode(status); break
    time.sleep(0.02)
if code is None: os.kill(pid, signal.SIGKILL); os.waitpid(pid, 0)
print(json.dumps({"out": out, "typed": typed, "code": code}))
