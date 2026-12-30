#!/usr/bin/env python3
"""Persistent warm edge-tts NDJSON worker for low-latency streaming TTS.

Keeps Python, edge_tts, and a shared aiohttp.TCPConnector alive in memory and
synthesizes up to 2 sentences concurrently for gapless playback prefetch.

Stdin NDJSON commands:
  {"cmd": "synth", "token": 1, "seq": 0, "text": "...", "voice": "es-CO-SalomeNeural", "rate": "+20%", "out": "/tmp/foo.mp3"}
  {"cmd": "cancel", "token": 1}   # optional "token"; omit to cancel all active tasks
  {"cmd": "ping"}
  {"cmd": "quit"}

Stdout NDJSON events:
  {"event": "ready"}
  {"event": "done", "token": 1, "seq": 0, "path": "/tmp/foo.mp3", "bytes": 12345, "elapsed_ms": 512.3}
  {"event": "error", "token": 1, "seq": 0, "error": "..."}
  {"event": "pong"}
"""

from __future__ import annotations

import asyncio
import json
import os
import sys
import threading
import time
from collections import deque
from typing import Any

try:
    import aiohttp
    import edge_tts
except Exception as exc:
    sys.stderr.write(f"[ada_tts_worker] fatal import error: {exc}\n")
    sys.stderr.flush()
    raise SystemExit(1)


SYNTH_TIMEOUT_SECONDS = 4.5
MAX_CONCURRENT_SYNTH = 2
MAX_CANCELLED_TOKENS = 64


def emit(obj: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def safe_unlink(path: str) -> None:
    if not path:
        return
    try:
        os.unlink(path)
    except OSError:
        pass


class TTSWorker:
    def __init__(self) -> None:
        self.connector: aiohttp.TCPConnector | None = None
        self.sem = asyncio.Semaphore(MAX_CONCURRENT_SYNTH)
        self.active_tasks: dict[tuple[int, int], asyncio.Task[None]] = {}
        self.cancelled_tokens: set[int] = set()
        self.cancelled_order: deque[int] = deque()

    def ensure_connector(self) -> aiohttp.TCPConnector:
        if self.connector is None or self.connector.closed:
            self.connector = aiohttp.TCPConnector(
                limit=4,
                ttl_dns_cache=300,
                keepalive_timeout=60,
            )
        return self.connector

    async def close_connector(self) -> None:
        if self.connector is not None and not self.connector.closed:
            await self.connector.close()
        self.connector = None

    def mark_cancelled(self, token: int) -> None:
        if token in self.cancelled_tokens:
            return
        self.cancelled_tokens.add(token)
        self.cancelled_order.append(token)
        while len(self.cancelled_order) > MAX_CANCELLED_TOKENS:
            old = self.cancelled_order.popleft()
            self.cancelled_tokens.discard(old)

    def cancel_tasks(self, token: int | None = None) -> None:
        if token is not None:
            self.mark_cancelled(token)
            keys = [k for k in list(self.active_tasks) if k[0] == token]
        else:
            keys = list(self.active_tasks)
        for key in keys:
            task = self.active_tasks.get(key)
            if task is not None and not task.done():
                task.cancel()

    async def _run_synth_once(
        self,
        token: int,
        seq: int,
        text: str,
        voice: str,
        rate: str,
        part_path: str,
    ) -> int:
        connector = self.ensure_connector()
        comm = edge_tts.Communicate(
            text,
            voice,
            rate=rate,
            connector=connector,
            connect_timeout=4,
            receive_timeout=5,
            max_retries=1,
            retry_delay=0.25,
        )
        total_bytes = 0
        with open(part_path, "wb") as f:
            async for chunk in comm.stream():
                if token in self.cancelled_tokens:
                    raise asyncio.CancelledError()
                if chunk.get("type") == "audio":
                    data = chunk.get("data") or b""
                    if data:
                        f.write(data)
                        total_bytes += len(data)
        return total_bytes

    async def synth_task(
        self,
        token: int,
        seq: int,
        text: str,
        voice: str,
        rate: str,
        out_path: str,
    ) -> None:
        key = (token, seq)
        part_path = f"{out_path}.part"
        t0 = time.perf_counter()
        try:
            async with self.sem:
                if token in self.cancelled_tokens:
                    return
                total_bytes = await asyncio.wait_for(
                    self._run_synth_once(token, seq, text, voice, rate, part_path),
                    timeout=SYNTH_TIMEOUT_SECONDS,
                )
            if token in self.cancelled_tokens:
                safe_unlink(part_path)
                safe_unlink(out_path)
                return
            if total_bytes > 256:
                os.replace(part_path, out_path)
                elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 1)
                emit(
                    {
                        "event": "done",
                        "token": token,
                        "seq": seq,
                        "path": out_path,
                        "bytes": total_bytes,
                        "elapsed_ms": elapsed_ms,
                    }
                )
            else:
                safe_unlink(part_path)
                safe_unlink(out_path)
                emit(
                    {
                        "event": "error",
                        "token": token,
                        "seq": seq,
                        "error": f"audio too short ({total_bytes} bytes)",
                    }
                )
        except asyncio.CancelledError:
            safe_unlink(part_path)
            safe_unlink(out_path)
            return
        except Exception as exc:
            safe_unlink(part_path)
            safe_unlink(out_path)
            if token in self.cancelled_tokens:
                return
            err_msg = str(exc).strip() or exc.__class__.__name__
            emit(
                {
                    "event": "error",
                    "token": token,
                    "seq": seq,
                    "error": err_msg,
                }
            )
        finally:
            cur = self.active_tasks.get(key)
            if cur is asyncio.current_task():
                self.active_tasks.pop(key, None)

    def handle_synth(self, msg: dict[str, Any]) -> None:
        token = msg.get("token")
        seq = msg.get("seq")
        text = str(msg.get("text") or "").strip()
        voice = str(msg.get("voice") or "").strip()
        rate = str(msg.get("rate") or "+0%").strip() or "+0%"
        out_path = str(msg.get("out") or "").strip()

        if not isinstance(token, int) or not isinstance(seq, int):
            return
        if not text or not voice or not out_path:
            emit(
                {
                    "event": "error",
                    "token": token,
                    "seq": seq,
                    "error": "missing required synth fields",
                }
            )
            return
        if token in self.cancelled_tokens:
            return

        key = (token, seq)
        prev = self.active_tasks.get(key)
        if prev is not None and not prev.done():
            prev.cancel()

        task = asyncio.create_task(
            self.synth_task(token, seq, text, voice, rate, out_path)
        )
        self.active_tasks[key] = task

    async def shutdown(self) -> None:
        self.cancel_tasks(None)
        tasks = list(self.active_tasks.values())
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)
        self.active_tasks.clear()
        await self.close_connector()


def _stdin_reader(loop: asyncio.AbstractEventLoop, queue: asyncio.Queue[dict[str, Any] | None]) -> None:
    try:
        for raw_line in sys.stdin:
            line = raw_line.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except Exception:
                continue
            if isinstance(obj, dict):
                loop.call_soon_threadsafe(queue.put_nowait, obj)
    except Exception:
        pass
    finally:
        try:
            loop.call_soon_threadsafe(queue.put_nowait, None)
        except Exception:
            pass


async def main() -> int:
    loop = asyncio.get_running_loop()
    queue: asyncio.Queue[dict[str, Any] | None] = asyncio.Queue()
    worker = TTSWorker()
    worker.ensure_connector()

    reader = threading.Thread(target=_stdin_reader, args=(loop, queue), daemon=True)
    reader.start()

    emit({"event": "ready"})

    try:
        while True:
            msg = await queue.get()
            if msg is None:
                break
            cmd = str(msg.get("cmd") or "").strip().lower()
            if cmd == "synth":
                worker.handle_synth(msg)
            elif cmd == "cancel":
                tok = msg.get("token")
                if isinstance(tok, int):
                    worker.cancel_tasks(tok)
                else:
                    worker.cancel_tasks(None)
            elif cmd == "ping":
                emit({"event": "pong"})
            elif cmd == "quit":
                break
    finally:
        await worker.shutdown()
    return 0


if __name__ == "__main__":
    raise SystemExit(asyncio.run(main()))
