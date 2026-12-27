#!/usr/bin/env python3
"""Unit tests for fetch_whatsapp.py (CoreData schema, cache, favorites, alert watermark)."""

from __future__ import annotations

import json
import sqlite3
import tempfile
import time
import unittest
from pathlib import Path

import fetch_whatsapp as fw


def _create_mock_whatsapp_db(path: Path) -> None:
    conn = sqlite3.connect(str(path))
    cur = conn.cursor()
    cur.execute(
        """
        CREATE TABLE ZWACHATSESSION (
            Z_PK INTEGER PRIMARY KEY,
            ZCONTACTJID TEXT,
            ZPARTNERNAME TEXT,
            ZUNREADCOUNT INTEGER,
            ZLASTMESSAGEDATE REAL,
            ZLASTMESSAGE INTEGER,
            ZARCHIVED INTEGER,
            ZREMOVED INTEGER,
            ZHIDDEN INTEGER,
            ZSESSIONTYPE INTEGER
        )
        """
    )
    cur.execute(
        """
        CREATE TABLE ZWAMESSAGE (
            Z_PK INTEGER PRIMARY KEY,
            ZCHATSESSION INTEGER,
            ZTEXT TEXT,
            ZISFROMME INTEGER,
            ZMESSAGETYPE INTEGER,
            ZMESSAGEDATE REAL,
            ZPUSHNAME TEXT,
            ZMEDIAITEM INTEGER
        )
        """
    )
    cur.execute(
        """
        CREATE TABLE ZWAMEDIAITEM (
            Z_PK INTEGER PRIMARY KEY,
            ZTITLE TEXT
        )
        """
    )
    now_cocoa = time.time() - fw.COCOA_EPOCH_OFFSET

    # Media caption
    cur.execute("INSERT INTO ZWAMEDIAITEM (Z_PK, ZTITLE) VALUES (10, 'Foto del pizarrón')")

    # Chats: 1 Mamá (unread=2, recent), 2 Juan (group=False, from_me), 3 Física (group),
    # 4 Archived (excluded), 5 status@broadcast (excluded), 6 Newsletter (excluded)
    cur.executemany(
        "INSERT INTO ZWACHATSESSION VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        [
            (1, "5215511112222@s.whatsapp.net", "Mamá", 2, now_cocoa - 120, 101, 0, 0, 0, 0),
            (2, "5215533334444@s.whatsapp.net", "Juan Pérez", 0, now_cocoa - 300, 102, 0, 0, 0, 0),
            (3, "1203630000@g.us", "Grupo Física", 1, now_cocoa - 600, 103, 0, 0, 0, 1),
            (4, "5215555556666@s.whatsapp.net", "Archivado", 5, now_cocoa - 10, 104, 1, 0, 0, 0),
            (5, "status@broadcast", "Estados", 0, now_cocoa - 5, 105, 0, 0, 0, 0),
            (6, "99999@newsletter", "Canal", 3, now_cocoa - 3, 106, 0, 0, 0, 0),
        ],
    )
    cur.executemany(
        "INSERT INTO ZWAMESSAGE VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        [
            (101, 1, "¿Ya llegaste a casa?", 0, 0, now_cocoa - 120, None, None),
            (102, 2, "Te mando los apuntes", 1, 0, now_cocoa - 300, None, None),
            (103, 3, None, 0, 1, now_cocoa - 600, "Ana", 10),
            (104, 4, "No debería verse", 0, 0, now_cocoa - 10, None, None),
            (105, 5, "Estado", 0, 0, now_cocoa - 5, None, None),
            (106, 6, "Noticia", 0, 0, now_cocoa - 3, None, None),
        ],
    )
    conn.commit()
    conn.close()


class TestFetchWhatsApp(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.db_path = self.root / "ChatStorage.sqlite"
        self.fav_path = self.root / "favorites.json"
        self.seen_path = self.root / "seen.json"
        self.cache_path = self.root / "cache.json"
        _create_mock_whatsapp_db(self.db_path)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_favorites_crud_accent_insensitive(self) -> None:
        added, favs = fw.add_favorite("Mamá", path=self.fav_path, cache_path=self.cache_path)
        self.assertTrue(added)
        self.assertEqual(favs, ["Mamá"])

        added_dup, favs = fw.add_favorite("mama", path=self.fav_path, cache_path=self.cache_path)
        self.assertFalse(added_dup)
        self.assertEqual(len(favs), 1)

        is_now, favs = fw.toggle_favorite("Juan Pérez", path=self.fav_path, cache_path=self.cache_path)
        self.assertTrue(is_now)
        self.assertEqual(len(favs), 2)

        self.assertTrue(fw.is_favorite_name("mama", favs))
        self.assertTrue(fw.is_favorite_name("Juan", favs))
        self.assertFalse(fw.is_favorite_name("Desconocido", favs))

        removed, favs = fw.remove_favorite("mama", path=self.fav_path, cache_path=self.cache_path)
        self.assertTrue(removed)
        self.assertEqual(favs, ["Juan Pérez"])

        is_now2, favs = fw.toggle_favorite("juan perez", path=self.fav_path, cache_path=self.cache_path)
        self.assertFalse(is_now2)
        self.assertEqual(favs, [])

    def test_fetch_recent_chats_filters_orders_and_caches(self) -> None:
        fw.add_favorite("Mamá", path=self.fav_path, cache_path=self.cache_path)
        data = fw.fetch_recent_chats(
            limit=6,
            db_path=self.db_path,
            favorites_path=self.fav_path,
            cache_path=self.cache_path,
        )
        self.assertEqual(data["status"], "ok")
        self.assertEqual(data["unread_total"], 3)
        names = [c["name"] for c in data["chats"]]
        self.assertEqual(names, ["Mamá", "Juan Pérez", "Grupo Física"])
        self.assertTrue(data["chats"][0]["is_favorite"])
        self.assertEqual(data["chats"][0]["unread"], 2)
        self.assertEqual(data["chats"][0]["initials"], "MA")
        self.assertTrue(data["chats"][1]["from_me"])
        self.assertEqual(data["chats"][2]["preview"], "Foto del pizarrón")
        self.assertTrue(data["chats"][2]["is_group"])
        self.assertTrue(self.cache_path.is_file())

        # Cache hit should return identical chats
        data_cached = fw.fetch_recent_chats(
            limit=6,
            db_path=self.db_path,
            favorites_path=self.fav_path,
            cache_path=self.cache_path,
        )
        self.assertEqual(data_cached["status"], "ok")
        self.assertEqual([c["name"] for c in data_cached["chats"]], names)

    def test_check_new_favorite_messages_watermark_and_alerts(self) -> None:
        fw.add_favorite("Mamá", path=self.fav_path, cache_path=self.cache_path)

        # First run initializes watermark -> no spam
        first = fw.check_new_favorite_messages(
            db_path=self.db_path,
            favorites_path=self.fav_path,
            seen_path=self.seen_path,
        )
        self.assertEqual(first, [])
        self.assertTrue(self.seen_path.is_file())
        self.assertEqual(json.loads(self.seen_path.read_text(encoding="utf-8"))["last_pk"], 106)

        # Insert: non-favorite incoming, favorite outgoing, favorite incoming (2 msgs deduped)
        conn = sqlite3.connect(str(self.db_path))
        now_cocoa = time.time() - fw.COCOA_EPOCH_OFFSET
        conn.executemany(
            "INSERT INTO ZWAMESSAGE VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            [
                (107, 2, "Hola soy Juan", 0, 0, now_cocoa, None, None),
                (108, 1, "Ya voy para allá", 1, 0, now_cocoa, None, None),
                (109, 1, "Trae pan", 0, 0, now_cocoa, None, None),
                (110, 1, "Y leche", 0, 0, now_cocoa + 1, None, None),
            ],
        )
        conn.commit()
        conn.close()

        alerts = fw.check_new_favorite_messages(
            db_path=self.db_path,
            favorites_path=self.fav_path,
            seen_path=self.seen_path,
        )
        self.assertEqual(len(alerts), 1)
        self.assertEqual(alerts[0]["name"], "Mamá")
        self.assertEqual(alerts[0]["preview"], "Y leche")
        self.assertEqual(alerts[0]["pk"], 110)

        # Subsequent call with no new messages returns []
        none_left = fw.check_new_favorite_messages(
            db_path=self.db_path,
            favorites_path=self.fav_path,
            seen_path=self.seen_path,
        )
        self.assertEqual(none_left, [])

    def test_missing_db_returns_not_signed_in(self) -> None:
        missing = self.root / "does_not_exist.sqlite"
        data = fw.fetch_recent_chats(
            db_path=missing,
            favorites_path=self.fav_path,
            cache_path=self.cache_path,
        )
        self.assertEqual(data["status"], "not_signed_in")

    def test_catalyst_quirks_statuses_timestamps_hex_and_initials(self) -> None:
        self.assertEqual(fw.extract_initials("Mamá <3"), "MA")
        self.assertEqual(fw.extract_initials("Otoño 2026"), "OT")

        conn = sqlite3.connect(str(self.db_path))
        now_cocoa = time.time() - fw.COCOA_EPOCH_OFFSET
        conn.execute("INSERT INTO ZWAMEDIAITEM (Z_PK, ZTITLE) VALUES (20, '3A9CE653433E973FA391')")
        # Status entry (@lid.status) with unread count must be excluded from chats & unread_total
        conn.execute(
            "INSERT INTO ZWACHATSESSION VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (7, "222131497480373@lid.status", "Rosh", 21, now_cocoa + 50, 111, 0, 0, 0, 0),
        )
        conn.execute(
            "INSERT INTO ZWAMESSAGE VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            (111, 7, "Estado foto", 0, 1, now_cocoa + 50, None, None),
        )
        # Pinned chat with huge sentinel ZLASTMESSAGEDATE and hex media title
        conn.execute(
            "INSERT INTO ZWACHATSESSION VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (8, "5215599998888@s.whatsapp.net", "Mamá <3", 0, 221718575000, 112, 0, 0, 0, 0),
        )
        conn.execute(
            "INSERT INTO ZWAMESSAGE VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            (112, 8, None, 0, 1, now_cocoa - 30, None, 20),
        )
        conn.commit()
        conn.close()

        data = fw.fetch_recent_chats(
            limit=6,
            db_path=self.db_path,
            favorites_path=self.fav_path,
            cache_path=self.cache_path,
            force=True,
        )
        self.assertEqual(data["status"], "ok")
        # unread_total stays 3 (2 from Mamá + 1 from Grupo Física), NOT 24
        self.assertEqual(data["unread_total"], 3)
        jids = [c["jid"] for c in data["chats"]]
        self.assertNotIn("222131497480373@lid.status", jids)
        pinned = next(c for c in data["chats"] if c["jid"] == "5215599998888@s.whatsapp.net")
        self.assertEqual(pinned["time_label"], "ahora")
        self.assertEqual(pinned["preview"], "Foto")
        self.assertEqual(pinned["initials"], "MA")
        # Real message timestamp (-30s) should sort first, AND pinned chat sorts first too
        self.assertEqual(data["chats"][0]["jid"], "5215599998888@s.whatsapp.net")
        self.assertTrue(data["chats"][0]["is_pinned"])

    def test_backfill_higher_pk_does_not_override_newer_message(self) -> None:
        conn = sqlite3.connect(str(self.db_path))
        now_cocoa = time.time() - fw.COCOA_EPOCH_OFFSET
        # Chat 10: real recent message at -10s with LOW pk=130, backfilled old message at -36000s with HIGH pk=999
        conn.execute(
            "INSERT INTO ZWACHATSESSION VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (10, "5215577776666@s.whatsapp.net", "Rosh", 1, now_cocoa - 10, 999, 0, 0, 0, 0),
        )
        conn.executemany(
            "INSERT INTO ZWAMESSAGE VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            [
                (130, 10, "Mensaje de hoy", 0, 0, now_cocoa - 10, None, None),
                (999, 10, "Mensaje viejo de backfill", 0, 0, now_cocoa - 36000, None, None),
            ],
        )
        conn.commit()
        conn.close()

        data = fw.fetch_recent_chats(
            limit=6,
            db_path=self.db_path,
            favorites_path=self.fav_path,
            cache_path=self.cache_path,
            force=True,
        )
        rosh = next(c for c in data["chats"] if c["name"] == "Rosh")
        self.assertEqual(rosh["preview"], "Mensaje de hoy")
        self.assertEqual(rosh["time_label"], "ahora")
        # Chronological order: old backfill first, today's message last
        self.assertEqual([m["text"] for m in rosh["messages"]], ["Mensaje viejo de backfill", "Mensaje de hoy"])

    def test_avatar_extraction_and_group_senders(self) -> None:
        # Place a tiny valid PNG inside temp Media/Profile/ matching Grupo Física JID prefix
        prof_dir = self.root / "Media" / "Profile"
        prof_dir.mkdir(parents=True, exist_ok=True)
        tiny_png = (
            b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01"
            b"\x08\x06\x00\x00\x00\x1f\x15c4\x00\x00\x00\rIDATx\x9cc`\x00\x00"
            b"\x00\x02\x00\x01H\xaf\xa4q\x00\x00\x00\x00IEND\xaeB`\x82"
        )
        (prof_dir / "1203630000-1700000.png").write_bytes(tiny_png)

        avatar_cache = self.root / "avatar_cache"
        data = fw.fetch_recent_chats(
            limit=6,
            db_path=self.db_path,
            favorites_path=self.fav_path,
            cache_path=self.cache_path,
            avatar_cache_dir=avatar_cache,
            force=True,
        )
        grupo = next(c for c in data["chats"] if c["name"] == "Grupo Física")
        self.assertTrue(grupo["avatar"].startswith("data:image/png;base64,"))
        self.assertEqual(grupo["messages"][-1]["sender"], "Ana")
        self.assertEqual(grupo["messages"][-1]["text"], "Foto del pizarrón")

    def test_alert_watcher_ignores_backfilled_old_messages(self) -> None:
        fw.add_favorite("Mamá", path=self.fav_path, cache_path=self.cache_path)
        self.assertEqual(
            fw.check_new_favorite_messages(
                db_path=self.db_path,
                favorites_path=self.fav_path,
                seen_path=self.seen_path,
            ),
            [],
        )
        conn = sqlite3.connect(str(self.db_path))
        old_cocoa = time.time() - fw.COCOA_EPOCH_OFFSET - 86400 * 3
        conn.execute(
            "INSERT INTO ZWAMESSAGE VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            (500, 1, "Viejo backfill", 0, 0, old_cocoa, None, None),
        )
        conn.commit()
        conn.close()

        alerts = fw.check_new_favorite_messages(
            db_path=self.db_path,
            favorites_path=self.fav_path,
            seen_path=self.seen_path,
        )
        self.assertEqual(alerts, [])

    def test_ignores_history_sync_and_system_stub_messages(self) -> None:
        fw.add_favorite("Mamá", path=self.fav_path, cache_path=self.cache_path)
        # Initialize watermark before inserting stubs
        self.assertEqual(
            fw.check_new_favorite_messages(
                db_path=self.db_path,
                favorites_path=self.fav_path,
                seen_path=self.seen_path,
            ),
            [],
        )

        conn = sqlite3.connect(str(self.db_path))
        now_cocoa = time.time() - fw.COCOA_EPOCH_OFFSET
        # Chat with ONLY an empty system stub (type 6, newest timestamp)
        conn.execute(
            "INSERT INTO ZWACHATSESSION VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (9, "5215500001111@s.whatsapp.net", "Stub Only", 0, now_cocoa, 120, 0, 0, 0, 0),
        )
        conn.execute(
            "INSERT INTO ZWAMESSAGE VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            (120, 9, None, 0, 6, now_cocoa, None, None),
        )
        # Existing chat (Mamá, pk=1) gets a newer empty type-6 stub; must keep real text & timestamp
        conn.execute(
            "INSERT INTO ZWAMESSAGE VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            (121, 1, None, 0, 6, now_cocoa + 5, None, None),
        )
        conn.execute("UPDATE ZWACHATSESSION SET ZLASTMESSAGE = 121, ZLASTMESSAGEDATE = ? WHERE Z_PK = 1", (now_cocoa + 5,))
        conn.commit()
        conn.close()

        # Alert watcher must ignore incoming type-6 system stub for favorite contact
        alerts = fw.check_new_favorite_messages(
            db_path=self.db_path,
            favorites_path=self.fav_path,
            seen_path=self.seen_path,
        )
        self.assertEqual(alerts, [])

        data = fw.fetch_recent_chats(
            limit=6,
            db_path=self.db_path,
            favorites_path=self.fav_path,
            cache_path=self.cache_path,
            force=True,
        )
        names = [c["name"] for c in data["chats"]]
        # Real-message chats come before stub-only chat
        self.assertLess(names.index("Mamá"), names.index("Stub Only"))
        mama = next(c for c in data["chats"] if c["name"] == "Mamá")
        self.assertEqual(mama["preview"], "¿Ya llegaste a casa?")
        self.assertEqual(mama["time_label"], "2m")


if __name__ == "__main__":
    unittest.main()
