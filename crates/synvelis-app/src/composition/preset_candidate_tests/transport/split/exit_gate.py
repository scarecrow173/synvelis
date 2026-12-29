"""Keep the host pipes open across the real runner's exit until released."""

import subprocess
import sys
import time
from pathlib import Path

gate = Path(sys.argv[1])
armed = (gate / "arm").exists()


def wait_for(name):
    deadline = time.monotonic() + 30
    while not (gate / name).exists():
        if time.monotonic() >= deadline:
            raise TimeoutError(name)


# The runner owns the protocol. This parent retains both pipe ends, so
# child.wait() below proves runner death before the host can observe EOF.
with subprocess.Popen(
    sys.argv[2:], stdin=sys.stdin, stdout=sys.stdout, stderr=sys.stderr
) as child:
    if not armed:
        sys.exit(child.wait())
    try:
        wait_for("kill")
    finally:
        child.kill()
    result = child.wait(timeout=10)
    if not result:
        raise RuntimeError("expected an abnormal child exit")
    (gate / "killed").write_text(str(result), encoding="ascii")
    wait_for("release")
    sys.exit(result)
