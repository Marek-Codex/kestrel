"""Minimal Python example subscribing to Kestrel shared memory & demonstrating SignalProcessor."""

from __future__ import annotations

import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "bindings" / "python"))
import kestrel


def main() -> None:
    print(f"Kestrel Python SDK v{kestrel.version()}")
    frame = kestrel.KestrelFrame()
    with kestrel.KestrelSubscriber() as sub:
        for _ in range(300):
            status = sub.poll(frame)
            if status == kestrel.PollStatus.UPDATED:
                blink_locked = bool(frame.flags & kestrel.FLAG_BLINK_LOCKED)
                print(
                    f"f={frame.frame_number:5d} fps={frame.fps:4.1f} "
                    f"head=({frame.head_euler_deg[0]:+5.1f},{frame.head_euler_deg[1]:+5.1f},{frame.head_euler_deg[2]:+5.1f}) "
                    f"jaw={frame.arkit[17]:.2f} blinkL={frame.arkit[0]:.2f} lock={blink_locked}"
                )
            elif status == kestrel.PollStatus.DISCONNECTED:
                print("Waiting for Kestrel Studio...")
                time.sleep(0.25)
            time.sleep(0.016)


if __name__ == "__main__":
    main()
