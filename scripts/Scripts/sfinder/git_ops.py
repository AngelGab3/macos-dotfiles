"""Async Git inspection cache, commit & push, and pull helpers."""
from __future__ import annotations

import os
import subprocess
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, List, Optional, Tuple

from .theme import ACCENT_AHEAD, ACCENT_CLEAN, ACCENT_DIRTY, FG_MUTED


@dataclass
class GitInfo:
    is_repo: bool
    root: Path
    branch: str = "HEAD"
    dirty: int = 0
    staged: int = 0
    untracked: int = 0
    ahead: int = 0
    behind: int = 0
    remote: str = ""
    short_status: List[str] = field(default_factory=list)
    recent_commits: List[str] = field(default_factory=list)
    fetched_at: float = 0.0

    def badge_text(self) -> str:
        br = self.branch
        if len(br) > 10:
            br = br[:9] + "…"
        parts = [br]
        if self.dirty > 0:
            parts.append(f"●{self.dirty}")
        else:
            parts.append("✓")
        if self.ahead > 0:
            parts.append(f"↑{self.ahead}")
        if self.behind > 0:
            parts.append(f"↓{self.behind}")
        return " ".join(parts)

    def badge_color(self) -> str:
        if self.dirty > 0:
            return ACCENT_DIRTY
        if self.ahead > 0 or self.behind > 0:
            return ACCENT_AHEAD
        if self.is_repo:
            return ACCENT_CLEAN
        return FG_MUTED


def _git_env() -> dict[str, str]:
    env = os.environ.copy()
    env.setdefault("GIT_TERMINAL_PROMPT", "0")
    env.setdefault("LC_ALL", "C")
    return env


def is_git_repo_dir(path: Path) -> bool:
    try:
        return (path / ".git").exists()
    except OSError:
        return False


def find_enclosing_repo(path: Path) -> Optional[Path]:
    """Walk upward from `path` to find the nearest enclosing Git repository root."""
    cur = path
    try:
        if not cur.is_dir():
            cur = cur.parent
    except OSError:
        return None
    home = Path.home()
    for _ in range(16):
        if is_git_repo_dir(cur):
            return cur
        if cur == cur.parent:
            break
        # Do not stop strictly before home unless home itself isn't a repo; keep checking parent safely
        cur = cur.parent
        if cur == Path("/") and not is_git_repo_dir(home):
            break
    return None


def inspect_repo(repo_path: Path, include_details: bool = False) -> Optional[GitInfo]:
    """Inspect a Git repository using a single fast porcelain v2 status call."""
    if not is_git_repo_dir(repo_path):
        # Support subdirectories of a repo when called explicitly
        enclosing = find_enclosing_repo(repo_path)
        if enclosing is None:
            return None
        repo_path = enclosing

    try:
        proc = subprocess.run(
            ["git", "-C", str(repo_path), "status", "--porcelain=v2", "--branch"],
            capture_output=True,
            text=True,
            timeout=2.5,
            env=_git_env(),
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None

    if proc.returncode != 0:
        return None

    branch = "HEAD"
    ahead = 0
    behind = 0
    staged = 0
    unstaged = 0
    untracked = 0
    remote = ""
    short_status: List[str] = []

    for line in proc.stdout.splitlines():
        if line.startswith("# branch.head "):
            val = line.split(" ", 2)[2].strip()
            branch = "detached" if val == "(detached)" else val
        elif line.startswith("# branch.upstream "):
            up = line.split(" ", 2)[2].strip()
            if "/" in up:
                remote = up.split("/", 1)[0]
        elif line.startswith("# branch.ab "):
            parts = line.split()
            for tok in parts[2:]:
                if tok.startswith("+"):
                    try:
                        ahead = int(tok[1:])
                    except ValueError:
                        pass
                elif tok.startswith("-"):
                    try:
                        behind = int(tok[1:])
                    except ValueError:
                        pass
        elif line.startswith(("1 ", "2 ")):
            fields = line.split(" ")
            xy = fields[1] if len(fields) > 1 else ".."
            if len(xy) >= 2:
                if xy[0] != ".":
                    staged += 1
                if xy[1] != ".":
                    unstaged += 1
            path_part = fields[-1] if fields else ""
            if line.startswith("2 ") and "\t" in line:
                path_part = line.split("\t", 1)[1].replace("\t", " -> ")
            short_status.append(f"{xy.replace('.', ' ')} {path_part}")
        elif line.startswith("u "):
            unstaged += 1
            fields = line.split(" ")
            short_status.append(f"UU {fields[-1] if fields else ''}")
        elif line.startswith("? "):
            untracked += 1
            short_status.append(f"?? {line[2:]}")

    dirty = len(short_status)
    recent_commits: List[str] = []

    if include_details:
        if not remote:
            try:
                rproc = subprocess.run(
                    ["git", "-C", str(repo_path), "remote"],
                    capture_output=True,
                    text=True,
                    timeout=1.5,
                    env=_git_env(),
                    check=False,
                )
                if rproc.returncode == 0:
                    remotes = [r.strip() for r in rproc.stdout.splitlines() if r.strip()]
                    if remotes:
                        remote = "origin" if "origin" in remotes else remotes[0]
            except (OSError, subprocess.SubprocessError):
                pass
        try:
            lproc = subprocess.run(
                ["git", "-C", str(repo_path), "log", "-n", "4", "--oneline", "--no-decorate"],
                capture_output=True,
                text=True,
                timeout=2.0,
                env=_git_env(),
                check=False,
            )
            if lproc.returncode == 0:
                recent_commits = [ln.strip() for ln in lproc.stdout.splitlines() if ln.strip()]
        except (OSError, subprocess.SubprocessError):
            pass

    return GitInfo(
        is_repo=True,
        root=repo_path,
        branch=branch,
        dirty=dirty,
        staged=staged,
        untracked=untracked,
        ahead=ahead,
        behind=behind,
        remote=remote,
        short_status=short_status,
        recent_commits=recent_commits,
        fetched_at=time.monotonic(),
    )


class GitCache:
    """Thread-safe TTL cache with background inspection."""

    def __init__(self, on_update: Optional[Callable[[], None]] = None, ttl: float = 12.0) -> None:
        self._ttl = ttl
        self._on_update = on_update
        self._lock = threading.Lock()
        self._cache: dict[tuple[Path, bool], GitInfo] = {}
        self._inflight: set[tuple[Path, bool]] = set()
        self._pool = ThreadPoolExecutor(max_workers=4, thread_name_prefix="sfinder-git")

    def get(self, repo_path: Path, include_details: bool = False) -> Optional[GitInfo]:
        key = (repo_path, include_details)
        now = time.monotonic()
        with self._lock:
            cached = self._cache.get(key)
            if cached is not None and (now - cached.fetched_at) < self._ttl:
                return cached
            # Fall back to stale non-detail entry while refreshing
            fallback = cached or (self._cache.get((repo_path, False)) if include_details else None)
            if key in self._inflight:
                return fallback
            self._inflight.add(key)

        self._pool.submit(self._worker, repo_path, include_details)
        return fallback

    def _worker(self, repo_path: Path, include_details: bool) -> None:
        key = (repo_path, include_details)
        try:
            info = inspect_repo(repo_path, include_details=include_details)
            if info is not None:
                with self._lock:
                    self._cache[key] = info
                    if include_details:
                        self._cache[(repo_path, False)] = info
        finally:
            with self._lock:
                self._inflight.discard(key)
            if self._on_update is not None:
                self._on_update()

    def invalidate(self, repo_path: Optional[Path] = None) -> None:
        with self._lock:
            if repo_path is None:
                self._cache.clear()
            else:
                for k in list(self._cache.keys()):
                    if k[0] == repo_path:
                        del self._cache[k]

    def shutdown(self) -> None:
        self._pool.shutdown(wait=False, cancel_futures=True)


def _short_err(proc: subprocess.CompletedProcess[str], fallback: str) -> str:
    txt = (proc.stderr or proc.stdout or "").strip()
    if not txt:
        return fallback
    first = txt.splitlines()[-1].strip()
    return first[:120]


def commit_and_push(repo_path: Path, message: str, stage_all: bool = True) -> Tuple[bool, str]:
    """Stage (optional), commit, and push changes for `repo_path`."""
    info = inspect_repo(repo_path, include_details=True)
    if info is None:
        return False, "No es un repositorio Git válido"

    root = info.root
    env = _git_env()

    if info.dirty > 0:
        msg = message.strip()
        if not msg:
            return False, "El mensaje de commit no puede estar vacío"
        if stage_all:
            add_p = subprocess.run(
                ["git", "-C", str(root), "add", "-A"],
                capture_output=True, text=True, timeout=15, env=env, check=False,
            )
            if add_p.returncode != 0:
                return False, f"git add falló: {_short_err(add_p, 'error')}"

        commit_p = subprocess.run(
            ["git", "-C", str(root), "commit", "-m", msg],
            capture_output=True, text=True, timeout=15, env=env, check=False,
        )
        if commit_p.returncode != 0:
            return False, f"git commit falló: {_short_err(commit_p, 'error')}"
    elif info.ahead == 0:
        return True, "Ya está al día con el remoto"

    # Determine if upstream exists
    up_p = subprocess.run(
        ["git", "-C", str(root), "rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
        capture_output=True, text=True, timeout=4, env=env, check=False,
    )
    if up_p.returncode == 0:
        push_cmd = ["git", "-C", str(root), "push"]
    else:
        remote = info.remote or "origin"
        push_cmd = ["git", "-C", str(root), "push", "-u", remote, info.branch]

    push_p = subprocess.run(
        push_cmd, capture_output=True, text=True, timeout=45, env=env, check=False,
    )
    if push_p.returncode != 0:
        return False, f"git push falló: {_short_err(push_p, 'sin conexión o rechazado')}"

    if info.dirty > 0:
        return True, f"✓ Commit y push en {root.name} ({info.branch})"
    return True, f"✓ Push completado en {root.name} ({info.branch})"


def pull_repo(repo_path: Path) -> Tuple[bool, str]:
    """Run git pull --ff-only on `repo_path`."""
    info = inspect_repo(repo_path, include_details=False)
    if info is None:
        return False, "No es un repositorio Git válido"
    try:
        proc = subprocess.run(
            ["git", "-C", str(info.root), "pull", "--ff-only"],
            capture_output=True, text=True, timeout=30, env=_git_env(), check=False,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        return False, f"git pull falló: {exc}"
    if proc.returncode != 0:
        return False, f"git pull falló: {_short_err(proc, 'error')}"
    out = (proc.stdout or "").strip().splitlines()
    summary = out[-1] if out else "Actualizado"
    if "Already up to date" in summary:
        return True, f"{info.root.name} ya está al día"
    return True, f"✓ Pull en {info.root.name}: {summary[:60]}"
