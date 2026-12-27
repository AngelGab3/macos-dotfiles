#!/usr/bin/env python3
"""Read-only WhatsApp Desktop SQLite reader, avatar extractor, favorites manager, and alert watcher.

Designed for macOS Sequoia M1 (8 GB) under /usr/bin/python3 (Python 3.9+):
- Zero persistent daemon: short-circuits on DB/WAL mtime before opening SQLite.
- Strictly read-only URI connection (`?mode=ro`, fallback `?mode=ro&immutable=1`).
- Dynamic CoreData schema inspection via `PRAGMA table_info(...)`.
- Real timestamp ordering (immune to multi-device history backfill & sync stubs).
- Compact cached 96px profile photo data URLs + recent conversation bubbles on hover.
- Clean TCC `permission_denied` / `not_signed_in` status responses (never tracebacks).
"""

from __future__ import annotations

import argparse
import base64
import datetime
import hashlib
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import time
import unicodedata
import urllib.parse
from pathlib import Path
from typing import Any

HOME = Path.home()
COCOA_EPOCH_OFFSET = 978307200.0

SHARED_DIR = HOME / "Library" / "Group Containers" / "group.net.whatsapp.WhatsApp.shared"
DEFAULT_DB_CANDIDATES = [
    SHARED_DIR / "ChatStorage.sqlite",
    SHARED_DIR / "Message" / "ChatStorage.sqlite",
]

FAVORITES_PATH = HOME / ".config" / "sequoia-ada" / "whatsapp_favorites.json"
SEEN_PATH = HOME / ".cache" / "sequoia-ada" / "whatsapp_seen.json"
CACHE_PATH = HOME / ".cache" / "sequoia-widgets" / "whatsapp.json"
AVATAR_CACHE_DIR = HOME / ".cache" / "sequoia-widgets" / "wa_avatars"

DEFAULT_FAVORITES_CFG: dict[str, Any] = {
    "favorites": [],
    "enabled": True,
    "poll_seconds": 30,
    "announce_preview": False,
    "conversational_read": True,
}

_MEDIA_LABELS: dict[int, str] = {
    1: "Foto",
    2: "Video",
    3: "Audio",
    4: "Contacto",
    5: "Ubicación",
    7: "Enlace",
    8: "Documento",
    11: "GIF",
    13: "GIF",
    14: "Mensaje eliminado",
    15: "Sticker",
    38: "Encuesta",
    46: "Encuesta",
    59: "Llamada",
}

_REAL_MEDIA_TYPES = "(1, 2, 3, 4, 5, 7, 8, 11, 13, 14, 15, 38, 46, 59)"

_HEX_ID_RE = re.compile(r"^[0-9A-Fa-f]{16,}$")

_SHORT_DAYS = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"]
_SHORT_MONTHS = [
    "ene", "feb", "mar", "abr", "may", "jun",
    "jul", "ago", "sep", "oct", "nov", "dic",
]

_IMG_EXTS = (".jpg", ".jpeg", ".png", ".thumb", ".webp")


def fold_text(text: str) -> str:
    """Lowercase, strip accents, collapse whitespace."""
    nfkd = unicodedata.normalize("NFKD", text or "")
    stripped = "".join(ch for ch in nfkd if not unicodedata.combining(ch))
    return re.sub(r"\s+", " ", stripped.lower()).strip()


def _atomic_write_json(path: Path, data: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
    tmp.replace(path)


def load_favorites_config(path: Path = FAVORITES_PATH) -> dict[str, Any]:
    cfg = dict(DEFAULT_FAVORITES_CFG)
    cfg["favorites"] = []
    if path.is_file():
        try:
            loaded = json.loads(path.read_text(encoding="utf-8"))
            if isinstance(loaded, dict):
                favs = loaded.get("favorites")
                if isinstance(favs, list):
                    cfg["favorites"] = [str(x).strip() for x in favs if str(x).strip()]
                if "enabled" in loaded:
                    cfg["enabled"] = bool(loaded["enabled"])
                if "poll_seconds" in loaded:
                    try:
                        cfg["poll_seconds"] = max(10, min(300, int(loaded["poll_seconds"])))
                    except Exception:
                        pass
                if "announce_preview" in loaded:
                    cfg["announce_preview"] = bool(loaded["announce_preview"])
                if "conversational_read" in loaded:
                    cfg["conversational_read"] = bool(loaded["conversational_read"])
        except Exception:
            pass
    return cfg


def save_favorites_config(cfg: dict[str, Any], path: Path = FAVORITES_PATH) -> None:
    payload = {
        "favorites": [str(x).strip() for x in (cfg.get("favorites") or []) if str(x).strip()],
        "enabled": bool(cfg.get("enabled", True)),
        "poll_seconds": max(10, min(300, int(cfg.get("poll_seconds", 30)))),
        "announce_preview": bool(cfg.get("announce_preview", False)),
        "conversational_read": bool(cfg.get("conversational_read", True)),
    }
    _atomic_write_json(path, payload)


def _invalidate_cache(cache_path: Path | None = CACHE_PATH) -> None:
    if cache_path is None:
        return
    try:
        cache_path.unlink(missing_ok=True)
    except Exception:
        pass


def add_favorite(
    name: str,
    path: Path = FAVORITES_PATH,
    cache_path: Path | None = CACHE_PATH,
) -> tuple[bool, list[str]]:
    clean = (name or "").strip()
    if not clean:
        cfg = load_favorites_config(path)
        return False, list(cfg["favorites"])
    cfg = load_favorites_config(path)
    folded = fold_text(clean)
    favs: list[str] = list(cfg["favorites"])
    if any(fold_text(x) == folded for x in favs):
        return False, favs
    favs.append(clean)
    cfg["favorites"] = favs
    save_favorites_config(cfg, path)
    _invalidate_cache(cache_path)
    return True, favs


def remove_favorite(
    name: str,
    path: Path = FAVORITES_PATH,
    cache_path: Path | None = CACHE_PATH,
) -> tuple[bool, list[str]]:
    clean = (name or "").strip()
    cfg = load_favorites_config(path)
    folded = fold_text(clean)
    favs: list[str] = list(cfg["favorites"])
    new_favs = [x for x in favs if fold_text(x) != folded]
    removed = len(new_favs) != len(favs)
    if not removed and folded and len(folded) >= 2:
        new_favs = [x for x in favs if folded not in fold_text(x) and fold_text(x) not in folded]
        removed = len(new_favs) != len(favs)
    if removed:
        cfg["favorites"] = new_favs
        save_favorites_config(cfg, path)
        _invalidate_cache(cache_path)
    return removed, new_favs


def toggle_favorite(
    name: str,
    path: Path = FAVORITES_PATH,
    cache_path: Path | None = CACHE_PATH,
) -> tuple[bool, list[str]]:
    clean = (name or "").strip()
    if not clean:
        cfg = load_favorites_config(path)
        return False, list(cfg["favorites"])
    cfg = load_favorites_config(path)
    folded = fold_text(clean)
    favs: list[str] = list(cfg["favorites"])
    if any(fold_text(x) == folded for x in favs):
        new_favs = [x for x in favs if fold_text(x) != folded]
        cfg["favorites"] = new_favs
        save_favorites_config(cfg, path)
        _invalidate_cache(cache_path)
        return False, new_favs
    favs.append(clean)
    cfg["favorites"] = favs
    save_favorites_config(cfg, path)
    _invalidate_cache(cache_path)
    return True, favs


def is_favorite_name(chat_name: str, favorites: list[str]) -> bool:
    chat_f = fold_text(chat_name)
    if not chat_f:
        return False
    for fav in favorites:
        fav_f = fold_text(fav)
        if not fav_f:
            continue
        if fav_f == chat_f:
            return True
        if len(fav_f) >= 2 and len(chat_f) >= 2 and (fav_f in chat_f or chat_f in fav_f):
            return True
    return False


def cocoa_to_unix(val: Any) -> float:
    if val is None:
        return 0.0
    try:
        num = float(val)
    except Exception:
        return 0.0
    if num <= 0:
        return 0.0
    if num > 1e11:
        num = num / 1000.0
    if num > 1.4e9:
        return num
    return num + COCOA_EPOCH_OFFSET


def format_relative_time(unix_ts: float, now: float | None = None) -> str:
    if not unix_ts or unix_ts <= 0:
        return ""
    now_ts = time.time() if now is None else now
    diff = now_ts - unix_ts
    if diff < 60:
        return "ahora"
    if diff < 3600:
        return f"{int(diff // 60)}m"
    dt = datetime.datetime.fromtimestamp(unix_ts)
    now_dt = datetime.datetime.fromtimestamp(now_ts)
    if dt.date() == now_dt.date():
        return f"{int(diff // 3600)}h"
    if (now_dt.date() - dt.date()).days == 1:
        return "ayer"
    if (now_dt.date() - dt.date()).days < 7:
        return _SHORT_DAYS[dt.weekday()]
    return f"{dt.day} {_SHORT_MONTHS[dt.month - 1]}"


def _format_clock_12(dt: datetime.datetime) -> str:
    h = dt.hour % 12 or 12
    ampm = "am" if dt.hour < 12 else "pm"
    return f"{h}:{dt.minute:02d} {ampm}"


def format_msg_clock(unix_ts: float, now: float | None = None) -> str:
    if not unix_ts or unix_ts <= 0:
        return ""
    now_ts = time.time() if now is None else now
    dt = datetime.datetime.fromtimestamp(unix_ts)
    now_dt = datetime.datetime.fromtimestamp(now_ts)
    clock = _format_clock_12(dt)
    days = (now_dt.date() - dt.date()).days
    if days == 0:
        return clock
    if days == 1:
        return f"ayer {clock}"
    if 0 < days < 7:
        return f"{_SHORT_DAYS[dt.weekday()]} {clock}"
    return f"{dt.day} {_SHORT_MONTHS[dt.month - 1]}"


def extract_initials(name: str) -> str:
    letters = re.findall(r"[^\W\d_]+", name or "", flags=re.UNICODE)
    if letters:
        if len(letters) == 1:
            return letters[0][:2].upper()
        return (letters[0][0] + letters[1][0]).upper()
    parts = re.findall(r"\w+", name or "", flags=re.UNICODE)
    if not parts:
        return "?"
    if len(parts) == 1:
        return parts[0][:2].upper()
    return (parts[0][0] + parts[1][0]).upper()


def _media_label(msg_type: Any) -> str:
    try:
        t = int(msg_type)
    except Exception:
        return "Mensaje"
    return _MEDIA_LABELS.get(t, "Mensaje")


def _extract_phone(jid: str) -> str:
    if not jid:
        return ""
    if "@s.whatsapp.net" in jid:
        digits = jid.split("@", 1)[0]
        if digits.isdigit():
            return digits
    return ""


def _format_phone(digits: str) -> str:
    if not digits:
        return ""
    if len(digits) >= 10:
        return f"+{digits}"
    return digits


def get_db_mtime(db_path: Path) -> float:
    """Return max mtime of DB and its WAL file; propagates PermissionError."""
    mtime = db_path.stat().st_mtime
    wal_path = Path(str(db_path) + "-wal")
    try:
        wal_mtime = wal_path.stat().st_mtime
        if wal_mtime > mtime:
            mtime = wal_mtime
    except FileNotFoundError:
        pass
    return mtime


def locate_db(db_path: Path | None = None) -> tuple[Path | None, str]:
    """Locate ChatStorage.sqlite and distinguish TCC permission denial from missing DB."""
    if db_path is not None:
        p = Path(db_path).expanduser()
        try:
            if p.is_file():
                return p, "ok"
            if p.parent.exists():
                os.listdir(str(p.parent))
            return None, "not_signed_in"
        except PermissionError:
            return None, "permission_denied"

    saw_permission_error = False
    for candidate in DEFAULT_DB_CANDIDATES:
        try:
            if candidate.is_file():
                return candidate, "ok"
        except PermissionError:
            saw_permission_error = True

    try:
        if SHARED_DIR.exists():
            os.listdir(str(SHARED_DIR))
    except PermissionError:
        return None, "permission_denied"
    except Exception:
        pass

    if saw_permission_error:
        return None, "permission_denied"
    return None, "not_signed_in"


def _connect_readonly(db_path: Path) -> sqlite3.Connection:
    quoted = urllib.parse.quote(str(db_path), safe="/")
    last_exc: Exception | None = None
    for suffix in ("?mode=ro", "?mode=ro&immutable=1"):
        uri = f"file:{quoted}{suffix}"
        try:
            conn = sqlite3.connect(uri, uri=True, timeout=2.0)
            conn.row_factory = sqlite3.Row
            conn.execute("SELECT 1 FROM sqlite_master LIMIT 1").fetchone()
            return conn
        except sqlite3.OperationalError as exc:
            last_exc = exc
            continue
    if last_exc is not None:
        raise last_exc
    raise sqlite3.OperationalError("unable to open database file")


def _table_columns(conn: sqlite3.Connection, table_name: str) -> set[str]:
    try:
        rows = conn.execute(f"PRAGMA table_info({table_name})").fetchall()
        return {str(r["name"]) for r in rows}
    except Exception:
        return set()


def _real_msg_sql(alias: str, msg_cols: set[str]) -> str:
    """SQL predicate matching real user/media messages (excluding empty sync/system stubs)."""
    if "ZTEXT" in msg_cols and "ZMESSAGETYPE" in msg_cols:
        return (
            f"(COALESCE(TRIM({alias}.ZTEXT), '') != '' "
            f"OR COALESCE({alias}.ZMESSAGETYPE, 0) IN {_REAL_MEDIA_TYPES})"
        )
    if "ZTEXT" in msg_cols:
        return f"COALESCE(TRIM({alias}.ZTEXT), '') != ''"
    return "1=1"


def _safe_preview(
    text: Any,
    msg_type: Any,
    media_title: Any = None,
    max_len: int = 90,
) -> str:
    raw = str(text or "").strip()
    if raw and _HEX_ID_RE.match(raw):
        raw = ""
    if not raw and media_title:
        mt = str(media_title).strip()
        if mt and not _HEX_ID_RE.match(mt):
            raw = mt
    if not raw:
        raw = _media_label(msg_type)
    raw = re.sub(r"\s+", " ", raw)
    if len(raw) > max_len:
        raw = raw[: max_len - 1].rstrip() + "…"
    return raw


def _load_pushnames(conn: sqlite3.Connection) -> dict[str, str]:
    cols = _table_columns(conn, "ZWAPROFILEPUSHNAME")
    if not {"ZJID", "ZPUSHNAME"}.issubset(cols):
        return {}
    mapping: dict[str, str] = {}
    try:
        for row in conn.execute("SELECT ZJID, ZPUSHNAME FROM ZWAPROFILEPUSHNAME"):
            jid = str(row["ZJID"] or "").strip()
            pname = str(row["ZPUSHNAME"] or "").strip()
            if jid and pname:
                mapping[jid] = pname
    except Exception:
        return {}
    return mapping


def _resolve_profile_path(raw_path: str, shared_dir: Path) -> Path | None:
    rel = (raw_path or "").strip().lstrip("/")
    if not rel:
        return None
    bases = [
        shared_dir / rel,
        shared_dir / "Media" / rel,
        shared_dir / "Media" / "Profile" / rel,
    ]
    for base in bases:
        for cand in (base, Path(str(base) + ".thumb"), Path(str(base) + ".jpg")):
            try:
                if cand.is_file():
                    return cand
            except Exception:
                continue
    return None


def _profile_keys_for_jid(jid: str) -> list[str]:
    if not jid:
        return []
    keys = [jid]
    local = jid.split("@", 1)[0]
    if local and local != jid:
        keys.append(local)
        if "-" in local:
            keys.append(local.split("-", 1)[0])
        if "." in local:
            keys.append(local.split(".", 1)[0])
    return keys


def _load_profile_pic_map(
    conn: sqlite3.Connection,
    shared_dir: Path,
    sess_cols: set[str],
) -> dict[str, Path]:
    pic_map: dict[str, Path] = {}

    # Strategy A: ZWAPROFILEPICTUREITEM (ZJID, ZPATH)
    ppi_cols = _table_columns(conn, "ZWAPROFILEPICTUREITEM")
    if {"ZJID", "ZPATH"}.issubset(ppi_cols):
        try:
            for row in conn.execute("SELECT ZJID, ZPATH FROM ZWAPROFILEPICTUREITEM WHERE ZPATH IS NOT NULL"):
                jid = str(row["ZJID"] or "").strip()
                resolved = _resolve_profile_path(str(row["ZPATH"] or ""), shared_dir)
                if jid and resolved is not None:
                    for k in _profile_keys_for_jid(jid):
                        pic_map.setdefault(k, resolved)
        except Exception:
            pass

    # Strategy B: ZWAGROUPINFO (ZPICTUREPATH) linked via ZWACHATSESSION.ZGROUPINFO
    gi_cols = _table_columns(conn, "ZWAGROUPINFO")
    if "ZGROUPINFO" in sess_cols and "ZCONTACTJID" in sess_cols and {"Z_PK", "ZPICTUREPATH"}.issubset(gi_cols):
        try:
            rows = conn.execute(
                "SELECT s.ZCONTACTJID AS jid, g.ZPICTUREPATH AS ppath "
                "FROM ZWACHATSESSION s JOIN ZWAGROUPINFO g ON g.Z_PK = s.ZGROUPINFO "
                "WHERE g.ZPICTUREPATH IS NOT NULL"
            ).fetchall()
            for row in rows:
                jid = str(row["jid"] or "").strip()
                resolved = _resolve_profile_path(str(row["ppath"] or ""), shared_dir)
                if jid and resolved is not None:
                    for k in _profile_keys_for_jid(jid):
                        pic_map.setdefault(k, resolved)
        except Exception:
            pass

    # Strategy C: single-pass scan of shared_dir/Media/Profile (most recent per JID prefix)
    profile_dir = shared_dir / "Media" / "Profile"
    if profile_dir.is_dir():
        newest: dict[str, tuple[float, Path]] = {}
        try:
            with os.scandir(str(profile_dir)) as it:
                for entry in it:
                    if not entry.is_file():
                        continue
                    fname = entry.name
                    low = fname.lower()
                    if not low.endswith(_IMG_EXTS):
                        continue
                    try:
                        mtime = entry.stat().st_mtime
                    except Exception:
                        continue
                    epath = Path(entry.path)
                    stem = fname.rsplit(".", 1)[0]
                    # Index by full stem, local part before @, and numeric prefix before -
                    cand_keys = [stem]
                    if "@" in stem:
                        cand_keys.append(stem.split("@", 1)[0])
                    head = stem.split("@", 1)[0].split("-", 1)[0].split(".", 1)[0]
                    if head:
                        cand_keys.append(head)
                    for ck in cand_keys:
                        prev = newest.get(ck)
                        if prev is None or mtime > prev[0]:
                            newest[ck] = (mtime, epath)
        except Exception:
            pass
        for ck, (_, epath) in newest.items():
            pic_map.setdefault(ck, epath)

    return pic_map


def _lookup_avatar_path(jid: str, pic_map: dict[str, Path]) -> Path | None:
    for k in _profile_keys_for_jid(jid):
        hit = pic_map.get(k)
        if hit is not None:
            return hit
    return None


def _encode_avatar_data_url(src_path: Path | None, cache_dir: Path = AVATAR_CACHE_DIR) -> str:
    if src_path is None:
        return ""
    try:
        st = src_path.stat()
        if st.st_size <= 0:
            return ""
    except Exception:
        return ""

    key = hashlib.sha1(f"{src_path}:{st.st_mtime}:{st.st_size}".encode("utf-8")).hexdigest()[:16]
    cached_jpg = cache_dir / f"{key}.jpg"
    raw_bytes: bytes | None = None
    mime = "image/jpeg"

    if cached_jpg.is_file():
        try:
            raw_bytes = cached_jpg.read_bytes()
        except Exception:
            raw_bytes = None
    else:
        try:
            cache_dir.mkdir(parents=True, exist_ok=True)
            head = src_path.read_bytes()[:12]
            is_jpeg = head.startswith(b"\xff\xd8")
            is_png = head.startswith(b"\x89PNG")
            if st.st_size <= 32768 and (is_jpeg or is_png):
                raw_bytes = src_path.read_bytes()
                mime = "image/png" if is_png else "image/jpeg"
                if is_jpeg:
                    try:
                        cached_jpg.write_bytes(raw_bytes)
                    except Exception:
                        pass
            else:
                res = subprocess.run(
                    [
                        "/usr/bin/sips",
                        "-s", "format", "jpeg",
                        "-s", "formatOptions", "72",
                        "-Z", "96",
                        str(src_path),
                        "--out", str(cached_jpg),
                    ],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    timeout=2.0,
                    check=False,
                )
                if res.returncode == 0 and cached_jpg.is_file():
                    raw_bytes = cached_jpg.read_bytes()
                    mime = "image/jpeg"
        except Exception:
            return ""

    if not raw_bytes or len(raw_bytes) > 96000:
        return ""
    if raw_bytes.startswith(b"\x89PNG"):
        mime = "image/png"
    b64 = base64.b64encode(raw_bytes).decode("ascii")
    return f"data:{mime};base64,{b64}"


def _fetch_chat_messages(
    conn: sqlite3.Connection,
    session_pk: int,
    is_group: bool,
    msg_cols: set[str],
    media_cols: set[str],
    pushnames: dict[str, str],
    limit: int = 7,
    now_ts: float | None = None,
) -> list[dict[str, Any]]:
    if not msg_cols or "Z_PK" not in msg_cols or "ZCHATSESSION" not in msg_cols or limit <= 0:
        return []

    real_m_sql = _real_msg_sql("m", msg_cols)
    joins: list[str] = []
    media_expr = "NULL"
    if media_cols and "Z_PK" in media_cols and "ZMEDIAITEM" in msg_cols and "ZTITLE" in media_cols:
        joins.append("LEFT JOIN ZWAMEDIAITEM mi ON mi.Z_PK = m.ZMEDIAITEM")
        media_expr = "mi.ZTITLE"

    gm_cols = _table_columns(conn, "ZWAGROUPMEMBER") if is_group else set()
    gm_contact_expr = "NULL"
    gm_first_expr = "NULL"
    gm_jid_expr = "NULL"
    if is_group and "ZGROUPMEMBER" in msg_cols and "Z_PK" in gm_cols:
        joins.append("LEFT JOIN ZWAGROUPMEMBER gm ON gm.Z_PK = m.ZGROUPMEMBER")
        if "ZCONTACTNAME" in gm_cols:
            gm_contact_expr = "gm.ZCONTACTNAME"
        if "ZFIRSTNAME" in gm_cols:
            gm_first_expr = "gm.ZFIRSTNAME"
        if "ZMEMBERJID" in gm_cols:
            gm_jid_expr = "gm.ZMEMBERJID"

    text_expr = "m.ZTEXT" if "ZTEXT" in msg_cols else "NULL"
    from_me_expr = "COALESCE(m.ZISFROMME, 0)" if "ZISFROMME" in msg_cols else "0"
    type_expr = "m.ZMESSAGETYPE" if "ZMESSAGETYPE" in msg_cols else "0"
    date_expr = "COALESCE(m.ZMESSAGEDATE, 0)" if "ZMESSAGEDATE" in msg_cols else "0"
    push_expr = "m.ZPUSHNAME" if "ZPUSHNAME" in msg_cols else "NULL"
    from_jid_expr = "m.ZFROMJID" if "ZFROMJID" in msg_cols else "NULL"

    sql = (
        f"SELECT m.Z_PK AS pk, {text_expr} AS text, {from_me_expr} AS from_me, "
        f"{type_expr} AS mtype, {date_expr} AS mdate, {push_expr} AS mpush, "
        f"{from_jid_expr} AS from_jid, {media_expr} AS media_title, "
        f"{gm_contact_expr} AS gm_contact, {gm_first_expr} AS gm_first, {gm_jid_expr} AS gm_jid "
        f"FROM ZWAMESSAGE m {' '.join(joins)} "
        f"WHERE m.ZCHATSESSION = ? AND {real_m_sql} "
        f"ORDER BY {date_expr} DESC, m.Z_PK DESC "
        f"LIMIT ?"
    )
    try:
        rows = conn.execute(sql, (session_pk, limit)).fetchall()
    except Exception:
        return []

    messages: list[dict[str, Any]] = []
    for r in reversed(rows):
        from_me = bool(int(r["from_me"] or 0))
        sender = ""
        if is_group and not from_me:
            cand_jid = str(r["gm_jid"] or r["from_jid"] or "").strip()
            sender = (
                str(r["gm_contact"] or "").strip()
                or str(r["gm_first"] or "").strip()
                or str(r["mpush"] or "").strip()
                or pushnames.get(cand_jid, "")
                or _format_phone(_extract_phone(cand_jid))
            )
        unix_ts = cocoa_to_unix(r["mdate"])
        messages.append({
            "text": _safe_preview(r["text"], r["mtype"], r["media_title"], max_len=240),
            "from_me": from_me,
            "sender": sender,
            "time": format_msg_clock(unix_ts, now=now_ts),
        })
    return messages


def _build_error_payload(status: str, message: str, favorites: list[str] | None = None) -> dict[str, Any]:
    return {
        "status": status,
        "message": message,
        "updated_at": int(time.time()),
        "unread_total": 0,
        "favorites": list(favorites or []),
        "chats": [],
    }


def _classify_open_error(exc: Exception, db_path: Path | None) -> str:
    if isinstance(exc, PermissionError):
        return "permission_denied"
    msg = str(exc).lower()
    if "permission" in msg or "authorization denied" in msg:
        return "permission_denied"
    if "unable to open database" in msg:
        if db_path is not None and not os.access(str(db_path), os.R_OK):
            return "permission_denied"
        try:
            if db_path is not None:
                os.listdir(str(db_path.parent))
        except PermissionError:
            return "permission_denied"
    return "error"


def fetch_recent_chats(
    limit: int = 6,
    db_path: Path | None = None,
    favorites_path: Path = FAVORITES_PATH,
    cache_path: Path | None = CACHE_PATH,
    force: bool = False,
    messages_per_chat: int = 7,
    avatar_cache_dir: Path = AVATAR_CACHE_DIR,
) -> dict[str, Any]:
    fav_cfg = load_favorites_config(favorites_path)
    favorites: list[str] = list(fav_cfg["favorites"])
    limit = max(1, min(50, int(limit)))
    messages_per_chat = max(0, min(20, int(messages_per_chat)))

    resolved_db, loc_status = locate_db(db_path)
    if loc_status == "permission_denied":
        return _build_error_payload(
            "permission_denied",
            "Activa Acceso total al disco en Configuración del Sistema.",
            favorites=favorites,
        )
    if resolved_db is None:
        return _build_error_payload(
            "not_signed_in",
            "Abre WhatsApp e inicia sesión.",
            favorites=favorites,
        )

    try:
        db_mtime = get_db_mtime(resolved_db)
    except PermissionError:
        return _build_error_payload(
            "permission_denied",
            "Activa Acceso total al disco en Configuración del Sistema.",
            favorites=favorites,
        )
    except FileNotFoundError:
        return _build_error_payload(
            "not_signed_in",
            "Abre WhatsApp e inicia sesión.",
            favorites=favorites,
        )

    try:
        favs_mtime = favorites_path.stat().st_mtime if favorites_path.is_file() else 0.0
    except Exception:
        favs_mtime = 0.0

    if not force and cache_path is not None and cache_path.is_file():
        try:
            cached = json.loads(cache_path.read_text(encoding="utf-8"))
            meta = cached.get("_cache") if isinstance(cached, dict) else None
            if (
                isinstance(meta, dict)
                and meta.get("db_mtime") == db_mtime
                and meta.get("favs_mtime") == favs_mtime
                and meta.get("limit") == limit
                and meta.get("messages_per_chat") == messages_per_chat
            ):
                now_ts = time.time()
                for c in cached.get("chats") or []:
                    if isinstance(c, dict):
                        c["time_label"] = format_relative_time(float(c.get("timestamp") or 0), now=now_ts)
                out = {k: v for k, v in cached.items() if k != "_cache"}
                return out
        except Exception:
            pass

    shared_dir = resolved_db.parent if db_path is not None else SHARED_DIR
    if db_path is not None and resolved_db.parent.name == "Message":
        shared_dir = resolved_db.parent.parent

    conn: sqlite3.Connection | None = None
    try:
        conn = _connect_readonly(resolved_db)
        sess_cols = _table_columns(conn, "ZWACHATSESSION")
        msg_cols = _table_columns(conn, "ZWAMESSAGE")
        media_cols = _table_columns(conn, "ZWAMEDIAITEM")

        if "Z_PK" not in sess_cols:
            return _build_error_payload("error", "Esquema de WhatsApp no reconocido.", favorites=favorites)

        pushnames = _load_pushnames(conn)
        pic_map = _load_profile_pic_map(conn, shared_dir, sess_cols)

        def s_col(name: str, default: str = "NULL") -> str:
            return f"s.{name}" if name in sess_cols else default

        def m_col(name: str, default: str = "NULL") -> str:
            return f"m.{name}" if name in msg_cols else default

        where_clauses: list[str] = []
        if "ZARCHIVED" in sess_cols:
            where_clauses.append("COALESCE(s.ZARCHIVED, 0) = 0")
        if "ZREMOVED" in sess_cols:
            where_clauses.append("COALESCE(s.ZREMOVED, 0) = 0")
        if "ZHIDDEN" in sess_cols:
            where_clauses.append("COALESCE(s.ZHIDDEN, 0) = 0")
        if "ZCONTACTJID" in sess_cols:
            where_clauses.append("COALESCE(s.ZCONTACTJID, '') != 'status@broadcast'")
            where_clauses.append("COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@broadcast'")
            where_clauses.append("COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@newsletter'")
            where_clauses.append("COALESCE(s.ZCONTACTJID, '') NOT LIKE '%.status'")
            where_clauses.append("COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@status'")
        where_sql = ("WHERE " + " AND ".join(where_clauses)) if where_clauses else ""

        if "ZPINNED" in sess_cols and "ZLASTMESSAGEDATE" in sess_cols:
            pinned_expr = "(CASE WHEN COALESCE(s.ZPINNED, 0) > 0 OR COALESCE(s.ZLASTMESSAGEDATE, 0) > 1e10 THEN 1 ELSE 0 END)"
        elif "ZPINNED" in sess_cols:
            pinned_expr = "(CASE WHEN COALESCE(s.ZPINNED, 0) > 0 THEN 1 ELSE 0 END)"
        elif "ZLASTMESSAGEDATE" in sess_cols:
            pinned_expr = "(CASE WHEN COALESCE(s.ZLASTMESSAGEDATE, 0) > 1e10 THEN 1 ELSE 0 END)"
        else:
            pinned_expr = "0"

        order_col = "COALESCE(s.ZLASTMESSAGEDATE, 0)" if "ZLASTMESSAGEDATE" in sess_cols else "s.Z_PK"

        join_sql = ""
        media_title_expr = "NULL"
        real_m_sql = _real_msg_sql("m", msg_cols)
        real_m2_sql = _real_msg_sql("m2", msg_cols)
        if msg_cols and "Z_PK" in msg_cols:
            if "ZCHATSESSION" in msg_cols:
                m2_date = "COALESCE(m2.ZMESSAGEDATE, 0)" if "ZMESSAGEDATE" in msg_cols else "0"
                latest_real_subq = (
                    f"(SELECT m2.Z_PK FROM ZWAMESSAGE m2 "
                    f"WHERE m2.ZCHATSESSION = s.Z_PK AND {real_m2_sql} "
                    f"ORDER BY {m2_date} DESC, m2.Z_PK DESC LIMIT 1)"
                )
                if "ZLASTMESSAGE" in sess_cols:
                    join_sql = f"LEFT JOIN ZWAMESSAGE m ON m.Z_PK = COALESCE({latest_real_subq}, s.ZLASTMESSAGE)"
                else:
                    join_sql = f"LEFT JOIN ZWAMESSAGE m ON m.Z_PK = {latest_real_subq}"
            elif "ZLASTMESSAGE" in sess_cols:
                join_sql = "LEFT JOIN ZWAMESSAGE m ON m.Z_PK = s.ZLASTMESSAGE"

            if join_sql and media_cols and "Z_PK" in media_cols and "ZMEDIAITEM" in msg_cols and "ZTITLE" in media_cols:
                join_sql += " LEFT JOIN ZWAMEDIAITEM mi ON mi.Z_PK = m.ZMEDIAITEM"
                media_title_expr = "mi.ZTITLE"

        msg_select = (
            f"{m_col('ZTEXT')} AS msg_text, "
            f"{m_col('ZISFROMME', '0')} AS msg_from_me, "
            f"{m_col('ZMESSAGETYPE', '0')} AS msg_type, "
            f"{m_col('ZMESSAGEDATE', '0')} AS msg_date, "
            f"{m_col('ZPUSHNAME')} AS msg_pushname, "
            f"{media_title_expr} AS media_title"
            if join_sql
            else "NULL AS msg_text, 0 AS msg_from_me, 0 AS msg_type, 0 AS msg_date, NULL AS msg_pushname, NULL AS media_title"
        )

        if join_sql and "ZMESSAGEDATE" in msg_cols:
            has_real_rank = f"CASE WHEN m.Z_PK IS NOT NULL AND {real_m_sql} THEN 1 ELSE 0 END DESC, "
            if "ZLASTMESSAGEDATE" in sess_cols:
                order_expr = (
                    f"{pinned_expr} DESC, "
                    f"{has_real_rank}"
                    "COALESCE(m.ZMESSAGEDATE, "
                    "CASE WHEN COALESCE(s.ZLASTMESSAGEDATE, 0) < 1e10 THEN s.ZLASTMESSAGEDATE ELSE 0 END, "
                    "0)"
                )
            else:
                order_expr = f"{pinned_expr} DESC, {has_real_rank}COALESCE(m.ZMESSAGEDATE, 0)"
        else:
            order_expr = f"{pinned_expr} DESC, {order_col}"

        jid_sel = s_col("ZCONTACTJID", "''")
        partner_sel = s_col("ZPARTNERNAME", "''")
        sql = (
            f"SELECT "
            f"s.Z_PK AS pk, "
            f"{jid_sel} AS jid, "
            f"{partner_sel} AS partner_name, "
            f"{s_col('ZUNREADCOUNT', '0')} AS unread, "
            f"{s_col('ZLASTMESSAGEDATE', '0')} AS last_date, "
            f"{s_col('ZSESSIONTYPE', '0')} AS session_type, "
            f"{pinned_expr} AS is_pinned, "
            f"{msg_select} "
            f"FROM ZWACHATSESSION s "
            f"{join_sql} "
            f"{where_sql} "
            f"ORDER BY {order_expr} DESC, s.Z_PK DESC "
            f"LIMIT ?"
        )

        rows = conn.execute(sql, (limit,)).fetchall()
        now_ts = time.time()
        chats: list[dict[str, Any]] = []
        unread_total = 0

        if "ZUNREADCOUNT" in sess_cols:
            try:
                u_row = conn.execute(
                    f"SELECT COALESCE(SUM(s.ZUNREADCOUNT), 0) AS total FROM ZWACHATSESSION s {where_sql}"
                ).fetchone()
                unread_total = int(u_row["total"] or 0) if u_row else 0
            except Exception:
                unread_total = 0

        for row in rows:
            pk = int(row["pk"])
            jid = str(row["jid"] or "").strip()
            partner = str(row["partner_name"] or "").strip()
            phone = _extract_phone(jid)
            name = (
                partner
                or pushnames.get(jid)
                or str(row["msg_pushname"] or "").strip()
                or _format_phone(phone)
                or "Chat"
            )
            is_group = jid.endswith("@g.us") or int(row["session_type"] or 0) == 1
            unread = max(0, int(row["unread"] or 0))
            raw_ts = row["msg_date"] or row["last_date"] or 0
            unix_ts = cocoa_to_unix(raw_ts)
            preview = _safe_preview(row["msg_text"], row["msg_type"], row["media_title"])
            from_me = bool(int(row["msg_from_me"] or 0))
            is_fav = is_favorite_name(name, favorites)
            is_pinned = bool(int(row["is_pinned"] or 0))

            avatar_path = _lookup_avatar_path(jid, pic_map)
            avatar_url = _encode_avatar_data_url(avatar_path, cache_dir=avatar_cache_dir)

            messages = (
                _fetch_chat_messages(
                    conn,
                    session_pk=pk,
                    is_group=is_group,
                    msg_cols=msg_cols,
                    media_cols=media_cols,
                    pushnames=pushnames,
                    limit=messages_per_chat,
                    now_ts=now_ts,
                )
                if messages_per_chat > 0
                else []
            )

            chats.append({
                "pk": pk,
                "jid": jid,
                "phone": phone,
                "name": name,
                "initials": extract_initials(name),
                "avatar": avatar_url,
                "is_group": is_group,
                "is_favorite": is_fav,
                "is_pinned": is_pinned,
                "unread": unread,
                "preview": preview,
                "from_me": from_me,
                "timestamp": int(unix_ts) if unix_ts > 0 else 0,
                "time_label": format_relative_time(unix_ts, now=now_ts),
                "messages": messages,
            })

        payload: dict[str, Any] = {
            "status": "ok",
            "updated_at": int(now_ts),
            "unread_total": unread_total,
            "favorites": favorites,
            "chats": chats,
        }
        if cache_path is not None:
            try:
                cached_obj = dict(payload)
                cached_obj["_cache"] = {
                    "db_mtime": db_mtime,
                    "favs_mtime": favs_mtime,
                    "limit": limit,
                    "messages_per_chat": messages_per_chat,
                }
                _atomic_write_json(cache_path, cached_obj)
            except Exception:
                pass
        return payload
    except Exception as exc:
        status = _classify_open_error(exc, resolved_db)
        msg = (
            "Activa Acceso total al disco en Configuración del Sistema."
            if status == "permission_denied"
            else f"No pude leer WhatsApp: {exc}"
        )
        return _build_error_payload(status, msg, favorites=favorites)
    finally:
        if conn is not None:
            try:
                conn.close()
            except Exception:
                pass


def check_new_favorite_messages(
    db_path: Path | None = None,
    favorites_path: Path = FAVORITES_PATH,
    seen_path: Path = SEEN_PATH,
) -> list[dict[str, Any]]:
    """Return new incoming messages from favorite contacts since last seen Z_PK / timestamp."""
    fav_cfg = load_favorites_config(favorites_path)
    if not fav_cfg.get("enabled", True):
        return []
    favorites: list[str] = list(fav_cfg.get("favorites") or [])
    if not favorites:
        return []

    resolved_db, loc_status = locate_db(db_path)
    if loc_status != "ok" or resolved_db is None:
        return []

    conn: sqlite3.Connection | None = None
    try:
        conn = _connect_readonly(resolved_db)
        msg_cols = _table_columns(conn, "ZWAMESSAGE")
        sess_cols = _table_columns(conn, "ZWACHATSESSION")
        if "Z_PK" not in msg_cols or "ZCHATSESSION" not in msg_cols or "Z_PK" not in sess_cols:
            return []

        if "ZMESSAGEDATE" in msg_cols:
            max_row = conn.execute(
                "SELECT COALESCE(MAX(Z_PK), 0) AS mpk, COALESCE(MAX(ZMESSAGEDATE), 0) AS mts FROM ZWAMESSAGE"
            ).fetchone()
            current_max_pk = int(max_row["mpk"] or 0) if max_row else 0
            current_max_ts = cocoa_to_unix(max_row["mts"]) if max_row else 0.0
        else:
            max_row = conn.execute("SELECT COALESCE(MAX(Z_PK), 0) AS mpk FROM ZWAMESSAGE").fetchone()
            current_max_pk = int(max_row["mpk"] or 0) if max_row else 0
            current_max_ts = time.time()

        # First run: initialize watermark so we never spam historical messages.
        if not seen_path.is_file():
            _atomic_write_json(seen_path, {"last_pk": current_max_pk, "last_ts": current_max_ts or time.time()})
            return []

        try:
            seen_data = json.loads(seen_path.read_text(encoding="utf-8"))
            last_pk = int(seen_data.get("last_pk", 0))
            last_ts = float(seen_data.get("last_ts", 0.0))
        except Exception:
            _atomic_write_json(seen_path, {"last_pk": current_max_pk, "last_ts": current_max_ts or time.time()})
            return []

        if current_max_pk <= last_pk:
            return []

        media_cols = _table_columns(conn, "ZWAMEDIAITEM")
        has_media_title = bool(media_cols and "Z_PK" in media_cols and "ZMEDIAITEM" in msg_cols and "ZTITLE" in media_cols)
        media_join = "LEFT JOIN ZWAMEDIAITEM mi ON mi.Z_PK = m.ZMEDIAITEM" if has_media_title else ""
        media_expr = "mi.ZTITLE" if has_media_title else "NULL"

        from_me_expr = "COALESCE(m.ZISFROMME, 0)" if "ZISFROMME" in msg_cols else "0"
        text_expr = "m.ZTEXT" if "ZTEXT" in msg_cols else "NULL"
        type_expr = "m.ZMESSAGETYPE" if "ZMESSAGETYPE" in msg_cols else "0"
        date_expr = "m.ZMESSAGEDATE" if "ZMESSAGEDATE" in msg_cols else "0"
        push_expr = "m.ZPUSHNAME" if "ZPUSHNAME" in msg_cols else "NULL"
        jid_expr = "s.ZCONTACTJID" if "ZCONTACTJID" in sess_cols else "''"
        name_expr = "s.ZPARTNERNAME" if "ZPARTNERNAME" in sess_cols else "''"

        real_m_sql = _real_msg_sql("m", msg_cols)
        sql = (
            f"SELECT m.Z_PK AS pk, {text_expr} AS text, {type_expr} AS mtype, "
            f"{date_expr} AS mdate, {push_expr} AS mpush, {media_expr} AS media_title, "
            f"{jid_expr} AS jid, {name_expr} AS partner_name "
            f"FROM ZWAMESSAGE m "
            f"JOIN ZWACHATSESSION s ON s.Z_PK = m.ZCHATSESSION "
            f"{media_join} "
            f"WHERE m.Z_PK > ? AND {from_me_expr} = 0 AND {real_m_sql} "
            f"ORDER BY m.Z_PK ASC LIMIT 50"
        )
        rows = conn.execute(sql, (last_pk,)).fetchall()
        pushnames = _load_pushnames(conn)

        new_last_pk = current_max_pk
        new_last_ts = max(last_ts, current_max_ts)
        if rows:
            max_fetched = max(int(r["pk"]) for r in rows)
            if max_fetched > new_last_pk:
                new_last_pk = max_fetched
        _atomic_write_json(seen_path, {"last_pk": new_last_pk, "last_ts": new_last_ts or time.time()})

        now_ts = time.time()
        min_fresh_ts = max(last_ts - 60.0, now_ts - 900.0) if last_ts > 0 else (now_ts - 900.0)

        latest_by_chat: dict[str, dict[str, Any]] = {}
        order: list[str] = []
        for r in rows:
            jid = str(r["jid"] or "").strip()
            if (
                jid in ("status@broadcast",)
                or jid.endswith("@broadcast")
                or jid.endswith("@newsletter")
                or jid.endswith(".status")
                or jid.endswith("@status")
            ):
                continue
            msg_unix = cocoa_to_unix(r["mdate"])
            # Ignore old backfilled messages injected during multi-device history sync
            if msg_unix > 0 and msg_unix < min_fresh_ts:
                continue
            phone = _extract_phone(jid)
            name = (
                str(r["partner_name"] or "").strip()
                or pushnames.get(jid)
                or str(r["mpush"] or "").strip()
                or _format_phone(phone)
                or ""
            )
            if not name or not is_favorite_name(name, favorites):
                continue
            key = jid or fold_text(name)
            item = {
                "name": name,
                "jid": jid,
                "preview": _safe_preview(r["text"], r["mtype"], r["media_title"], max_len=100),
                "pk": int(r["pk"]),
                "timestamp": int(msg_unix),
            }
            if key not in latest_by_chat:
                order.append(key)
            latest_by_chat[key] = item

        return [latest_by_chat[k] for k in order]
    except Exception:
        return []
    finally:
        if conn is not None:
            try:
                conn.close()
            except Exception:
                pass


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Read-only WhatsApp Desktop fetcher for Sequoia & Ada")
    parser.add_argument("--limit", type=int, default=6, help="Max recent chats to return")
    parser.add_argument("--messages", type=int, default=7, help="Recent messages per chat for hover view")
    parser.add_argument("--force", action="store_true", help="Bypass mtime cache")
    parser.add_argument("--db", default=None, help="Override path to ChatStorage.sqlite")
    parser.add_argument("--fav-toggle", default=None, help="Toggle contact name in favorites")
    parser.add_argument("--fav-add", default=None, help="Add contact name to favorites")
    parser.add_argument("--fav-remove", default=None, help="Remove contact name from favorites")
    parser.add_argument("--fav-list", action="store_true", help="List favorite contacts")
    parser.add_argument("--check-alerts", action="store_true", help="Check new incoming favorite messages")
    args = parser.parse_args(argv)

    db_override = Path(args.db).expanduser() if args.db else None

    if args.fav_toggle is not None:
        is_fav, favs = toggle_favorite(args.fav_toggle)
        print(json.dumps({"ok": True, "name": args.fav_toggle, "is_favorite": is_fav, "favorites": favs}, ensure_ascii=False))
        return 0
    if args.fav_add is not None:
        added, favs = add_favorite(args.fav_add)
        print(json.dumps({"ok": True, "name": args.fav_add, "added": added, "favorites": favs}, ensure_ascii=False))
        return 0
    if args.fav_remove is not None:
        removed, favs = remove_favorite(args.fav_remove)
        print(json.dumps({"ok": True, "name": args.fav_remove, "removed": removed, "favorites": favs}, ensure_ascii=False))
        return 0
    if args.fav_list:
        cfg = load_favorites_config()
        print(json.dumps(cfg, ensure_ascii=False))
        return 0
    if args.check_alerts:
        alerts = check_new_favorite_messages(db_path=db_override)
        print(json.dumps(alerts, ensure_ascii=False))
        return 0

    data = fetch_recent_chats(
        limit=args.limit,
        db_path=db_override,
        force=args.force,
        messages_per_chat=args.messages,
    )
    print(json.dumps(data, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
