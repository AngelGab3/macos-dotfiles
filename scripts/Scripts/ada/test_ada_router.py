#!/usr/bin/env python3
"""Unit tests for ada_router.py (3-level routing, wake-word stripping, TTS sanitizer)."""

from __future__ import annotations

import json
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

import ada_router


def _cp(stdout: str = "", stderr: str = "", returncode: int = 0) -> subprocess.CompletedProcess[str]:
    return subprocess.CompletedProcess(args=[], returncode=returncode, stdout=stdout, stderr=stderr)


class TestWakeWordStripping(unittest.TestCase):
    def test_strips_variants(self) -> None:
        self.assertEqual(ada_router.strip_wake_word("Ada, pon el pomodoro"), "pon el pomodoro")
        self.assertEqual(ada_router.strip_wake_word("Oye Ada qué hora es"), "qué hora es")
        self.assertEqual(ada_router.strip_wake_word("Hola Hada: activa modo lectura"), "activa modo lectura")
        self.assertEqual(ada_router.strip_wake_word("hey ada! sube el volumen"), "sube el volumen")
        self.assertEqual(ada_router.strip_wake_word("Ok Ada"), "")
        self.assertEqual(ada_router.strip_wake_word("Ada"), "")

    def test_does_not_corrupt_non_wake_words(self) -> None:
        self.assertEqual(ada_router.strip_wake_word("nada por ahora"), "nada por ahora")
        self.assertEqual(ada_router.strip_wake_word("cada día estudio"), "cada día estudio")
        self.assertEqual(ada_router.strip_wake_word("dada la integral"), "dada la integral")
        self.assertEqual(ada_router.strip_wake_word("adaptar el código"), "adaptar el código")


class TestSpeechSanitizer(unittest.TestCase):
    def test_strips_markdown_urls_tables_and_code(self) -> None:
        raw = (
            "## Resumen\n"
            "Mira **esto** en `~/Notes/diario/2026-12-26.md` y visita [Docs](https://example.com/docs).\n"
            "También revisa https://github.com/AngelGab3/macos-dotfiles\n"
            "```python\nprint('hi')\n```\n"
            "| Col A | Col B |\n|---|---|\n| 1 | 2 |"
        )
        out = ada_router.sanitize_for_speech(raw, max_chars=650)
        self.assertNotIn("**", out)
        self.assertNotIn("```", out)
        self.assertNotIn("https://", out)
        self.assertNotIn("|", out)
        self.assertIn("Docs", out)
        self.assertIn("el enlace en pantalla", out)
        self.assertIn("Código en pantalla", out)

    def test_strips_file_uris_and_absolute_paths(self) -> None:
        raw = "Edité /Users/vero/Documents/Linux/scripts/Scripts/ada/ada_router.py y file:///Users/vero/Notes/a.md"
        out = ada_router.sanitize_for_speech(raw, max_chars=650)
        self.assertNotIn("/Users/vero", out)
        self.assertNotIn("file://", out)
        self.assertIn("el archivo en pantalla", out)

    def test_truncates_long_text_gracefully(self) -> None:
        long_text = "Esta es una oración larga de prueba. " * 30
        out = ada_router.sanitize_for_speech(long_text, max_chars=180)
        self.assertTrue(out.endswith("Te dejé el resto en pantalla."))
        self.assertLessEqual(len(out), 215)


class TestLevel0Classification(unittest.TestCase):
    def test_trivial_commands_match_level0(self) -> None:
        cases = [
            ("pon el pomodoro", "pomo_toggle"),
            ("estado del pomodoro", "pomo_status"),
            ("salta el pomodoro", "pomo_skip"),
            ("reinicia el pomodoro", "pomo_reset"),
            ("activa el modo lectura", "reading_on"),
            ("desactiva el modo lectura", "reading_off"),
            ("vuelve a color", "reading_off"),
            ("activa el modo lock", "lock_on"),
            ("desbloquea redes sociales", "lock_off"),
            ("sube el volumen", "volume_up"),
            ("súbele al volumen", "volume_up"),
            ("baja el volumen", "volume_down"),
            ("bájale al volumen", "volume_down"),
            ("pon el volumen al 45", "volume_set"),
            ("sube el volumen al 80", "volume_set"),
            ("silencia el audio", "volume_mute"),
            ("quita el silencio", "volume_unmute"),
            ("pausa la música", "yt_toggle"),
            ("pon música", "yt_toggle"),
            ("detén la música", "yt_stop"),
            ("siguiente canción", "yt_next"),
            ("canción anterior", "yt_prev"),
            ("pon música lo-fi study beats", "yt_play_query"),
            ("cambia el wallpaper", "wallpaper_next"),
            ("qué hora es", "time_now"),
            ("qué fecha es hoy", "date_now"),
            ("cuánta batería tengo", "battery_status"),
            ("abre mi nota diaria", "open_daily_note"),
            ("abre el calendario", "open_calendar"),
            ("nueva conversación", "session_reset"),
            ("libera la ram de kandly", "kandly_unload"),
            ("encuentra mis audífonos izquierdo", "audio_find_buds"),
            ("detén el sonido de los audífonos", "audio_find_buds"),
            ("para los audífonos", "audio_find_buds"),
            ("activa el ecualizador", "audio_eq_toggle"),
        ]
        for text, expected in cases:
            with self.subTest(text=text):
                intent = ada_router.match_level0(text)
                self.assertIsNotNone(intent, f"Expected Level 0 for: {text}")
                self.assertEqual(intent.action, expected)

    def test_relative_vs_absolute_volume_and_find_buds_stop(self) -> None:
        up = ada_router.match_level0("sube el volumen 20 por ciento")
        self.assertIsNotNone(up)
        self.assertEqual(up.action, "volume_up")
        self.assertEqual(up.params["delta"], 20)

        down = ada_router.match_level0("baja el volumen 10 por ciento")
        self.assertIsNotNone(down)
        self.assertEqual(down.action, "volume_down")
        self.assertEqual(down.params["delta"], 10)

        abs_set = ada_router.match_level0("sube el volumen al 80")
        self.assertIsNotNone(abs_set)
        self.assertEqual(abs_set.action, "volume_set")
        self.assertEqual(abs_set.params["level"], 80)

        stop_buds = ada_router.match_level0("detén el sonido de los audífonos")
        self.assertIsNotNone(stop_buds)
        self.assertEqual(stop_buds.action, "audio_find_buds")
        self.assertEqual(stop_buds.params["side"], "stop")

    def test_complex_queries_bypass_level0(self) -> None:
        non_l0 = [
            "qué tengo en mi calendario hoy",
            "explica cómo funciona el pomodoro y por qué sirve",
            "activa el pomodoro y revisa mis pendientes de notion",
            "por qué falla el script de volumen en macOS",
            "escribe una nota sobre álgebra diferencial en obsidian",
            "analiza mi último commit en el repositorio",
            "modo profundo: revisa mi configuración de audio",
            "pon en el calendario una junta mañana a las 10",
            "qué es el pomodoro",
            "quién inventó el pomodoro",
            "qué es el ecualizador",
            "cuánto cuesta un ecualizador",
            "qué redes sociales existen",
            "qué es el modo lectura",
            "volumen de cubo 5",
            "pon la canción bohemian rhapsody y súbele al volumen",
            "pon música lo-fi y revisa mi calendario",
        ]
        for text in non_l0:
            with self.subTest(text=text):
                self.assertIsNone(ada_router.match_level0(text), f"Should NOT match L0: {text}")

    def test_volume_clamping(self) -> None:
        intent = ada_router.match_level0("volumen 999")
        self.assertIsNotNone(intent)
        self.assertEqual(intent.params["level"], 100)


class TestLevel2Detection(unittest.TestCase):
    def test_voice_triggers(self) -> None:
        is_deep, cleaned = ada_router.detect_level2("modo profundo: compara estos dos teoremas")
        self.assertTrue(is_deep)
        self.assertEqual(cleaned, "compara estos dos teoremas")

        is_deep2, cleaned2 = ada_router.detect_level2("profundiza")
        self.assertTrue(is_deep2)
        self.assertIn("Profundiza", cleaned2)

        is_deep3, _ = ada_router.detect_level2("usa neon para analizar el diff")
        self.assertTrue(is_deep3)

        is_deep4, _ = ada_router.detect_level2("qué hora es en Tokio")
        self.assertFalse(is_deep4)


class TestEndToEndRoutingMocked(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.session_path = Path(self.tmp.name) / "session.json"
        self.cfg = dict(ada_router.DEFAULT_CONFIG)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_empty_input_returns_error(self) -> None:
        res = ada_router.route_query("Ada", cfg=self.cfg, session_path=self.session_path)
        self.assertFalse(res["ok"])
        self.assertEqual(res["error"], "empty_query")

    def test_level0_youtube_search_and_play(self) -> None:
        calls: list[list[str]] = []
        http_calls: list[tuple[str, dict]] = []

        def fake_runner(args, **kwargs):
            calls.append(args)
            return _cp("")

        def fake_http(url, body, timeout):
            http_calls.append((url, body))
            if url.endswith("/api/search"):
                return {
                    "mode": "results",
                    "results": [{"id": "abc", "url": "https://yt/abc", "title": "Chopin Nocturne", "channel": "Classical", "duration": 250}],
                }
            return {"ok": True}

        res = ada_router.route_query(
            "Oye Ada, pon música Chopin Nocturne",
            cfg=self.cfg,
            session_path=self.session_path,
            runner=fake_runner,
            http_post=fake_http,
        )
        self.assertTrue(res["ok"])
        self.assertEqual(res["tier"], 0)
        self.assertEqual(res["action"], "yt_play_query")
        self.assertIn("Chopin Nocturne", res["spoken_text"])
        self.assertEqual(len(http_calls), 2)
        self.assertTrue(http_calls[1][0].endswith("/api/play"))

    def test_level1_then_level2_resume_and_fallback(self) -> None:
        recorded_cmds: list[list[str]] = []

        def fake_runner(args, **kwargs):
            recorded_cmds.append(list(args))
            if args[1:3] == ["server", "status"]:
                return _cp("Status: running\n")
            if "--model" in args:
                model = args[args.index("--model") + 1]
                if model == "gemini-4-hydrogen-low":
                    return _cp(json.dumps({
                        "conversation_id": "conv-123",
                        "status": "SUCCESS",
                        "response": "Tienes dos juntas hoy.",
                        "duration_seconds": 2.4,
                    }))
                if model == "gemini-pro-orchestrator-neon":
                    return _cp("", stderr="model unavailable", returncode=1)
                if model == "gemini-4-neon-high":
                    return _cp(json.dumps({
                        "conversation_id": "conv-123",
                        "status": "SUCCESS",
                        "response": "Análisis profundo listo con **detalle**.",
                        "duration_seconds": 8.1,
                    }))
            return _cp("")

        # Turn 1: Level 1
        r1 = ada_router.route_query(
            "Ada, qué tengo en mi calendario hoy",
            cfg=self.cfg,
            session_path=self.session_path,
            runner=fake_runner,
        )
        self.assertTrue(r1["ok"])
        self.assertEqual(r1["tier"], 1)
        self.assertEqual(r1["model"], "gemini-4-hydrogen-low")
        self.assertEqual(r1["conversation_id"], "conv-123")

        # Turn 2: Escalate to Level 2 (should pass --resume conv-123 and fall back from orchestrator to neon-high)
        r2 = ada_router.route_query(
            "modo profundo: reorganiza mi agenda de hoy",
            cfg=self.cfg,
            session_path=self.session_path,
            runner=fake_runner,
        )
        self.assertTrue(r2["ok"])
        self.assertEqual(r2["tier"], 2)
        self.assertEqual(r2["model"], "gemini-4-neon-high")
        self.assertNotIn("**", r2["spoken_text"])

        # Verify --resume conv-123 was passed to Level 2
        l2_cmds = [c for c in recorded_cmds if "gemini-4-neon-high" in c]
        self.assertEqual(len(l2_cmds), 1)
        self.assertIn("--resume", l2_cmds[0])
        self.assertIn("conv-123", l2_cmds[0])
        # Verify --server is NOT passed with -p (known agy constraint!)
        self.assertNotIn("--server", l2_cmds[0])

    def test_expired_session_starts_fresh(self) -> None:
        self.session_path.write_text(
            json.dumps({"conversation_id": "old-conv", "updated_at": time.time() - 5000}),
            encoding="utf-8",
        )
        recorded_cmds: list[list[str]] = []

        def fake_runner(args, **kwargs):
            recorded_cmds.append(list(args))
            if args[1:3] == ["server", "status"]:
                return _cp("Status: running\n")
            return _cp(json.dumps({"conversation_id": "fresh-conv", "response": "Hola."}))

        res = ada_router.route_query(
            "cuéntame algo breve",
            cfg=self.cfg,
            session_path=self.session_path,
            runner=fake_runner,
        )
        self.assertTrue(res["ok"])
        self.assertEqual(res["conversation_id"], "fresh-conv")
        agy_cmds = [c for c in recorded_cmds if "-p" in c]
        self.assertNotIn("--resume", agy_cmds[0])

    def test_stale_resume_recovers_with_fresh_conversation(self) -> None:
        self.session_path.write_text(
            json.dumps({"conversation_id": "stale-conv-999", "updated_at": time.time()}),
            encoding="utf-8",
        )
        recorded_cmds: list[list[str]] = []

        def fake_runner(args, **kwargs):
            recorded_cmds.append(list(args))
            if args[1:3] == ["server", "status"]:
                return _cp("Status: running\n")
            if "--resume" in args:
                return _cp(
                    json.dumps({
                        "conversation_id": "stale-conv-999",
                        "status": "ERROR",
                        "response": "",
                        "error": 'conversation "stale-conv-999" not found',
                    }),
                    stderr='error: conversation "stale-conv-999" not found',
                    returncode=1,
                )
            return _cp(json.dumps({"conversation_id": "recovered-conv", "status": "SUCCESS", "response": "Hola de nuevo."}))

        res = ada_router.route_query(
            "cuéntame un dato curioso",
            cfg=self.cfg,
            session_path=self.session_path,
            runner=fake_runner,
        )
        self.assertTrue(res["ok"])
        self.assertEqual(res["conversation_id"], "recovered-conv")
        self.assertEqual(res["display_text"], "Hola de nuevo.")
        agy_cmds = [c for c in recorded_cmds if "-p" in c]
        self.assertEqual(len(agy_cmds), 2)
        self.assertIn("--resume", agy_cmds[0])
        self.assertNotIn("--resume", agy_cmds[1])

    def test_new_session_empty_query_succeeds_cleanly(self) -> None:
        self.session_path.write_text(json.dumps({"conversation_id": "abc", "updated_at": time.time()}), encoding="utf-8")
        res = ada_router.route_query("", new_session=True, cfg=self.cfg, session_path=self.session_path)
        self.assertTrue(res["ok"])
        self.assertEqual(res["action"], "session_reset")
        self.assertFalse(self.session_path.exists())

    def test_level0_yt_play_failure_reported(self) -> None:
        def fake_runner(args, **kwargs):
            return _cp("")

        def fake_http(url, body, timeout):
            if url.endswith("/api/search"):
                return {"mode": "results", "results": [{"id": "1", "url": "https://yt/1", "title": "Song"}]}
            return None  # /api/play failed

        res = ada_router.route_query(
            "pon música Song",
            cfg=self.cfg,
            session_path=self.session_path,
            runner=fake_runner,
            http_post=fake_http,
        )
        self.assertTrue(res["ok"])
        self.assertIn("no pude iniciar", res["display_text"].lower())

    def test_level0_timeout_handled_without_crash(self) -> None:
        def timeout_runner(args, **kwargs):
            raise subprocess.TimeoutExpired(cmd=args, timeout=5.0)

        res = ada_router.route_query(
            "cuánta batería tengo",
            cfg=self.cfg,
            session_path=self.session_path,
            runner=timeout_runner,
        )
        self.assertFalse(res["ok"])
        self.assertEqual(res["error"], "local_timeout")


class TestWarmAgySession(unittest.TestCase):
    def test_streams_deltas_and_saves_session(self) -> None:
        import io
        import tempfile

        with tempfile.TemporaryDirectory() as td:
            sp = Path(td) / "session.json"
            written: list[str] = []

            class FakeStdin:
                def write(self, data: str) -> int:
                    written.append(data)
                    return len(data)

                def flush(self) -> None:
                    pass

                def close(self) -> None:
                    pass

            lines = [
                json.dumps({"event": "init", "conversation_id": "warm-001"}) + "\n",
                json.dumps({"event": "step_update", "step_update": {"step_type": "user_input", "state": "DONE"}}) + "\n",
                json.dumps({"event": "step_update", "step_update": {"step_type": "search_web", "state": "ACTIVE"}}) + "\n",
                json.dumps({"event": "step_update", "step_update": {"step_type": "agent_response", "state": "ACTIVE", "text_delta": "Hola "}}) + "\n",
                json.dumps({"event": "step_update", "step_update": {"step_type": "agent_response", "state": "DONE", "text_delta": "mundo."}}) + "\n",
                json.dumps({"event": "result", "result": {"conversation_id": "warm-001", "status": "SUCCESS", "response": "Hola mundo."}}) + "\n",
            ]

            class FakeProc:
                def __init__(self, *args, **kwargs):
                    self.pid = 99999
                    self.stdin = FakeStdin()
                    self.stdout = io.StringIO("".join(lines))
                    self.stderr = None

                def poll(self):
                    return None

                def wait(self, timeout=None):
                    return 0

                def terminate(self):
                    pass

                def kill(self):
                    pass

            sess = ada_router.WarmAgySession(
                {"agy_bin": "agy", "level1_model": "gemini-4-hydrogen-low", "agent": "ada", "session_ttl_seconds": 900},
                session_path=sp,
                popen_fn=FakeProc,
            )
            deltas: list[str] = []
            statuses: list[str] = []
            ok, text, conv_id, err = sess.ask(
                "saluda",
                on_delta=deltas.append,
                on_status=statuses.append,
                timeout=5.0,
            )
            self.assertTrue(ok, err)
            self.assertEqual(text, "Hola mundo.")
            self.assertEqual(conv_id, "warm-001")
            self.assertEqual(deltas, ["Hola ", "Hola mundo."])
            self.assertEqual(statuses, ["Ejecutando search_web…"])
            self.assertIn('"event": "user"', written[0])
            self.assertIn("[ADA_VOICE] saluda", written[0])
            saved = json.loads(sp.read_text(encoding="utf-8"))
            self.assertEqual(saved["conversation_id"], "warm-001")


if __name__ == "__main__":
    unittest.main()
