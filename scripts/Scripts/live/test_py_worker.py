#!/usr/bin/env python3
"""Smoke tests for scripts/Scripts/live/py_worker.py under Data_Science."""

import json
import os
import subprocess
import sys
from pathlib import Path

WORKER = Path(__file__).with_name("py_worker.py")


def rpc(proc: subprocess.Popen[str], payload: dict) -> dict:
    assert proc.stdin is not None and proc.stdout is not None
    proc.stdin.write(json.dumps(payload) + "\n")
    proc.stdin.flush()
    while True:
        line = proc.stdout.readline()
        assert line, "worker exited unexpectedly"
        msg = json.loads(line)
        if msg.get("type") != "progress":
            return msg


def main() -> None:
    proc = subprocess.Popen(
        [sys.executable, str(WORKER)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        # 1. Ping
        r = rpc(proc, {"id": 1, "cmd": "ping"})
        assert r["type"] == "pong" and r["ok"], r

        # 2. Pandas DataFrame + sparklines + NaN count
        r = rpc(
            proc,
            {
                "id": 2,
                "cmd": "exec",
                "code": (
                    "import pandas as pd\n"
                    "import numpy as np\n"
                    "df = pd.DataFrame({'x': [1, 2, 3, 4, 5], 'y': [1.0, 4.0, np.nan, 16.0, 25.0]})\n"
                    "df\n"
                ),
            },
        )
        assert r["ok"], r
        tables = [i for i in r["items"] if i["kind"] == "table"]
        assert len(tables) == 1, r["items"]
        assert "NaN: 1" in tables[0]["footer"], tables[0]
        assert tables[0]["sparklines"].get("x"), tables[0]

        # 3. NumPy 1D + 2D large heatmap PNG
        r = rpc(
            proc,
            {
                "id": 3,
                "cmd": "exec",
                "code": "v = np.linspace(0, 6.28, 40)\nshow(v, 'seno_arg')\nmat = np.outer(np.sin(v[:16]), np.cos(v[:16]))\nshow(mat, 'mapa')\n",
            },
        )
        assert r["ok"], r
        imgs = [i for i in r["items"] if i["kind"] == "image"]
        arrs = [i for i in r["items"] if i["kind"] == "array"]
        assert len(imgs) >= 1 and Path(imgs[0]["path"]).is_file(), r["items"]
        assert len(arrs) >= 2 and "tendencia:" in "\n".join(arrs[0]["lines"]), r["items"]
        for im in imgs:
            os.remove(im["path"])

        # 4. Matplotlib + Seaborn figure capture
        r = rpc(
            proc,
            {
                "id": 4,
                "cmd": "exec",
                "code": (
                    "import matplotlib.pyplot as plt\n"
                    "import seaborn as sns\n"
                    "sns.set_theme()\n"
                    "plt.figure()\n"
                    "sns.lineplot(x=[1,2,3,4], y=[1,4,2,5])\n"
                    "plt.title('Curva Seaborn')\n"
                    "plt.show()\n"
                ),
            },
        )
        assert r["ok"], r
        imgs = [i for i in r["items"] if i["kind"] == "image"]
        assert len(imgs) == 1 and Path(imgs[0]["path"]).is_file(), r["items"]
        assert "Curva Seaborn" in imgs[0]["title"], imgs[0]
        os.remove(imgs[0]["path"])

        # 5. State persistence across calls
        r = rpc(proc, {"id": 5, "cmd": "exec", "code": "int(len(df))"})
        assert r["ok"] and any("5" in "\n".join(i.get("lines", [])) for i in r["items"]), r

        # 6. Error recovery (worker stays alive)
        r = rpc(proc, {"id": 6, "cmd": "exec", "code": "1 / 0"})
        assert not r["ok"] and "ZeroDivisionError" in r["error"], r
        r = rpc(proc, {"id": 7, "cmd": "ping"})
        assert r["type"] == "pong", r

        # 7. Reset clears namespace
        r = rpc(proc, {"id": 8, "cmd": "reset"})
        assert r["ok"], r
        r = rpc(proc, {"id": 9, "cmd": "exec", "code": "df"})
        assert not r["ok"] and "NameError" in r["error"], r

        rpc(proc, {"id": 10, "cmd": "quit"})
        print("OK: all py_worker tests passed")
    finally:
        proc.terminate()
        proc.wait(timeout=5)


if __name__ == "__main__":
    main()
