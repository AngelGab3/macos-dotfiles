//! `sequoia-ada` — Native arm64 3-Level Model Router & Worker for Ada.
//!
//! Drop-in replacement for `~/Scripts/ada/ada_router.py` with identical CLI flags
//! and NDJSON worker protocol, shrinking resident RAM from ~25–30 MB to ~3–6 MB.

mod classify;
mod exec;
mod github_watch;
mod memory;
mod wa_ax;
mod whatsapp_watch;
mod worker;

use classify::{detect_level2, match_level0, strip_wake_word};
use exec::{
    clear_session, load_config, load_session, route_query, run_call_draft_cli, run_cmd_timeout,
    run_wa_draft_cli, session_path_default,
};
use memory::{consolidate_turns_sync, run_memory_cli, take_session_turns};
use serde_json::json;
use std::env;
use std::io::{self, IsTerminal, Read};
use std::process;
use wa_ax::{run_wa_ax_call_cli, run_wa_ax_send_cli};
use worker::run_worker_loop;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let cfg = load_config();

    if let Some(first) = args.first().map(|s| s.as_str()) {
        match first {
            "memory" => process::exit(run_memory_cli(&args[1..], &cfg)),
            "wa-draft" => process::exit(run_wa_draft_cli(&args[1..], &cfg)),
            "call-draft" => process::exit(run_call_draft_cli(&args[1..], &cfg)),
            "wa-ax-call" => process::exit(run_wa_ax_call_cli(&args[1..])),
            "wa-ax-send" => process::exit(run_wa_ax_send_cli(&args[1..])),
            _ => {}
        }
    }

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
                    "Usage:\n  sequoia-ada [--worker|--status|--classify-only|--deep|--tier 0|1|2|--reset|--escalate|--json] [query...]\n  sequoia-ada memory <add|search|list|forget|sync|cleanup|consolidate> [args]\n  sequoia-ada wa-draft --to <contact> --message <text> [--json]\n  sequoia-ada call-draft --to <contact> [--channel auto|phone|whatsapp|facetime|facetime_audio] [--video] [--json]"
                );
                return;
            }
            other => query_parts.push(other.to_string()),
        }
        i += 1;
    }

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
        let turns = take_session_turns(&cfg);
        if !turns.is_empty() {
            let _ = consolidate_turns_sync(&cfg, &turns, false);
        }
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
    use super::memory::*;
    use super::whatsapp_watch::*;
    use std::fs;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
            ("Lee el mensaje de David Papu", "wa_last_from"),
            ("léeme el mensaje de Mamá", "wa_last_from"),
            ("lee los mensajes de Rosh", "wa_last_from"),
            ("abre whatsapp con Juan", "wa_open"),
            ("avísame cuando me escriba Mamá", "wa_fav_add"),
            ("ya no me avises de Mamá", "wa_fav_remove"),
            ("mis favoritos de whatsapp", "wa_fav_list"),
            ("léelo", "wa_read_pending"),
            ("lee el mensaje", "wa_read_pending"),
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
        let md_path = dir.join("memoria.md");
        let pending_path = dir.join("pending.json");
        let sess_path = dir.join("session.json");
        let mut cfg = AdaConfig::default();
        cfg.memory_path = md_path.to_string_lossy().into_owned();
        cfg.whatsapp_pending_path = Some(pending_path.to_string_lossy().into_owned());

        save_pending_wa_alert(
            &[WaAlert {
                name: "Mamá <3".into(),
                jid: String::new(),
                preview: "Ya llegaste?".into(),
                pk: 200,
                timestamp: 0,
                ..Default::default()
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
                ..Default::default()
            }],
            &pending_path,
        );
        let r_no = route_query("no gracias", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r_no["action"], "wa_dismiss_pending");
        assert!(!pending_path.exists());

        // Alert format singular/plural
        let one = format_wa_alert(
            &[WaAlert { name: "Mamá <3".into(), jid: "".into(), preview: "Hola".into(), pk: 1, timestamp: 0, ..Default::default() }],
            false,
            true,
        );
        assert_eq!(one, "Te escribió Mamá <3 por WhatsApp. ¿Quieres que te lo lea?");
        let two = format_wa_alert(
            &[
                WaAlert { name: "Mamá <3".into(), jid: "".into(), preview: "Hola".into(), pk: 1, timestamp: 0, ..Default::default() },
                WaAlert { name: "Rosh".into(), jid: "".into(), preview: "Qué onda".into(), pk: 2, timestamp: 0, ..Default::default() },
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

    #[test]
    fn test_cache_fallback_watermark_and_alert() {
        let dir = tmp_dir("cache_fb");
        let cache_path = dir.join("whatsapp.json");
        let fav_path = dir.join("favs.json");
        let seen_path = dir.join("seen.json");
        fs::write(&fav_path, r#"{"favorites":["Mamá <3"],"enabled":true}"#).unwrap();

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;

        let write_cache = |ts: i64, unread: i64, preview: &str, from_me: bool| {
            let payload = serde_json::json!({
                "status": "ok",
                "updated_at": now,
                "chats": [{
                    "pk": 1,
                    "jid": "1555@lid",
                    "name": "Mamá <3",
                    "unread": unread,
                    "from_me": from_me,
                    "timestamp": ts,
                    "preview": preview,
                }]
            });
            fs::write(&cache_path, payload.to_string()).unwrap();
        };

        // First run initializes watermark -> no spam
        write_cache(now - 60, 1, "Hola", false);
        assert!(check_new_favorite_messages_from_cache(&cache_path, &fav_path, &seen_path).is_empty());

        // New incoming favorite message -> fires 1 alert
        write_cache(now, 2, "Ya llegaste?", false);
        let alerts = check_new_favorite_messages_from_cache(&cache_path, &fav_path, &seen_path);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].name, "Mamá <3");
        assert_eq!(alerts[0].preview, "Ya llegaste?");

        // Unchanged cache -> no duplicate alert
        assert!(check_new_favorite_messages_from_cache(&cache_path, &fav_path, &seen_path).is_empty());

        // Outgoing message -> no alert
        write_cache(now + 5, 2, "Ya voy", true);
        assert!(check_new_favorite_messages_from_cache(&cache_path, &fav_path, &seen_path).is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_whatsapp_send_and_reply_flow() {
        // Classifications
        let s1 = match_level0("mándale un mensaje a David Papu diciendo ya voy").unwrap();
        assert_eq!(s1.action, "wa_send_draft");
        assert_eq!(s1.params["name"], "David Papu");
        assert_eq!(s1.params["message"], "ya voy");

        let s2 = match_level0("envía un whatsapp a Mamá: llego en 10").unwrap();
        assert_eq!(s2.action, "wa_send_draft");
        assert_eq!(s2.params["name"], "Mamá");
        assert_eq!(s2.params["message"], "llego en 10");

        let s3 = match_level0("dile a Rosh por whatsapp que ya salí").unwrap();
        assert_eq!(s3.action, "wa_send_draft");
        assert_eq!(s3.params["name"], "Rosh");
        assert_eq!(s3.params["message"], "ya salí");

        let s4 = match_level0("respóndele a Mamá que sí").unwrap();
        assert_eq!(s4.action, "wa_send_draft");
        assert_eq!(s4.params["name"], "Mamá");
        assert_eq!(s4.params["message"], "sí");

        let r1 = match_level0("respóndele que ya voy").unwrap();
        assert_eq!(r1.action, "wa_reply_last");
        assert_eq!(r1.params["message"], "ya voy");

        // State machine: reply draft -> confirm prompt -> cancel clears without sending
        let dir = tmp_dir("wa_send");
        let md_path = dir.join("memoria.md");
        let send_path = dir.join("pending_send.json");
        let last_c_path = dir.join("last_contact.json");
        let sess_path = dir.join("session.json");
        let mut cfg = AdaConfig::default();
        cfg.memory_path = md_path.to_string_lossy().into_owned();
        cfg.whatsapp_pending_send_path = Some(send_path.to_string_lossy().into_owned());
        cfg.whatsapp_last_contact_path = Some(last_c_path.to_string_lossy().into_owned());

        save_last_wa_contact(
            &WaLastContact {
                name: "David Papu".into(),
                jid: "103934786064414@lid".into(),
                phone: String::new(),
                avatar_path: String::new(),
                avatar_data: String::new(),
            },
            &last_c_path,
        );

        let d = route_query("respóndele que ya voy saliendo", false, None, false, false, &cfg, &sess_path);
        assert_eq!(d["ok"], true);
        assert_eq!(d["action"], "wa_reply_last");
        assert_eq!(
            d["display_text"],
            "¿Confirmas que quieres enviar a David Papu por WhatsApp: ya voy saliendo?"
        );
        assert!(send_path.is_file());

        // Cancel clears pending draft
        let c = route_query("cancela", false, None, false, false, &cfg, &sess_path);
        assert_eq!(c["action"], "wa_send_cancel");
        assert!(!send_path.exists());

        // Expired draft does not hijack "sí"
        let old_secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64() - 200.0;
        fs::write(
            &send_path,
            serde_json::json!({
                "created_at": old_secs,
                "name": "David Papu",
                "jid": "1039@lid",
                "phone": "",
                "message": "viejo",
            })
            .to_string(),
        )
        .unwrap();
        assert!(load_pending_wa_send(&send_path, WA_PENDING_SEND_TTL_SECS).is_none());
        assert!(match_pending_send_reply("sí", false).is_none());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_memory_fts5_sync_supersede_query_forget_and_cleanup() {
        let dir = tmp_dir("mem_fts5");
        let md_path = dir.join("memoria.md");
        let sess_path = dir.join("session.json");
        let mut cfg = AdaConfig::default();
        cfg.memory_path = md_path.to_string_lossy().into_owned();
        cfg.consolidation_use_llm = false;

        // 1. Add core profile + study preference + superseding study preference
        let r1 = route_query("guarda en perfil que estudio Física en la UNAM", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r1["ok"], true);
        assert_eq!(r1["action"], "memory_add");

        let r2 = route_query("recuerda que prefiero lofi japonés para estudiar", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r2["ok"], true);
        assert_eq!(r2["display_text"], "Listo, lo guardé en mi memoria.");

        let r3 = route_query("recuerda que prefiero música clásica para estudiar", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r3["ok"], true);
        assert_eq!(r3["display_text"], "Listo, actualicé esa preferencia en mi memoria.");

        // Verify Obsidian markdown has sections and superseded old study music is gone
        let md = fs::read_to_string(&md_path).unwrap();
        assert!(md.contains("## Perfil"));
        assert!(md.contains("estudio Física en la UNAM"));
        assert!(md.contains("## Preferencias"));
        assert!(md.contains("música clásica para estudiar"));
        assert!(!md.contains("lofi japonés"));

        // 2. Context-aware retrieval prioritizes Core + query/window match
        add_memory(
            &cfg,
            AddMemoryOpts {
                content: "Proyecto Geometría Diferencial usa LaTeX con Neovim",
                category: Some("project"),
                key: None,
                tags: Some("latex,nvim"),
                importance: Some(0.8),
                expires_at: None,
                source: "user",
            },
        )
        .unwrap();
        let ctx = retrieve_context_snippet(&cfg, "cómo compilo", "App enfocada: kitty; ventana: nvim geometria.tex", 1500);
        assert!(ctx.contains("estudio Física en la UNAM"));
        assert!(ctx.contains("Geometría Diferencial"));

        // 3. Voice query & forget
        let rq = route_query("qué recuerdas sobre geometría", false, None, false, false, &cfg, &sess_path);
        assert_eq!(rq["action"], "memory_query");
        assert!(rq["display_text"].as_str().unwrap().contains("Geometría Diferencial"));

        let rf = route_query("olvida que Proyecto Geometría Diferencial", false, None, false, false, &cfg, &sess_path);
        assert_eq!(rf["action"], "memory_forget");
        assert!(rf["display_text"].as_str().unwrap().contains("borré de mi memoria"));
        assert!(search_memories(&cfg, "Geometría", 5).is_empty());

        // "olvida todo" must still be session_reset, NOT memory_forget!
        assert_eq!(match_level0("olvida todo").unwrap().action, "session_reset");

        // 4. Expired memory cleanup
        add_memory(
            &cfg,
            AddMemoryOpts {
                content: "Examen viejo de prueba",
                category: Some("fact"),
                key: None,
                tags: None,
                importance: Some(0.5),
                expires_at: Some("2020-01-01"),
                source: "user",
            },
        )
        .unwrap();
        let cleaned = cleanup_memories(&cfg, true).unwrap();
        assert!(cleaned >= 1);
        assert!(search_memories(&cfg, "Examen viejo", 5).is_empty());

        // 5. Bidirectional sync: manual edit in Obsidian memoria.md imports into SQLite
        let mut md2 = fs::read_to_string(&md_path).unwrap();
        md2.push_str("\n## Contactos\n- Mi novia es Rosh (2026-12-26)\n");
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&md_path, md2).unwrap();
        let hits = search_memories(&cfg, "Rosh", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].category, "contact");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_memory_phase2_consolidation_working_memory_and_l0_prefs() {
        let dir = tmp_dir("mem_phase2");
        let md_path = dir.join("memoria.md");
        let mut cfg = AdaConfig::default();
        cfg.memory_path = md_path.to_string_lossy().into_owned();
        cfg.consolidation_use_llm = false;

        record_session_turn(&cfg, "user", "Prefiero lofi japonés para estudiar");
        record_session_turn(&cfg, "assistant", "Entendido.");
        record_session_turn(&cfg, "user", "Usa ecualizador vocal para estudiar");
        record_session_turn(&cfg, "user", "Mis audífonos son Moto Buds");
        record_session_turn(&cfg, "user", "Mi novia es Rosh");
        record_session_turn(&cfg, "user", "El teléfono de David es +52 55 9876 5432");

        let turns = take_session_turns(&cfg);
        assert_eq!(turns.len(), 6);
        let (extracted, ep_written) = consolidate_turns_sync(&cfg, &turns, false);
        assert!(extracted >= 3);
        assert!(ep_written);

        // Episodic monthly file exists
        let ep_dir = resolve_episodes_dir(&cfg);
        let ep_files: Vec<_> = fs::read_dir(&ep_dir).unwrap().flatten().collect();
        assert_eq!(ep_files.len(), 1);

        // Learned L0 preferences extracted cleanly
        let prefs = resolve_l0_preferences(&cfg);
        assert_eq!(prefs.study_music.as_deref(), Some("lofi japonés"));
        assert_eq!(prefs.contact_aliases.get("novia"), Some(&vec!["Rosh".to_string()]));
        assert_eq!(prefs.default_bt.as_deref(), Some("Moto Buds"));

        // L0 -> L1 working memory ring buffer delta
        let s1 = record_l0_action(&cfg, "wa_last_from", "David escribió: Trae chilaquiles");
        let (ctx1, seq1) = build_context_prefix_full(&cfg, "redáctale respuesta", false, 0);
        assert!(ctx1.contains("Trae chilaquiles"));
        assert_eq!(seq1, s1);
        let (ctx2, seq2) = build_context_prefix_full(&cfg, "otra cosa", false, seq1);
        assert!(!ctx2.contains("Trae chilaquiles"));
        assert_eq!(seq2, seq1);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_whatsapp_david_burst_focus_draft_edit_and_disambig() {
        let dir = tmp_dir("wa_smart");
        let idx_path = dir.join("whatsapp_index.json");
        let fav_path = dir.join("favs.json");
        let seen_path = dir.join("seen.json");
        let send_path = dir.join("pending_send.json");
        let dis_path = dir.join("disambig.json");
        let def_path = dir.join("deferred.json");
        let last_c_path = dir.join("last_c.json");
        let md_path = dir.join("memoria.md");
        let sess_path = dir.join("session.json");

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        fs::write(&fav_path, r#"{"favorites":["David Papu","Mamá <3"],"enabled":true,"defer_non_favorites_in_focus":true}"#).unwrap();

        let idx_payload = serde_json::json!({
            "status": "ok",
            "updated_at": now,
            "unread_total": 3,
            "chats": [
                {
                    "pk": 381,
                    "jid": "103934786064414@lid",
                    "phone": "5215543219876",
                    "name": "David",
                    "aliases": ["David", "David Papu"],
                    "unread": 2,
                    "from_me": false,
                    "timestamp": now,
                    "time_label": "ahora",
                    "preview": "Bajas por unos chilaquiles?",
                    "messages": [
                        {"from_me": true, "text": "Qué onda", "timestamp": now - 120},
                        {"from_me": false, "text": "Papu ya llegué", "timestamp": now - 15},
                        {"from_me": false, "text": "Bajas por unos chilaquiles?", "timestamp": now}
                    ]
                },
                {
                    "pk": 400,
                    "jid": "5215500001111@s.whatsapp.net",
                    "phone": "5215500001111",
                    "name": "Carlos Ruiz",
                    "aliases": ["Carlos Ruiz"],
                    "unread": 0,
                    "from_me": false,
                    "timestamp": now - 60,
                    "time_label": "1m",
                    "preview": "Nos vemos",
                    "messages": [{"from_me": false, "text": "Nos vemos", "timestamp": now - 60}]
                },
                {
                    "pk": 401,
                    "jid": "5215500002222@s.whatsapp.net",
                    "phone": "5215500002222",
                    "name": "Carlos Pérez",
                    "aliases": ["Carlos Pérez"],
                    "unread": 0,
                    "from_me": false,
                    "timestamp": now - 70,
                    "time_label": "1m",
                    "preview": "Sale",
                    "messages": [{"from_me": false, "text": "Sale", "timestamp": now - 70}]
                }
            ]
        });
        fs::write(&idx_path, idx_payload.to_string()).unwrap();

        let mut cfg = AdaConfig::default();
        cfg.memory_path = md_path.to_string_lossy().into_owned();
        cfg.whatsapp_index_cache_path = Some(idx_path.to_string_lossy().into_owned());
        cfg.whatsapp_favorites_path = Some(fav_path.to_string_lossy().into_owned());
        cfg.whatsapp_pending_send_path = Some(send_path.to_string_lossy().into_owned());
        cfg.pending_disambig_path = Some(dis_path.to_string_lossy().into_owned());
        cfg.whatsapp_deferred_path = Some(def_path.to_string_lossy().into_owned());
        cfg.whatsapp_last_contact_path = Some(last_c_path.to_string_lossy().into_owned());

        // 1. "David Papu" resolves to @lid chat "David" and reads multi-message thread!
        let r = route_query("qué me escribió David Papu", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r["ok"], true);
        let txt = r["display_text"].as_str().unwrap();
        assert!(txt.contains("2 mensajes"), "got: {}", txt);
        assert!(txt.contains("Papu ya llegué"));
        assert!(txt.contains("Bajas por unos chilaquiles?"));

        // L0 -> L1 handoff recorded in working memory
        let (evs, _) = recent_l0_actions_since(&cfg, 0, 60.0);
        assert!(evs.iter().any(|e| e.summary.contains("chilaquiles")));

        // 2. Conversational draft editing ("agrégale", "mejor dile")
        let d1 = route_query("mándale un mensaje a David diciendo ya voy", false, None, false, false, &cfg, &sess_path);
        assert!(d1["display_text"].as_str().unwrap().contains("ya voy"));
        let d2 = route_query("agrégale lleva salsa verde", false, None, false, false, &cfg, &sess_path);
        assert_eq!(d2["action"], "wa_send_edit_append");
        assert!(d2["display_text"].as_str().unwrap().contains("ya voy, lleva salsa verde"));
        let d3 = route_query("mejor dile bajo en cinco minutos", false, None, false, false, &cfg, &sess_path);
        assert_eq!(d3["action"], "wa_send_edit_replace");
        assert!(d3["display_text"].as_str().unwrap().contains("bajo en cinco minutos"));
        let _ = route_query("cancela", false, None, false, false, &cfg, &sess_path);

        // 3. Disambiguation for ambiguous "Carlos"
        let amb = route_query("mándale un mensaje a Carlos diciendo hola", false, None, false, false, &cfg, &sess_path);
        assert!(amb["display_text"].as_str().unwrap().contains("Encontré varios contactos"));
        let pick = route_query("el segundo", false, None, false, false, &cfg, &sess_path);
        assert_eq!(pick["action"], "disambig_select");
        assert!(pick["display_text"].as_str().unwrap().contains("Carlos Pérez"));
        let _ = route_query("cancela", false, None, false, false, &cfg, &sess_path);

        // 4. Burst debouncer groups consecutive messages
        let mut acc = BurstAccumulator::new();
        let t0 = Instant::now();
        acc.push(
            WaAlert { name: "David".into(), jid: "1039@lid".into(), preview: "Hola".into(), messages: vec!["Hola".into()], ..Default::default() },
            t0,
        );
        acc.push(
            WaAlert { name: "David".into(), jid: "1039@lid".into(), preview: "Oye".into(), messages: vec!["Oye".into()], ..Default::default() },
            t0 + Duration::from_secs(2),
        );
        assert!(acc.flush_ready(t0 + Duration::from_secs(4), Duration::from_millis(4500), Duration::from_secs(10)).is_empty());
        let flushed = acc.flush_ready(t0 + Duration::from_secs(7), Duration::from_millis(4500), Duration::from_secs(10));
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].messages, vec!["Hola", "Oye"]);
        assert!(format_wa_alert(&flushed, false, true).contains("2 mensajes"));

        // 5. Focus-mode deferral vs VIP vs Urgent override
        let cache_f = dir.join("focus_cache.json");
        let write_fc = |rosh_ts: i64, rosh_txt: &str, rosh_u: i64, david_ts: i64, david_txt: &str, david_u: i64| {
            let p = serde_json::json!({
                "status": "ok",
                "updated_at": rosh_ts.max(david_ts),
                "chats": [
                    {"pk": 1, "jid": "1039@lid", "name": "David", "aliases": ["David Papu"], "unread": david_u, "from_me": false, "timestamp": david_ts, "preview": david_txt},
                    {"pk": 2, "jid": "52155@s.whatsapp.net", "name": "Rosh", "unread": rosh_u, "from_me": false, "timestamp": rosh_ts, "preview": rosh_txt}
                ]
            });
            fs::write(&cache_f, p.to_string()).unwrap();
        };
        write_fc(now - 60, "viejo", 0, now - 60, "viejo", 0);
        assert!(check_new_messages_from_cache_split(&cache_f, &fav_path, &seen_path, true).0.is_empty());

        // During focus: VIP David notifies immediately, non-VIP normal Rosh is deferred!
        write_fc(now, "hola qué haces", 1, now, "bajas?", 1);
        let (notify, defer) = check_new_messages_from_cache_split(&cache_f, &fav_path, &seen_path, true);
        assert_eq!(notify.len(), 1);
        assert_eq!(notify[0].name, "David");
        assert_eq!(defer.len(), 1);
        assert_eq!(defer[0].name, "Rosh");
        queue_deferred_wa_alerts(&defer, &def_path);
        let sum = format_deferred_summary(&take_deferred_wa_entries(&def_path));
        assert!(sum.contains("Rosh"));

        // Urgent non-VIP message overrides focus mode! (David unchanged)
        write_fc(now + 10, "urgente ábreme estoy en la puerta", 2, now, "bajas?", 1);
        let (notify2, defer2) = check_new_messages_from_cache_split(&cache_f, &fav_path, &seen_path, true);
        assert_eq!(notify2.len(), 1);
        assert_eq!(notify2[0].name, "Rosh");
        assert!(notify2[0].urgent);
        assert!(defer2.is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_calling_flows_confirmation_and_lid_fallback() {
        // Classifications
        let c1 = match_level0("llama a Mamá").unwrap();
        assert_eq!(c1.action, "call_draft");
        assert_eq!(c1.params["name"], "Mamá");
        assert_eq!(c1.params["channel"], "auto");

        let c2 = match_level0("llama a David por WhatsApp").unwrap();
        assert_eq!(c2.action, "call_draft");
        assert_eq!(c2.params["channel"], "whatsapp");
        assert_eq!(c2.params["video"], false);

        let c3 = match_level0("haz una videollamada a Rosh por WhatsApp").unwrap();
        assert_eq!(c3.action, "call_draft");
        assert_eq!(c3.params["channel"], "whatsapp");
        assert_eq!(c3.params["video"], true);

        let c4 = match_level0("llama a Mamá por FaceTime").unwrap();
        assert_eq!(c4.action, "call_draft");
        assert_eq!(c4.params["channel"], "facetime_audio");

        // Guard: reminder to call must NOT match L0 calling
        assert!(match_level0("recuérdame llamar a mamá").is_none());

        let dir = tmp_dir("calling");
        let idx_path = dir.join("whatsapp_index.json");
        let call_path = dir.join("pending_call.json");
        let md_path = dir.join("memoria.md");
        let sess_path = dir.join("session.json");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        fs::write(
            &idx_path,
            serde_json::json!({
                "status": "ok",
                "updated_at": now,
                "chats": [
                    {"pk": 1, "jid": "5215511112222@s.whatsapp.net", "phone": "5215511112222", "name": "Mamá <3", "timestamp": now},
                    {"pk": 2, "jid": "99999999999@lid", "phone": "", "name": "SinNumeroTest", "timestamp": now}
                ]
            })
            .to_string(),
        )
        .unwrap();

        let mut cfg = AdaConfig::default();
        cfg.memory_path = md_path.to_string_lossy().into_owned();
        cfg.whatsapp_index_cache_path = Some(idx_path.to_string_lossy().into_owned());
        cfg.pending_call_path = Some(call_path.to_string_lossy().into_owned());

        // Phone normalization: Mexican 521 -> 52 for WA and human display
        assert_eq!(normalize_wa_and_dial_phone("5215650128353"), "525650128353");
        assert_eq!(format_human_phone("5215650128353"), "+52 56 5012 8353");
        assert_eq!(normalize_wa_and_dial_phone("5512345678"), "5512345678");

        // Auto channel defaults to WhatsApp for WhatsApp contacts (avoids iPhone Continuity popup)
        let r1 = route_query("llama a Mamá", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r1["action"], "call_draft");
        assert!(r1["display_text"].as_str().unwrap().contains("¿Confirmas que quieres llamar a Mamá <3 por WhatsApp?"));
        assert_eq!(r1["contact_card"]["kind"], "call");
        assert_eq!(r1["contact_card"]["channel"], "WhatsApp Voz");
        assert_eq!(r1["contact_card"]["name"], "Mamá <3");
        assert_eq!(r1["contact_card"]["subtitle"], "+52 55 1111 2222");
        assert_eq!(r1["contact_card"]["confirmable"], true);
        assert!(call_path.is_file());

        // Switch channel to WhatsApp video before confirming
        let r2 = route_query("mejor videollamada por whatsapp", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r2["action"], "call_edit");
        assert!(r2["display_text"].as_str().unwrap().contains("videollamada a Mamá <3 por WhatsApp"));
        assert_eq!(r2["contact_card"]["channel"], "WhatsApp Video");

        // Cancel clears pending call and clears contact_card
        let r3 = route_query("cancela", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r3["action"], "call_cancel");
        assert!(r3["contact_card"].is_null());
        assert!(!call_path.exists());

        // Explicit phone & FaceTime channels still work
        let r_tel = route_query("llama a Mamá por teléfono", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r_tel["action"], "call_draft");
        assert!(r_tel["display_text"].as_str().unwrap().contains("por teléfono"));
        assert_eq!(r_tel["contact_card"]["channel"], "Teléfono");
        let _ = route_query("cancela", false, None, false, false, &cfg, &sess_path);

        let r_ft = route_query("haz una videollamada a Mamá por FaceTime", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r_ft["action"], "call_draft");
        assert!(r_ft["display_text"].as_str().unwrap().contains("FaceTime"));
        assert_eq!(r_ft["contact_card"]["channel"], "FaceTime Video");
        let _ = route_query("cancela", false, None, false, false, &cfg, &sess_path);

        // Raw phone number (no WA JID) defaults to native phone
        let r_raw = route_query("llama al 5512345678", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r_raw["action"], "call_draft");
        assert!(r_raw["display_text"].as_str().unwrap().contains("por teléfono"));
        assert_eq!(r_raw["contact_card"]["channel"], "Teléfono");
        let _ = route_query("cancela", false, None, false, false, &cfg, &sess_path);

        // @lid contact without phone gracefully offers WhatsApp voice call
        let r4 = route_query("llama a SinNumeroTest", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r4["action"], "call_draft");
        assert!(r4["display_text"].as_str().unwrap().contains("por WhatsApp"));
        let _ = route_query("no", false, None, false, false, &cfg, &sess_path);

        // Standalone "videollamada a Mamá" -> WhatsApp video; "videollamada a SinNumeroTest" -> WhatsApp video
        let r5 = route_query("haz una videollamada a Mamá", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r5["action"], "call_draft");
        assert!(r5["display_text"].as_str().unwrap().contains("videollamada a Mamá <3 por WhatsApp"));
        assert_eq!(r5["contact_card"]["channel"], "WhatsApp Video");
        let _ = route_query("no", false, None, false, false, &cfg, &sess_path);

        let r6 = route_query("videollamada a SinNumeroTest", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r6["action"], "call_draft");
        assert!(r6["display_text"].as_str().unwrap().contains("videollamada a SinNumeroTest por WhatsApp"));
        let _ = route_query("no", false, None, false, false, &cfg, &sess_path);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_review_regression_fixes() {
        use super::wa_ax::matches_whatsapp_call_button;
        use std::collections::HashSet;

        // 1. WhatsApp AXButton matcher handles real Spanish macOS WhatsApp Desktop labels & BiDi marks!
        assert!(matches_whatsapp_call_button(
            "NavigationBar_CallButton",
            "\u{200E}Iniciar llamada con David",
            "",
            "",
            false
        ));
        assert!(!matches_whatsapp_call_button(
            "NavigationBar_CallButton",
            "\u{200E}Iniciar llamada con David",
            "",
            "",
            true
        ));
        assert!(matches_whatsapp_call_button(
            "NavigationBar_VideoCallButton",
            "\u{200E}Iniciar videollamada con David",
            "",
            "",
            true
        ));
        assert!(matches_whatsapp_call_button(
            "",
            "\u{200E}Iniciar llamada con David",
            "",
            "",
            false
        ));
        assert!(!matches_whatsapp_call_button(
            "TabBarButton_Calls",
            "Llamadas",
            "",
            "",
            false
        ));

        // 2. is_favorite_name token boundary: David Papu matches David, NOT David Trabajo; Ana NOT Susana
        let favs = vec!["David Papu".to_string(), "Ana".to_string(), "Rosh".to_string(), "Mamá <3".to_string()];
        assert!(is_favorite_name("David", &favs));
        assert!(is_favorite_name("David Papu", &favs));
        assert!(!is_favorite_name("David Trabajo", &favs));
        assert!(!is_favorite_name("Susana", &favs));
        assert!(is_favorite_name("Rosh💜", &favs));
        assert!(is_favorite_name("Mamá", &favs));

        // 3. Disambig tie does NOT silently select wrong candidate
        let cands = vec!["Juan Carlos".to_string(), "Juan Pablo".to_string()];
        assert!(match_pending_disambig_reply("Juan", &cands).is_none());
        let pick = match_pending_disambig_reply("Juan Pablo", &cands).unwrap();
        assert_eq!(pick.params["index"], 1);

        // 4. FocusBurstTracker escalates 3 consecutive non-VIP messages across separate polls!
        let mut tracker = FocusBurstTracker::new();
        let t0 = Instant::now();
        let mk = |txt: &str| {
            vec![WaAlert {
                name: "Rosh".into(),
                jid: "52155@s.whatsapp.net".into(),
                preview: txt.into(),
                messages: vec![txt.into()],
                ..Default::default()
            }]
        };
        let (e1, d1) = tracker.filter_escalations(mk("oye"), t0, Duration::from_secs(60));
        assert!(e1.is_empty() && d1.len() == 1);
        let (e2, d2) = tracker.filter_escalations(mk("estás ahí?"), t0 + Duration::from_secs(5), Duration::from_secs(60));
        assert!(e2.is_empty() && d2.len() == 1);
        let (e3, d3) = tracker.filter_escalations(mk("urge!"), t0 + Duration::from_secs(10), Duration::from_secs(60));
        assert_eq!(e3.len(), 1);
        assert!(e3[0].urgent);
        assert_eq!(e3[0].messages.len(), 3);
        assert!(d3.is_empty());

        // 5. Memory: reactivating old preference supersedes current preference; multi-turn FTS5 injects Turn 2 delta;
        //    false alias ("David es mi hermano") does NOT hijack contact aliases; tone hint injected!
        let dir = tmp_dir("rev_mem");
        let md_path = dir.join("memoria.md");
        let mut cfg = AdaConfig::default();
        cfg.memory_path = md_path.to_string_lossy().into_owned();
        cfg.context_focused_window = false;

        add_memory(&cfg, AddMemoryOpts { content: "Prefiero lo-fi para estudiar", category: None, key: None, tags: None, importance: None, expires_at: None, source: "user" }).unwrap();
        add_memory(&cfg, AddMemoryOpts { content: "Prefiero jazz para estudiar", category: None, key: None, tags: None, importance: None, expires_at: None, source: "user" }).unwrap();
        let (_, sup_back) = add_memory(&cfg, AddMemoryOpts { content: "Prefiero lo-fi para estudiar", category: None, key: None, tags: None, importance: None, expires_at: None, source: "user" }).unwrap();
        assert!(sup_back, "reactivating old study music must supersede jazz");
        let active = list_memories(&cfg, Some("preference"), 20);
        assert_eq!(active.len(), 1);
        assert!(active[0].content.contains("lo-fi"));

        // False alias guard & tone hint injection
        add_memory(&cfg, AddMemoryOpts { content: "David es mi hermano", category: Some("contact"), key: None, tags: None, importance: None, expires_at: None, source: "user" }).unwrap();
        add_memory(&cfg, AddMemoryOpts { content: "Con Mamá usa tono cariñoso", category: Some("contact"), key: None, tags: None, importance: None, expires_at: None, source: "user" }).unwrap();
        let prefs = resolve_l0_preferences(&cfg);
        assert!(!prefs.contact_aliases.contains_key("david"), "must not treat 'David es mi hermano' as alias");
        assert_eq!(prefs.contact_tones.get("mama").map(|s| s.as_str()), Some("cariñoso"));

        // Multi-turn warm session context injection: add 12 memories so 'tesis' is not in Turn 1 padding,
        // then verify Turn 2 query "tesis" injects it!
        for k in 0..12 {
            add_memory(&cfg, AddMemoryOpts { content: &format!("Nota general número {}", k), category: Some("note"), key: None, tags: None, importance: Some(0.8), expires_at: None, source: "user" }).unwrap();
        }
        add_memory(&cfg, AddMemoryOpts { content: "Mi tesis de relatividad general usa LaTeX", category: Some("project"), key: None, tags: None, importance: Some(0.5), expires_at: None, source: "user" }).unwrap();
        let mut injected: HashSet<i64> = HashSet::new();
        let (ctx_t1, _) = build_context_prefix_for_turn(&cfg, "qué hora es", true, &mut injected, 0);
        assert!(!ctx_t1.contains("relatividad general"));
        let (ctx_t2, _) = build_context_prefix_for_turn(&cfg, "ayúdame con mi tesis para Mamá", false, &mut injected, 0);
        assert!(ctx_t2.contains("relatividad general"), "Turn 2 must inject newly relevant FTS5 memory: {}", ctx_t2);
        assert!(ctx_t2.contains("cariñoso"), "Turn 2 must inject contact tone hint: {}", ctx_t2);

        // 6. Disambig call_draft with empty-phone @lid candidate falls back to WhatsApp!
        let idx_path = dir.join("whatsapp_index.json");
        let dis_path = dir.join("disambig.json");
        let call_path = dir.join("pending_call.json");
        let sess_path = dir.join("session.json");
        cfg.whatsapp_index_cache_path = Some(idx_path.to_string_lossy().into_owned());
        cfg.pending_disambig_path = Some(dis_path.to_string_lossy().into_owned());
        cfg.pending_call_path = Some(call_path.to_string_lossy().into_owned());
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        fs::write(
            &idx_path,
            serde_json::json!({
                "status": "ok",
                "updated_at": now,
                "chats": [
                    {"pk": 1, "jid": "5215500001111@s.whatsapp.net", "phone": "5215500001111", "name": "Carlos Uno", "timestamp": now},
                    {"pk": 2, "jid": "999888@lid", "phone": "", "name": "Carlos Dos", "timestamp": now - 10}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let r_amb = route_query("llama a Carlos por teléfono", false, None, false, false, &cfg, &sess_path);
        assert!(r_amb["display_text"].as_str().unwrap().contains("Encontré varios contactos"));
        let r_pick = route_query("el segundo", false, None, false, false, &cfg, &sess_path);
        assert_eq!(r_pick["action"], "disambig_select");
        assert!(r_pick["display_text"].as_str().unwrap().contains("por WhatsApp"), "empty-phone disambig must fall back to WhatsApp: {}", r_pick["display_text"]);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_level0_greetings() {
        for phrase in ["hola", "buenos días", "Buenas tardes Ada", "hey"] {
            let intent = match_level0(phrase).expect(phrase);
            assert_eq!(intent.action, "greeting", "phrase={}", phrase);
            assert_eq!(intent.params["kind"], "hello", "phrase={}", phrase);
        }
        for phrase in ["cómo estás", "hola, cómo estás", "cómo andas", "qué tal estás Ada"] {
            let intent = match_level0(phrase).expect(phrase);
            assert_eq!(intent.action, "greeting", "phrase={}", phrase);
            assert_eq!(intent.params["kind"], "how_are_you", "phrase={}", phrase);
        }
        for non_greeting in [
            "hola, revisa mi calendario",
            "cómo está el clima",
            "hola, qué hora es",
            "cómo funciona la relatividad",
        ] {
            if let Some(intent) = match_level0(non_greeting) {
                assert_ne!(intent.action, "greeting", "should not match greeting: {}", non_greeting);
            }
        }
    }

    #[test]
    fn test_multi_target_and_custom_contact_aliases() {
        let dir = std::env::temp_dir().join(format!("ada_alias_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mem_md = dir.join("memoria.md");
        let mem_db = dir.join("memory.db");
        let idx_path = dir.join("whatsapp_index.json");
        let dis_path = dir.join("disambig.json");
        let send_path = dir.join("pending_send.json");
        let sess_path = dir.join("session.json");

        let mut cfg = AdaConfig::default();
        cfg.memory_path = mem_md.to_string_lossy().into_owned();
        cfg.memory_db_path = Some(mem_db.to_string_lossy().into_owned());
        cfg.whatsapp_index_cache_path = Some(idx_path.to_string_lossy().into_owned());
        cfg.pending_disambig_path = Some(dis_path.to_string_lossy().into_owned());
        cfg.whatsapp_pending_send_path = Some(send_path.to_string_lossy().into_owned());

        add_memory(
            &cfg,
            AddMemoryOpts {
                content: "Mamá en WhatsApp está guardada como 'Mamá <3'",
                category: Some("contact"),
                key: Some("whatsapp_mama"),
                tags: None,
                importance: None,
                expires_at: None,
                source: "test",
            },
        )
        .unwrap();
        add_memory(
            &cfg,
            AddMemoryOpts {
                content: "Papá en WhatsApp es Citelum y AIMT",
                category: Some("contact"),
                key: Some("whatsapp_papa"),
                tags: None,
                importance: None,
                expires_at: None,
                source: "test",
            },
        )
        .unwrap();
        add_memory(
            &cfg,
            AddMemoryOpts {
                content: "Monchis en WhatsApp es Diana Malvadina",
                category: Some("contact"),
                key: Some("whatsapp_monchis"),
                tags: None,
                importance: None,
                expires_at: None,
                source: "test",
            },
        )
        .unwrap();

        let prefs = resolve_l0_preferences(&cfg);
        assert_eq!(prefs.contact_aliases.get("mama"), Some(&vec!["Mamá <3".to_string()]));
        assert_eq!(prefs.contact_aliases.get("mi mama"), Some(&vec!["Mamá <3".to_string()]));
        assert_eq!(
            prefs.contact_aliases.get("papa"),
            Some(&vec!["Citelum".to_string(), "AIMT".to_string()])
        );
        assert_eq!(
            prefs.contact_aliases.get("mi papa"),
            Some(&vec!["Citelum".to_string(), "AIMT".to_string()])
        );
        assert_eq!(
            prefs.contact_aliases.get("monchis"),
            Some(&vec!["Diana Malvadina".to_string()])
        );

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        fs::write(
            &idx_path,
            serde_json::json!({
                "status": "ok",
                "updated_at": now,
                "chats": [
                    {"pk": 395, "jid": "155525245309044@lid", "phone": "5212225791630", "name": "Mamá <3", "timestamp": now},
                    {"pk": 380, "jid": "275204358029489@lid", "phone": "5212226160769", "name": "Citelum", "timestamp": now - 5},
                    {"pk": 389, "jid": "150306742612088@lid", "phone": "5215559620743", "name": "AIMT", "timestamp": now - 10},
                    {"pk": 399, "jid": "171588372680793@lid", "phone": "5212229651704", "name": "Diana Malvadina", "timestamp": now - 15}
                ]
            })
            .to_string(),
        )
        .unwrap();

        match resolve_wa_contact(&cfg, "Mamá", false) {
            ContactLookup::Found(c, _) => assert_eq!(c.name, "Mamá <3"),
            _ => panic!("expected Found(Mamá <3)"),
        }
        match resolve_wa_contact(&cfg, "Monchis", false) {
            ContactLookup::Found(c, _) => assert_eq!(c.name, "Diana Malvadina"),
            _ => panic!("expected Found(Diana Malvadina)"),
        }
        match resolve_wa_contact(&cfg, "Papá", false) {
            ContactLookup::Ambiguous(cands) => {
                let names: Vec<_> = cands.iter().map(|c| c.name.as_str()).collect();
                assert_eq!(names, vec!["Citelum", "AIMT"]);
            }
            _ => panic!("expected Ambiguous([Citelum, AIMT])"),
        }

        let r = route_query("mándale un whatsapp a Papá diciendo hola", false, None, false, false, &cfg, &sess_path);
        let disp = r["display_text"].as_str().unwrap_or("");
        assert!(disp.contains("Citelum") && disp.contains("AIMT"), "expected disambig prompt for Papá, got: {}", disp);

        let _ = fs::remove_dir_all(dir);
    }
}
