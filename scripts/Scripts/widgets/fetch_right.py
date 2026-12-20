#!/usr/bin/env python3
"""Right rail backend: Geometry_and_Physics, GitHub (AngelGab3) + local repos."""
from __future__ import annotations

import datetime as dt
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Any

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

from common import cached_call, expand_path, load_config, load_theme  # noqa: E402


def _short_rel(raw: str) -> str:
    return (
        raw.strip()
        .replace(" hours ago", "h")
        .replace(" hour ago", "h")
        .replace(" minutes ago", "m")
        .replace(" minute ago", "m")
        .replace(" days ago", "d")
        .replace(" day ago", "d")
        .replace(" weeks ago", "w")
        .replace(" week ago", "w")
        .replace(" months ago", "mo")
        .replace(" month ago", "mo")
        .replace(" seconds ago", "s")
    )


def _resolve_geometry_repo(raw: str) -> Path:
    p = expand_path(raw)
    if p.exists():
        return p
    alt = Path(str(p).rstrip(" "))
    if alt.exists():
        return alt
    return p


def fetch_geometry(cfg: dict[str, Any]) -> dict[str, Any]:
    repo = _resolve_geometry_repo(cfg.get("geometry_repo", "~/Documents/Geometry_and_Physics "))
    if not repo.exists():
        return {"exists": False, "path": str(repo)}

    published = 0
    in_prep = 0
    last_published = ""
    next_session = ""

    readme = repo / "README.md"
    if readme.exists():
        try:
            text = readme.read_text(encoding="utf-8", errors="replace")
            for line in text.splitlines():
                if not line.startswith("|") or "Módulo" not in line:
                    continue
                if "Publicad" in line:
                    cols = [c.strip() for c in line.strip("|").split("|")]
                    if len(cols) >= 6:
                        published += 1
                        pos = re.sub(r"[`*]", "", cols[2]).strip()
                        topic = re.sub(r"\$.*?\$", "", cols[3]).strip()
                        topic = re.sub(r"\s{2,}", " ", topic)
                        last_published = f"{pos} · {topic}"
                elif "En preparación" in line:
                    cols = [c.strip() for c in line.strip("|").split("|")]
                    if len(cols) >= 6:
                        in_prep += 1
                        if not next_session:
                            pos = re.sub(r"[`*]", "", cols[2]).strip()
                            topic = re.sub(r"\$.*?\$", "", cols[3]).strip()
                            topic = re.sub(r"\s{2,}", " ", topic)
                            next_session = f"{pos} · {topic}"
        except OSError:
            pass

    tex_count = 0
    pdf_count = 0
    for root, dirs, files in os.walk(repo):
        dirs[:] = [d for d in dirs if d != ".git"]
        for fname in files:
            low = fname.lower()
            if low.endswith(".tex"):
                tex_count += 1
            elif low.endswith(".pdf"):
                pdf_count += 1

    last_hash = ""
    last_msg = ""
    last_rel = ""
    dirty = 0
    ahead = 0
    branch = "main"
    try:
        log_proc = subprocess.run(
            ["git", "-C", str(repo), "log", "-1", "--format=%h||%s||%cr"],
            capture_output=True, text=True, timeout=4, check=False,
        )
        if log_proc.returncode == 0 and "||" in log_proc.stdout:
            last_hash, last_msg, last_rel = (p.strip() for p in log_proc.stdout.strip().split("||", 2))
            last_rel = _short_rel(last_rel)
        st_proc = subprocess.run(
            ["git", "-C", str(repo), "status", "-sb", "--porcelain"],
            capture_output=True, text=True, timeout=4, check=False,
        )
        if st_proc.returncode == 0:
            lines = st_proc.stdout.splitlines()
            if lines and lines[0].startswith("##"):
                head = lines[0]
                m_br = re.match(r"##\s+([^\.\s]+)", head)
                if m_br:
                    branch = m_br.group(1)
                m_ah = re.search(r"ahead (\d+)", head)
                if m_ah:
                    ahead = int(m_ah.group(1))
                dirty = len([ln for ln in lines[1:] if ln.strip()])
    except Exception:
        pass

    total = published + in_prep
    pct = int(round((published / total) * 100)) if total > 0 else 0
    return {
        "exists": True,
        "path": str(repo),
        "branch": branch,
        "published": published,
        "in_prep": in_prep,
        "total": total,
        "pct": pct,
        "last_published": last_published,
        "next_session": next_session,
        "tex_count": tex_count,
        "pdf_count": pdf_count,
        "last_hash": last_hash,
        "last_msg": last_msg,
        "last_rel": last_rel,
        "dirty": dirty,
        "ahead": ahead,
    }


def fetch_github_contributions(cfg: dict[str, Any]) -> dict[str, Any]:
    user = str(cfg.get("github_user") or "AngelGab3")
    gh_bin = "/opt/homebrew/bin/gh" if Path("/opt/homebrew/bin/gh").exists() else "gh"
    query = (
        f'query {{ user(login: "{user}") {{ '
        "contributionsCollection { contributionCalendar { totalContributions "
        "weeks { contributionDays { contributionCount date } } } } } }"
    )
    proc = subprocess.run(
        [gh_bin, "api", "graphql", "-f", f"query={query}"],
        capture_output=True, text=True, timeout=12, check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(proc.stderr.strip() or "gh api failed")
    payload = json.loads(proc.stdout)
    cal = payload["data"]["user"]["contributionsCollection"]["contributionCalendar"]
    all_weeks = cal.get("weeks", [])
    last_weeks = all_weeks[-14:] if len(all_weeks) > 14 else all_weeks

    flat_days = [d for w in all_weeks for d in w.get("contributionDays", [])]
    streak = 0
    for d in reversed(flat_days):
        if int(d.get("contributionCount", 0)) > 0:
            streak += 1
        elif d.get("date") == dt.date.today().isoformat():
            continue
        else:
            break

    weeks_compact = [
        [int(d.get("contributionCount", 0)) for d in w.get("contributionDays", [])]
        for w in last_weeks
    ]
    return {
        "user": user,
        "total": int(cal.get("totalContributions", 0)),
        "streak": streak,
        "weeks": weeks_compact,
        "updated_at": dt.datetime.now().strftime("%H:%M"),
    }


def fetch_local_repos(cfg: dict[str, Any]) -> list[dict[str, Any]]:
    raw_repos = cfg.get("local_repos") or []
    result: list[dict[str, Any]] = []
    for raw in raw_repos:
        p = expand_path(raw)
        if not p.exists():
            alt = Path(str(p).rstrip(" "))
            if alt.exists():
                p = alt
            else:
                continue
        name = p.name.strip()
        branch = "main"
        dirty = 0
        ahead = 0
        last_rel = ""
        try:
            st = subprocess.run(
                ["git", "-C", str(p), "status", "-sb", "--porcelain"],
                capture_output=True, text=True, timeout=3, check=False,
            )
            if st.returncode == 0:
                lines = st.stdout.splitlines()
                if lines and lines[0].startswith("##"):
                    head = lines[0]
                    m_br = re.match(r"##\s+([^\.\s]+)", head)
                    if m_br:
                        branch = m_br.group(1)
                    m_ah = re.search(r"ahead (\d+)", head)
                    if m_ah:
                        ahead = int(m_ah.group(1))
                    dirty = len([ln for ln in lines[1:] if ln.strip()])
            lg = subprocess.run(
                ["git", "-C", str(p), "log", "-1", "--format=%cr"],
                capture_output=True, text=True, timeout=3, check=False,
            )
            if lg.returncode == 0:
                last_rel = _short_rel(lg.stdout)
        except Exception:
            pass
        result.append({
            "name": name,
            "path": str(p),
            "branch": branch,
            "dirty": dirty,
            "ahead": ahead,
            "last_rel": last_rel,
        })
    return result


def main() -> None:
    args = sys.argv[1:]
    force_mod = ""
    if "--force" in args:
        i = args.index("--force")
        if i + 1 < len(args):
            force_mod = args[i + 1]

    cfg = load_config()
    geometry = cached_call(
        "geometry",
        120,
        lambda: fetch_geometry(cfg),
        force=(force_mod in ("geometry", "all")),
    )
    try:
        gh = cached_call(
            "github",
            1800,
            lambda: fetch_github_contributions(cfg),
            force=(force_mod in ("github", "all")),
        )
    except Exception:
        gh = {"user": cfg.get("github_user", "AngelGab3"), "total": 0, "streak": 0, "weeks": [], "updated_at": "--:--"}

    repos = cached_call(
        "local_repos",
        60,
        lambda: fetch_local_repos(cfg),
        force=(force_mod in ("github", "repos", "all")),
    )

    out = {
        "theme": load_theme(),
        "geometry": geometry,
        "github": gh,
        "repos": repos,
    }
    print(json.dumps(out, ensure_ascii=False))


if __name__ == "__main__":
    main()
