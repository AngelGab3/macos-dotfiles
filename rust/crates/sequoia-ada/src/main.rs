//! `sequoia-ada` — Native arm64 3-Level Model Router & Worker for Ada.
//!
//! Drop-in replacement for `~/Scripts/ada/ada_router.py` with identical CLI flags
//! and NDJSON worker protocol, shrinking resident RAM from ~25–30 MB to ~3–6 MB.

mod classify;
mod exec;
mod whatsapp_watch;
mod worker;

use classify::{detect_level2, match_level0, strip_wake_word};
use exec::{clear_session, load_config, load_session, route_query, run_cmd_timeout, session_path_default};
use serde_json::json;
use std::env;
use std::io::{self, IsTerminal, Read};
use std::process;
use worker::run_worker_loop;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut force_deep = false;
    let mut force_tier: Option<i64> = None;
    let mut new_session = false;
    let mut escalate_last = false;
    let mut as_json = false;
    let mut worker_mode = false;
    let mut status_mode = false;
    let mut classify_only = false;
    let mut query_parts: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--deep" => force_deep = true,
            "--tier" => {
                if let Some(v) = args.get(i + 1) {
                    force_tier = v.parse::<i64>().ok().filter(|t| (0..=2).contains(t));
                    i += 1;
                }
            }
            "--new-session" | "--reset" => new_session = true,
            "--escalate" => escalate_last = true,
            "--json" => as_json = true,
            "--worker" => worker_mode = true,
            "--status" => status_mode = true,
            "--classify-only" => classify_only = true,
            "-h" | "--help" => {
                println!(
                    "Usage: sequoia-ada [--worker|--status|--classify-only|--deep|--tier 0|1|2|--reset|--escalate|--json] [query...]"
                );
                return;
            }
            other => query_parts.push(other.to_string()),
        }
        i += 1;
    }

    let cfg = load_config();
    let sess_path = session_path_default();

    if worker_mode {
        let code = run_worker_loop(cfg, &sess_path);
        process::exit(code);
    }

    if status_mode {
        let running = matches!(
            run_cmd_timeout(&[cfg.agy_bin.as_str(), "server", "status"], 6.0, None),
            Ok(r) if r.status == 0 && r.stdout.contains("Status: running")
        );
        let sess = load_session(&sess_path, cfg.session_ttl_seconds);
        let info = json!({
            "backend": "rust",
            "agy_server_running": running,
            "session": sess,
            "models": {
                "level1": cfg.level1_model,
                "level2": cfg.level2_model,
                "level2_fallback": cfg.level2_fallback_model,
            }
        });
        println!("{}", serde_json::to_string_pretty(&info).unwrap_or_default());
        return;
    }

    if new_session && query_parts.is_empty() && !escalate_last {
        clear_session(&sess_path);
        let out = json!({
            "ok": true,
            "tier": 0,
            "model": "local",
            "conversation_id": serde_json::Value::Null,
            "display_text": "Conversación reiniciada.",
            "spoken_text": "Conversación reiniciada.",
            "elapsed_seconds": 0.0,
        });
        if as_json {
            println!("{}", out);
        } else {
            println!("Conversación reiniciada.");
        }
        return;
    }

    let mut query_str = query_parts.join(" ").trim().to_string();
    if query_str.is_empty() && !escalate_last && !io::stdin().is_terminal() {
        let mut buf = String::new();
        if io::stdin().read_to_string(&mut buf).is_ok() {
            query_str = buf.trim().to_string();
        }
    }

    if classify_only {
        let cleaned = strip_wake_word(&query_str);
        let (is_deep, deep_p) = detect_level2(&cleaned, force_deep || force_tier == Some(2));
        let l0 = if is_deep || force_tier == Some(1) || force_tier == Some(2) {
            None
        } else {
            match_level0(&cleaned)
        };
        let res = if let Some(intent) = l0 {
            json!({
                "tier": 0,
                "action": intent.action,
                "params": intent.params,
                "cleaned": cleaned,
            })
        } else if is_deep || force_tier == Some(2) {
            json!({
                "tier": 2,
                "model": cfg.level2_model,
                "cleaned": deep_p,
            })
        } else {
            json!({
                "tier": 1,
                "model": cfg.level1_model,
                "cleaned": cleaned,
            })
        };
        println!("{}", res);
        return;
    }

    let result = route_query(
        &query_str,
        force_deep,
        force_tier,
        new_session,
        escalate_last,
        &cfg,
        &sess_path,
    );
    if as_json {
        println!("{}", result);
    } else {
        println!(
            "{}",
            result
                .get("display_text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
        );
    }
    let ok = result.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    if !ok {
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::classify::*;
    use super::exec::*;
    use super::whatsapp_watch::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("sequoia_ada_test_{}_{}", tag, ns));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn test_wake_word_stripping() {
        assert_eq!(strip_wake_word("Ada, pon el pomodoro"), "pon el pomodoro");
        assert_eq!(strip_wake_word("Oye Ada qué hora es"), "qué hora es");
        assert_eq!(strip_wake_word("Hola Hada: activa modo lectura"), "activa modo lectura");
        assert_eq!(strip_wake_word("hey ada! sube el volumen"), "sube el volumen");
        assert_eq!(strip_wake_word("Ok Ada"), "");
        assert_eq!(strip_wake_word("nada por ahora"), "nada por ahora");
        assert_eq!(strip_wake_word("cada día estudio"), "cada día estudio");
        assert_eq!(strip_wake_word("dada la integral"), "dada la integral");
        assert_eq!(strip_wake_word("adaptar el código"), "adaptar el código");
    }

    #[test]
    fn test_speech_sanitizer() {
        let raw = "## Resumen\nMira **esto** en `~/Notes/diario/2026-12-26.md` y visita [Docs](https://example.com/docs).\nTambién revisa https://github.com/AngelGab3/macos-dotfiles\n```python\nprint('hi')\n```\n| Col A | Col B |\n|---|---|\n| 1 | 2 |";
        let out = sanitize_for_speech(raw, 650);
        assert!(!out.contains("**"));
        assert!(!out.contains("```"));
        assert!(!out.contains("https://"));
        assert!(!out.contains('|'));
        assert!(out.contains("Docs"));
        assert!(out.contains("el enlace en pantalla"));
        assert!(out.contains("Código en pantalla"));

        let long_text = "Esta es una oración larga de prueba. ".repeat(30);
        let trunc = sanitize_for_speech(&long_text, 180);
        assert!(trunc.ends_with("Te dejé el resto en pantalla."));
        assert!(trunc.chars().count() <= 215);
    }

    #[test]
    fn test_level2_detection() {
        let (is_d, cleaned) = detect_level2("modo profundo: compara estos dos teoremas", false);
        assert!(is_d);
        assert_eq!(cleaned, "compara estos dos teoremas");

        let (is_d2, cleaned2) = detect_level2("profundiza", false);
        assert!(is_d2);
        assert!(cleaned2.contains("Profundiza"));

        let (is_d3, _) = detect_level2("usa neon para analizar el diff", false);
        assert!(is_d3);

        let (is_d4, _) = detect_level2("qué hora es en Tokio", false);
        assert!(!is_d4);
    }

    #[test]
    fn test_level0_classifications_and_guards() {
        let cases = [
            ("pon el pomodoro", "pomo_toggle"),
            ("estado del pomodoro", "pomo_status"),
            ("activa el modo lectura", "reading_on"),
            ("desactiva el modo lectura", "reading_off"),
            ("modo lectura", "reading_toggle"),
            ("modo estudio", "routine"),
            ("termina el modo estudio", "routine"),
            ("workspace tres", "aerospace_workspace"),
            ("ve al escritorio 2", "aerospace_workspace"),
            ("conecta mis audífonos", "bt_connect"),
            ("desconecta mis moto buds", "bt_disconnect"),
            ("pon el ecualizador en estudio", "audio_eq_preset"),
            ("activa el ecualizador", "audio_eq_toggle"),
            ("sube el volumen 20 por ciento", "volume_up"),
            ("sube el volumen al 80", "volume_set"),
            ("pon música lo-fi study beats", "yt_play_query"),
            ("detén el sonido de los audífonos", "audio_find_buds"),
            ("todo bien", "health_check"),
            ("abre geometría y física", "open_geometry"),
            ("abre el piano", "open_piano"),
            ("tengo mensajes de whatsapp", "wa_unread"),
            ("qué me escribió Mamá", "wa_last_from"),
            ("abre whatsapp con Juan", "wa_open"),
            ("avísame cuando me escriba Mamá", "wa_fav_add"),
            ("ya no me avises de Mamá", "wa_fav_remove"),
            ("mis favoritos de whatsapp", "wa_fav_list"),
            ("léelo", "wa_read_pending"),
        ];
        for (txt, expected) in cases {
            let intent = match_level0(txt).unwrap_or_else(|| panic!("expected L0 for: {}", txt));
            assert_eq!(intent.action, expected, "for query: {}", txt);
        }

        let mem = match_level0("recuerda que prefiero lofi japonés.").unwrap();
        assert_eq!(mem.action, "memory_add");
        assert_eq!(mem.params["text"], "prefiero lofi japonés");

        let clamp = match_level0("volumen 999").unwrap();
        assert_eq!(clamp.params["level"], 100);

        let non_l0 = [
            "qué tengo en mi calendario hoy",
            "explica cómo funciona el pomodoro y por qué sirve",
            "qué es un tensor",
            "recuérdame llamar a mamá",
            "redacta un mensaje para whatsapp sobre la clase",
            "pon la canción bohemian rhapsody y súbele al volumen",
            "volumen de cubo 5",
        ];
        for txt in non_l0 {
            assert!(match_level0(txt).is_none(), "should NOT match L0: {}", txt);
        }
    }

    #[test]
    fn test_whatsapp_conversational_pending_flow() {
        let dir = tmp_dir("wa_pending");
        let pending_path = dir.join("pending.json");
        let sess_path = dir.join("session.json");
        let mut cfg = AdaConfig::default();
        cfg.whatsapp_pending_path = Some(pending_path.to_string_lossy().into_owned());

        save_pending_wa_alert(
            &[WaAlert {
                name: "Mamá <3".into(),
                jid: String::new(),
                preview: "Ya llegaste?".into(),
                pk: 200,
                timestamp: 0,
            }],
            &pending_path,
        );

        let r_yes = route_query("sí", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r_yes["ok"], true);
        assert_eq!(r_yes["tier"], 0);
        assert_eq!(r_yes["action"], "wa_read_pending");
        assert_eq!(r_yes["display_text"], "Mamá <3 dice: Ya llegaste?");
        assert!(!pending_path.exists());
        assert!(match_pending_wa_reply("sí", !load_pending_wa_alert(&pending_path, 60.0).is_empty()).is_none());

        save_pending_wa_alert(
            &[WaAlert {
                name: "Mamá <3".into(),
                jid: String::new(),
                preview: "Trae pan".into(),
                pk: 201,
                timestamp: 0,
            }],
            &pending_path,
        );
        let r_no = route_query("no gracias", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r_no["action"], "wa_dismiss_pending");
        assert!(!pending_path.exists());

        // Alert format singular/plural
        let one = format_wa_alert(
            &[WaAlert { name: "Mamá <3".into(), jid: "".into(), preview: "Hola".into(), pk: 1, timestamp: 0 }],
            false,
            true,
        );
        assert_eq!(one, "Te escribió Mamá <3 por WhatsApp. ¿Quieres que te lo lea?");
        let two = format_wa_alert(
            &[
                WaAlert { name: "Mamá <3".into(), jid: "".into(), preview: "Hola".into(), pk: 1, timestamp: 0 },
                WaAlert { name: "Rosh".into(), jid: "".into(), preview: "Qué onda".into(), pk: 2, timestamp: 0 },
            ],
            false,
            true,
        );
        assert_eq!(two, "Te escribieron Mamá <3 y Rosh por WhatsApp. ¿Quieres que te los lea?");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_memory_snippet_tail_skips_headers() {
        let dir = tmp_dir("mem");
        let mem_path = dir.join("memoria.md");
        fs::write(
            &mem_path,
            "# Memoria de Ada\n\n## Notas\n- primera nota\n- segunda nota reciente\n",
        )
        .unwrap();
        let mut cfg = AdaConfig::default();
        cfg.memory_path = mem_path.to_string_lossy().into_owned();
        let sn = load_memory_snippet(&cfg, 1500);
        assert!(!sn.contains("# Memoria"));
        assert!(sn.contains("segunda nota reciente"));
        let _ = fs::remove_dir_all(dir);
    }
}
