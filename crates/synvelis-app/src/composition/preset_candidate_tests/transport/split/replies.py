"""Release one genuine Scan reply behind each genuine audio completion."""

from collections import deque
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import time

# The locked SDK's wire frames are [LE payload length, kind, payload].
# Only Scan replies have the child-scoped instance ID. No frame is
# generated or modified. Each proxy has its own Dedicated runner.
reply, block_done, no_instance = 2, 4, 0xFFFFFFFF
arm = Path(sys.argv[1]).parent / "hold-scans"
pause = arm.with_name("hold-audio")
held = deque()
with tempfile.NamedTemporaryFile(dir=sys.argv[1], delete=False) as log:
    with subprocess.Popen(sys.argv[2:], stdout=subprocess.PIPE) as child:
        while header := child.stdout.read(5):
            size, kind = struct.unpack("<IB", header)
            data = child.stdout.read(size)
            if len(data) != size:
                raise EOFError("partial VST3 runner frame")
            frame = header + data
            if kind == reply and struct.unpack_from("<I", data, 8)[0] == no_instance:
                if arm.exists():
                    held.append(frame)
                    if len(held) == int(arm.read_text(encoding="ascii")):
                        arm.unlink()
                    continue
                # After the stream stops the owner sends a final probe
                # to recover any surplus replies on this runner in order.
                while held:
                    sys.stdout.buffer.write(held.popleft())
            if kind == block_done:
                log.write(frame)
                log.flush()
                if pause.exists():
                    deadline = time.monotonic() + 15
                    pause.with_name("audio-held").touch()
                    while pause.exists():
                        if time.monotonic() >= deadline:
                            raise TimeoutError("audio release")
            sys.stdout.buffer.write(frame)
            if kind == block_done and held:
                sys.stdout.buffer.write(held.popleft())
            sys.stdout.buffer.flush()
        sys.exit(child.wait())
