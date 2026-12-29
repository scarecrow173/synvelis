"""Mirror the real runner's stdout only after the host has read those bytes."""

import os
import subprocess
import sys
import tempfile

if os.name == "nt":
    import ctypes
    import msvcrt

    handle = ctypes.c_void_p(msvcrt.get_osfhandle(sys.stdout.fileno()))

    def wait_read():
        if not ctypes.windll.kernel32.FlushFileBuffers(handle):
            raise ctypes.WinError()

else:
    import array
    import fcntl
    import termios

    def wait_read():
        pending = array.array("i", [0])
        while True:
            fcntl.ioctl(sys.stdout.fileno(), termios.FIONREAD, pending)
            if not pending[0]:
                return
            os.sched_yield()


# Inherit the host's unmodified stdin, stderr and fixture gates. No command,
# acknowledgement, state, or audio data is generated here.
with tempfile.NamedTemporaryFile(dir=sys.argv[1], delete=False) as log:
    with subprocess.Popen(sys.argv[2:], stdout=subprocess.PIPE, bufsize=0) as child:
        while chunk := child.stdout.read(65536):
            sys.stdout.buffer.write(chunk)
            sys.stdout.buffer.flush()
            wait_read()
            log.write(chunk)
            log.flush()
        sys.exit(child.wait())
