"""Execute one upstream trainer with cleanup of only its owned Node processes."""
import json
import os
import runpy
import sys
from pathlib import Path

from bootstrap import WORK


def main():
    metrics = Path(sys.argv[1])
    arguments = sys.argv[2:]
    python_root = WORK / "game" / "tools" / "rl" / "py"
    sys.path.insert(0, str(python_root))
    import torch
    import spenv
    owned = []
    original = spenv.NodeEnv.__init__

    def track(self, *args, **kwargs):
        try:
            original(self, *args, **kwargs)
        finally:
            if hasattr(self, "p"):
                owned.append(self.p)

    spenv.NodeEnv.__init__ = track
    sys.argv = [str(python_root / "train_ppo.py"), *arguments]
    try:
        runpy.run_path(sys.argv[0], run_name="__main__")
    finally:
        # Interpreter exit also closes these pipes; explicitly reap owned children on errors.
        for process in owned:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=10)
        result = {"pid": os.getpid(), "nodeExitCodes": [p.poll() for p in owned],
                  "cudaAvailable": torch.cuda.is_available(),
                  "cudaPeakAllocatedMiB": torch.cuda.max_memory_allocated() / 2**20 if torch.cuda.is_available() else None,
                  "cudaPeakReservedMiB": torch.cuda.max_memory_reserved() / 2**20 if torch.cuda.is_available() else None}
        metrics.write_text(json.dumps(result, indent=2) + chr(10), encoding="utf-8")


if __name__ == "__main__":
    main()
