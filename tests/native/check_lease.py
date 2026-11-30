"""Check that the exec'd process alone owns the selected advisory lock."""
import fcntl
import os
import sys

fd = int(sys.argv[1])
with open("toolchain.lock", "r+") as lock:
    if not os.path.samestat(os.fstat(fd), os.fstat(lock.fileno())):
        sys.exit("inherited descriptor points to another file")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        pass
    else:
        sys.exit("shared lock was lost during exec")
    os.close(fd)
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
