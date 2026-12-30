//! Text normalization, wake-word stripping, TTS sanitizer, and Level 0 / Level 2 classifiers.
//!
//! Full parity with `~/Scripts/ada/ada_router.py`. All regexes avoid lookarounds
//! so they run in guaranteed linear time under Rust's `regex` crate.

use regex::Regex;
use serde_json::{Map, Value};
use std::sync::OnceLock;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq)]
pub struct LocalIntent {
    pub action: String,
    pub params: Map<String, Value>,
}

impl LocalIntent {
    pub fn empty(action: &str) -> Self {
        Self {
            action: action.to_string(),
            params: Map::new(),
        }
    }

    pub fn with_str(action: &str, key: &str, val: &str) -> Self {
        let mut params = Map::new();
        params.insert(key.to_string(), Value::String(val.to_string()));
        Self {
            action: action.to_string(),
            params,
        }
    }

    pub fn with_i64(action: &str, key: &str, val: i64) -> Self {
        let mut params = Map::new();
        params.insert(key.to_string(), Value::from(val));
        Self {
            action: action.to_string(),
            params,
        }
    }
}

/// Lowercase, strip Spanish combining accents, collapse whitespace.
pub fn fold_text(text: &str) -> String {
    let lowered: String = text
        .nfkd()
        .filter(|ch| !is_combining_mark(*ch))
        .flat_map(|ch| ch.to_lowercase())
        .collect();
    lowered.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_folded(text: &str) -> String {
    let f = fold_text(text);
    let mut out = String::with_capacity(f.len());
    for ch in f.chars() {
        if matches!(ch, '¿' | '?' | '¡' | '!' | '.' | ',' | ';' | ':') {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn trim_edge_punct(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '¿' | '?' | '¡' | '!' | '.' | ',' | ';' | ':'))
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}

// ── Wake-Word Stripping ──────────────────────────────────────────────────────

pub fn strip_wake_word(raw: &str) -> String {
    static FOLD_RE: OnceLock<Regex> = OnceLock::new();
    static ORIG_RE: OnceLock<Regex> = OnceLock::new();
    let text = raw.trim();
    if text.is_empty() {
        return String::new();
    }
    let folded = fold_text(text);
    if !re(
        &FOLD_RE,
        r"^(?:(?:oye|hola|hey|ey|ok|okay|eh|buenas)\s+)*h?ada(?:[\s,:;!\.\-?]+|$)",
    )
    .is_match(&folded)
    {
        return text.to_string();
    }
    let orig_re = re(
        &ORIG_RE,
        r"(?i)^(?:(?:oye|hola|hey|ey|ok|okay|eh|buenas)\s+)*h?[aá]da(?:[\s,:;!\.\-?¿¡]+|$)",
    );
    orig_re.replace(text, "").trim().to_string()
}

// ── Speech Sanitizer (TTS-Safe Plain Spanish) ────────────────────────────────

pub fn sanitize_for_speech(text: &str, max_chars: usize) -> String {
    static CODE_RE: OnceLock<Regex> = OnceLock::new();
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    static URL_RE: OnceLock<Regex> = OnceLock::new();
    static FILE_URI_RE: OnceLock<Regex> = OnceLock::new();
    static ABS_PATH_RE: OnceLock<Regex> = OnceLock::new();
    static TBL_SEP_RE: OnceLock<Regex> = OnceLock::new();
    static PIPE_RE: OnceLock<Regex> = OnceLock::new();
    static HEAD_RE: OnceLock<Regex> = OnceLock::new();
    static QUOTE_RE: OnceLock<Regex> = OnceLock::new();
    static BULLET_RE: OnceLock<Regex> = OnceLock::new();
    static NUM_LIST_RE: OnceLock<Regex> = OnceLock::new();
    static INLINE_CODE_RE: OnceLock<Regex> = OnceLock::new();
    static BOLD_AST_RE: OnceLock<Regex> = OnceLock::new();
    static BOLD_UND_RE: OnceLock<Regex> = OnceLock::new();
    static ITAL_AST_RE: OnceLock<Regex> = OnceLock::new();
    static ITAL_UND_RE: OnceLock<Regex> = OnceLock::new();
    static STRIKE_RE: OnceLock<Regex> = OnceLock::new();
    static NL_MULTI_RE: OnceLock<Regex> = OnceLock::new();
    static DOT_DUP_RE: OnceLock<Regex> = OnceLock::new();
    static COMMA_DUP_RE: OnceLock<Regex> = OnceLock::new();

    if text.trim().is_empty() {
        return String::new();
    }
    let mut s = text.trim().to_string();
    s = re(&CODE_RE, r"(?s)```.*?```")
        .replace_all(&s, " Código en pantalla. ")
        .into_owned();
    s = re(&LINK_RE, r"\[([^\]]+)\]\((?:https?://|file://)[^)]+\)")
        .replace_all(&s, "$1")
        .into_owned();
    s = re(&URL_RE, r"https?://\S+")
        .replace_all(&s, "el enlace en pantalla")
        .into_owned();
    s = re(&FILE_URI_RE, r"file://\S+")
        .replace_all(&s, "el archivo en pantalla")
        .into_owned();
    s = re(&ABS_PATH_RE, r"(^|\s)(?:/Users/\S+|~/\S+/\S+)")
        .replace_all(&s, "${1}el archivo en pantalla")
        .into_owned();
    s = re(&TBL_SEP_RE, r"(?m)^\s*\|?[\s:\-]+\|[\s:\-|]*$")
        .replace_all(&s, "")
        .into_owned();
    s = re(&PIPE_RE, r"\s*\|\s*")
        .replace_all(&s, ", ")
        .into_owned();
    s = re(&HEAD_RE, r"(?m)^\s{0,3}#{1,6}\s+")
        .replace_all(&s, "")
        .into_owned();
    s = re(&QUOTE_RE, r"(?m)^\s*>\s?")
        .replace_all(&s, "")
        .into_owned();
    s = re(&BULLET_RE, r"(?m)^\s*[-*•+]\s+")
        .replace_all(&s, "")
        .into_owned();
    s = re(&NUM_LIST_RE, r"(?m)^\s*\d+\.\s+")
        .replace_all(&s, "")
        .into_owned();
    s = re(&INLINE_CODE_RE, r"`([^`]+)`")
        .replace_all(&s, "$1")
        .into_owned();
    s = re(&BOLD_AST_RE, r"\*\*([^*]+)\*\*")
        .replace_all(&s, "$1")
        .into_owned();
    s = re(&BOLD_UND_RE, r"__([^_]+)__")
        .replace_all(&s, "$1")
        .into_owned();
    s = re(&ITAL_AST_RE, r"(^|[^[:alnum:]_])\*([^*]+)\*([^[:alnum:]_]|$)")
        .replace_all(&s, "${1}${2}${3}")
        .into_owned();
    s = re(&ITAL_UND_RE, r"(^|[^[:alnum:]_])_([^_]+)_([^[:alnum:]_]|$)")
        .replace_all(&s, "${1}${2}${3}")
        .into_owned();
    s = re(&STRIKE_RE, r"~~([^~]+)~~")
        .replace_all(&s, "$1")
        .into_owned();
    s = re(&NL_MULTI_RE, r"\n{2,}")
        .replace_all(&s, ". ")
        .into_owned();
    s = s.replace('\n', ". ");
    s = re(&DOT_DUP_RE, r"\.\s*\.")
        .replace_all(&s, ".")
        .into_owned();
    s = re(&COMMA_DUP_RE, r",\s*,+")
        .replace_all(&s, ",")
        .into_owned();
    let mut s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s = s.trim_matches(|c: char| c.is_whitespace() || c == ',' || c == ';').to_string();

    let char_len = s.chars().count();
    if max_chars > 40 && char_len > max_chars {
        let mut cut: String = s.chars().take(max_chars - 30).collect();
        let best_sep = [". ", "? ", "! "]
            .iter()
            .filter_map(|sep| cut.rfind(sep))
            .max();
        if let Some(pos) = best_sep {
            if cut[..pos].chars().count() > max_chars / 2 {
                cut.truncate(pos + 1);
            } else if let Some(sp) = cut.rfind(' ') {
                cut.truncate(sp);
                cut = cut.trim_end_matches(|c: char| matches!(c, ',' | ';' | ':')).to_string();
                cut.push('.');
            }
        } else if let Some(sp) = cut.rfind(' ') {
            cut.truncate(sp);
            cut = cut.trim_end_matches(|c: char| matches!(c, ',' | ';' | ':')).to_string();
            cut.push('.');
        }
        s = format!("{} Te dejé el resto en pantalla.", cut);
    }
    s
}

// ── Level 2 Detection ────────────────────────────────────────────────────────

pub fn detect_level2(text: &str, force_deep: bool) -> (bool, String) {
    static STRIP_RE: OnceLock<Regex> = OnceLock::new();
    let raw = text.trim();
    if force_deep {
        return (true, raw.to_string());
    }
    let f = fold_text(raw);
    let patterns = [
        r"\b(?:modo\s+profundo|deep\s+mode)\b",
        r"\b(?:piensa|razona|analiza|investiga)\s+(?:a\s+fondo|profundo|en\s+profundidad|bien\s+a\s+fondo)\b",
        r"\banalisis\s+profundo\b",
        r"\b(?:usa|con)\s+(?:neon|el\s+orquestador|orquestador|pro|nivel\s+2|nivel\s+dos)\b",
        r"\b(?:escala|sube)\s+(?:a\s+)?(?:nivel\s+2|nivel\s+dos|profundo|neon)\b",
        r"^\s*profundiza(?:\s+en\b|\s+sobre\b|\s*$)",
    ];
    let matched = patterns
        .iter()
        .any(|p| Regex::new(p).map(|rx| rx.is_match(&f)).unwrap_or(false));
    if !matched {
        return (false, raw.to_string());
    }
    let cleaned = re(
        &STRIP_RE,
        r"(?i)^(?:en\s+)?(?:modo\s+profundo|deep\s+mode|usa\s+neon|con\s+neon|usa\s+el\s+orquestador|nivel\s+2)[\s,:;\-]+",
    )
    .replace(raw, "")
    .trim()
    .to_string();
    if fold_text(&cleaned) == "profundiza" || cleaned.is_empty() {
        return (
            true,
            "Profundiza y verifica con máximo detalle mi petición anterior.".to_string(),
        );
    }
    (true, cleaned)
}

// ── Pending WhatsApp Conversational Reply / Send / Call / Disambig Classifiers ─

pub fn match_pending_send_reply(text: &str, has_pending_send: bool) -> Option<LocalIntent> {
    static YES_RE: OnceLock<Regex> = OnceLock::new();
    static NO_RE: OnceLock<Regex> = OnceLock::new();
    static APPEND_RE: OnceLock<Regex> = OnceLock::new();
    static REPLACE_RE: OnceLock<Regex> = OnceLock::new();
    static RECIP_RE: OnceLock<Regex> = OnceLock::new();
    if !has_pending_send {
        return None;
    }
    let raw = text.trim();
    let f = clean_folded(raw);
    if f.is_empty() {
        return None;
    }
    if re(
        &YES_RE,
        r"^(?:si|si\s+por\s+favor|por\s+favor|confirmo|confirmar|envialo|mandalo|envia|manda|dale|claro|va|ok|okay|adelante|si\s+envialo|si\s+mandalo|si\s+confirmo)$",
    )
    .is_match(&f)
    {
        return Some(LocalIntent::empty("wa_send_confirm"));
    }
    if re(
        &NO_RE,
        r"^(?:no|no\s+gracias|cancela|cancelar|no\s+lo\s+envies|no\s+lo\s+mandes|dejalo(?:\s+asi)?|deten|olvida|olvidalo)$",
    )
    .is_match(&f)
    {
        return Some(LocalIntent::empty("wa_send_cancel"));
    }
    let raw_trimmed = trim_edge_punct(raw);
    if let Some(caps) = re(
        &APPEND_RE,
        r"(?i)^(?:agr[eé]gale|a[nñ][aá]dele|agrega|a[nñ]ade|ponle\s+tambi[eé]n|tambi[eé]n\s+dile)\s*(?:que|:)?\s*(.+)$",
    )
    .captures(raw_trimmed)
    {
        let extra = caps[1].trim();
        if !extra.is_empty() {
            return Some(LocalIntent::with_str("wa_send_edit_append", "extra", extra));
        }
    }
    if let Some(caps) = re(
        &REPLACE_RE,
        r"(?i)^(?:(?:no[,\s]+)?mejor\s+(?:dile|escr[ií]bele|ponle|m[aá]ndale)|en\s+vez\s+de\s+eso\s+dile|c[aá]mbialo\s+(?:a|por)|mejor\s+que\s+diga)\s*(?:que|:)?\s*(.+)$",
    )
    .captures(raw_trimmed)
    {
        let msg = caps[1].trim();
        if !msg.is_empty() {
            return Some(LocalIntent::with_str("wa_send_edit_replace", "message", msg));
        }
    }
    if let Some(caps) = re(
        &RECIP_RE,
        r"(?i)^(?:mejor\s+(?:a|para)|m[aá]ndaselo\s+a|env[ií]aselo\s+a|c[aá]mbialo\s+para)\s+(.+)$",
    )
    .captures(raw_trimmed)
    {
        let contact = trim_edge_punct(&caps[1]);
        if !contact.is_empty() && contact.split_whitespace().count() <= 5 {
            return Some(LocalIntent::with_str("wa_send_edit_recipient", "name", contact));
        }
    }
    None
}

pub fn match_pending_call_reply(text: &str, has_pending_call: bool) -> Option<LocalIntent> {
    static YES_RE: OnceLock<Regex> = OnceLock::new();
    static NO_RE: OnceLock<Regex> = OnceLock::new();
    if !has_pending_call {
        return None;
    }
    let f = clean_folded(text);
    if f.is_empty() {
        return None;
    }
    if re(
        &YES_RE,
        r"^(?:si|si\s+por\s+favor|por\s+favor|confirmo|confirmar|llama|llamalo|llamala|llamale|marca|marcale|dale|claro|va|ok|okay|adelante|si\s+llama|si\s+marca|si\s+confirmo)$",
    )
    .is_match(&f)
    {
        return Some(LocalIntent::empty("call_confirm"));
    }
    if re(
        &NO_RE,
        r"^(?:no|no\s+gracias|cancela|cancelar|no\s+llames|no\s+marques|dejalo(?:\s+asi)?|deten|olvida|olvidalo)$",
    )
    .is_match(&f)
    {
        return Some(LocalIntent::empty("call_cancel"));
    }
    if f.contains("whatsapp") {
        let mut params = Map::new();
        params.insert("channel".to_string(), Value::String("whatsapp".to_string()));
        params.insert(
            "video".to_string(),
            Value::Bool(f.contains("video") || f.contains("camara")),
        );
        return Some(LocalIntent {
            action: "call_edit".to_string(),
            params,
        });
    }
    if f.contains("facetime") {
        let video = f.contains("video") || f.contains("camara");
        let mut params = Map::new();
        params.insert(
            "channel".to_string(),
            Value::String(if video { "facetime" } else { "facetime_audio" }.to_string()),
        );
        params.insert("video".to_string(), Value::Bool(video));
        return Some(LocalIntent {
            action: "call_edit".to_string(),
            params,
        });
    }
    if f.contains("telefono") || f.contains("celular") || f.contains("normal") {
        let mut params = Map::new();
        params.insert("channel".to_string(), Value::String("phone".to_string()));
        params.insert("video".to_string(), Value::Bool(false));
        return Some(LocalIntent {
            action: "call_edit".to_string(),
            params,
        });
    }
    if f.contains("videollamada") || f.contains("con video") {
        let mut params = Map::new();
        params.insert("channel".to_string(), Value::String(String::new()));
        params.insert("video".to_string(), Value::Bool(true));
        return Some(LocalIntent {
            action: "call_edit".to_string(),
            params,
        });
    }
    None
}

pub fn match_pending_disambig_reply(
    text: &str,
    candidate_names: &[String],
) -> Option<LocalIntent> {
    if candidate_names.is_empty() {
        return None;
    }
    let f = clean_folded(text);
    if f.is_empty() {
        return None;
    }
    if matches!(
        f.as_str(),
        "no" | "cancela" | "cancelar" | "ninguno" | "ninguna" | "olvidalo" | "dejalo"
    ) {
        return Some(LocalIntent::empty("disambig_cancel"));
    }
    let idx: Option<usize> = match f.as_str() {
        "1" | "uno" | "el primero" | "la primera" | "primero" | "primera" | "el 1" => Some(0),
        "2" | "dos" | "el segundo" | "la segunda" | "segundo" | "segunda" | "el 2" => Some(1),
        "3" | "tres" | "el tercero" | "la tercera" | "tercero" | "tercera" | "el 3" => Some(2),
        _ => None,
    };
    if let Some(i) = idx {
        if i < candidate_names.len() {
            return Some(LocalIntent::with_i64("disambig_select", "index", i as i64));
        }
    }
    // Check if user said the distinguishing name of one candidate
    let cleaned_pick = f
        .trim_start_matches("a ")
        .trim_start_matches("el de ")
        .trim_start_matches("con ")
        .trim();
    if cleaned_pick.chars().count() >= 2 && cleaned_pick.split_whitespace().count() <= 5 {
        let mut best: Option<(usize, i32)> = None;
        let mut tied = false;
        for (i, cname) in candidate_names.iter().enumerate() {
            let cf = fold_text(cname);
            let sc = if cf == cleaned_pick {
                100
            } else if cf.contains(cleaned_pick) || cleaned_pick.contains(&cf) {
                70
            } else {
                0
            };
            if sc > 0 {
                match best {
                    None => {
                        best = Some((i, sc));
                        tied = false;
                    }
                    Some((_, bs)) if sc > bs => {
                        best = Some((i, sc));
                        tied = false;
                    }
                    Some((_, bs)) if sc == bs => {
                        tied = true;
                    }
                    _ => {}
                }
            }
        }
        if !tied {
            if let Some((i, _)) = best {
                return Some(LocalIntent::with_i64("disambig_select", "index", i as i64));
            }
        }
    }
    None
}

pub fn match_pending_wa_reply(text: &str, has_pending: bool) -> Option<LocalIntent> {
    static YES_RE: OnceLock<Regex> = OnceLock::new();
    static NO_RE: OnceLock<Regex> = OnceLock::new();
    if !has_pending {
        return None;
    }
    let f = clean_folded(text);
    if f.is_empty() {
        return None;
    }
    if re(
        &YES_RE,
        r"^(?:si|si\s+por\s+favor|por\s+favor|claro|dale|va|andale|ok|okay|bueno|leelo|leelos|leemelo|leemelos|lee\s+(?:el\s+mensaje|los\s+mensajes)|dime\s+que\s+dice(?:n)?|que\s+dice(?:n)?)$",
    )
    .is_match(&f)
    {
        return Some(LocalIntent::empty("wa_read_pending"));
    }
    if re(
        &NO_RE,
        r"^(?:no|no\s+gracias|gracias|luego|despues|mas\s+tarde|ahorita\s+no|ahora\s+no|dejalo(?:\s+asi)?|ignoralo|no\s+hace\s+falta)$",
    )
    .is_match(&f)
    {
        return Some(LocalIntent::empty("wa_dismiss_pending"));
    }
    None
}

// ── Level 0 Classifier ───────────────────────────────────────────────────────

fn parse_spanish_num(tok: &str) -> Option<i64> {
    let t = fold_text(tok);
    if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
        let v = t.parse::<i64>().ok()?;
        return if (1..=10).contains(&v) { Some(v) } else { None };
    }
    match t.as_str() {
        "uno" | "una" => Some(1),
        "dos" => Some(2),
        "tres" => Some(3),
        "cuatro" => Some(4),
        "cinco" => Some(5),
        "seis" => Some(6),
        "siete" => Some(7),
        "ocho" => Some(8),
        "nueve" => Some(9),
        "diez" => Some(10),
        _ => None,
    }
}

fn eq_preset_canon(raw: &str) -> Option<&'static str> {
    match raw {
        "standard" | "estandar" => Some("Standard"),
        "bass boost" | "bajos" => Some("Bass Boost"),
        "vocal" | "voz" => Some("Vocal"),
        "acoustic" | "acustico" => Some("Acoustic"),
        "studio" | "estudio" => Some("Studio"),
        "night" | "noche" => Some("Night"),
        _ => None,
    }
}

fn first_nonempty_group(caps: &regex::Captures<'_>) -> String {
    for i in 1..caps.len() {
        if let Some(m) = caps.get(i) {
            let s = m.as_str().trim();
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    String::new()
}

pub fn match_level0(text: &str) -> Option<LocalIntent> {
    static AGENTIC_GUARD: OnceLock<Regex> = OnceLock::new();
    static INFO_Q_GUARD: OnceLock<Regex> = OnceLock::new();
    static COMPOUND_Y_RE: OnceLock<Regex> = OnceLock::new();
    static MEM_ADD_RE: OnceLock<Regex> = OnceLock::new();
    static MEM_CORE_RE: OnceLock<Regex> = OnceLock::new();
    static MEM_QUERY_RE: OnceLock<Regex> = OnceLock::new();
    static MEM_LIST_RE: OnceLock<Regex> = OnceLock::new();
    static MEM_FORGET_RE: OnceLock<Regex> = OnceLock::new();
    static CALL_WA_VID_RE: OnceLock<Regex> = OnceLock::new();
    static CALL_FT_VID_RE: OnceLock<Regex> = OnceLock::new();
    static CALL_VID_AUTO_RE: OnceLock<Regex> = OnceLock::new();
    static CALL_FT_AUD_RE: OnceLock<Regex> = OnceLock::new();
    static CALL_WA_AUD_RE: OnceLock<Regex> = OnceLock::new();
    static CALL_PHONE_RE: OnceLock<Regex> = OnceLock::new();
    static CALL_AUTO_RE: OnceLock<Regex> = OnceLock::new();
    static CALL_LAST_RE: OnceLock<Regex> = OnceLock::new();
    static WA_FAV_ADD_RE: OnceLock<Regex> = OnceLock::new();
    static WA_FAV_REM_RE: OnceLock<Regex> = OnceLock::new();
    static WA_OPEN_RE: OnceLock<Regex> = OnceLock::new();
    static WA_LAST_RE: OnceLock<Regex> = OnceLock::new();
    static WA_SEND_RE1: OnceLock<Regex> = OnceLock::new();
    static WA_SEND_RE2: OnceLock<Regex> = OnceLock::new();
    static WA_SEND_RE3: OnceLock<Regex> = OnceLock::new();
    static WA_SEND_RE4: OnceLock<Regex> = OnceLock::new();
    static WA_REPLY_LAST_RE: OnceLock<Regex> = OnceLock::new();
    static PLAY_RE: OnceLock<Regex> = OnceLock::new();
    static PLAY_BAD_RE: OnceLock<Regex> = OnceLock::new();
    static VOL_REL_RE: OnceLock<Regex> = OnceLock::new();
    static VOL_ABS_RE: OnceLock<Regex> = OnceLock::new();
    static BT_RE: OnceLock<Regex> = OnceLock::new();
    static EQ_PRESET_RE: OnceLock<Regex> = OnceLock::new();
    static WS_RE: OnceLock<Regex> = OnceLock::new();

    let raw = text.trim();
    if raw.is_empty() {
        return None;
    }
    let f_clean = clean_folded(raw);
    if f_clean.is_empty() {
        return None;
    }

    let raw_trimmed = trim_edge_punct(raw);
    let raw_mem = raw.trim_matches(|c: char| c.is_whitespace() || matches!(c, '¿' | '?' | '¡' | '!'));

    // 0a. Persistent memory: core profile, add, query, list, forget (never "recuérdame" or "olvida todo")
    if let Some(caps) = re(
        &MEM_CORE_RE,
        r"(?i)^(?:guarda|anota)\s+en\s+(?:tu\s+|mi\s+)?perfil(?:\s+que)?\s+(.+)$",
    )
    .captures(raw_mem)
    {
        let mem_text = caps[1].trim().trim_end_matches('.').trim();
        if !mem_text.is_empty() {
            let mut params = Map::new();
            params.insert("text".to_string(), Value::String(mem_text.to_string()));
            params.insert("category".to_string(), Value::String("core".to_string()));
            return Some(LocalIntent {
                action: "memory_add".to_string(),
                params,
            });
        }
    }
    if let Some(caps) = re(
        &MEM_ADD_RE,
        r"(?i)^(?:recuerda\s+que|acu[eé]rdate\s+(?:de\s+)?que|guarda\s+en\s+(?:tu\s+)?memoria(?:\s+que)?|anota\s+en\s+(?:tu\s+)?memoria(?:\s+que)?)\s+(.+)$",
    )
    .captures(raw_mem)
    {
        let mem_text = caps[1].trim().trim_end_matches('.').trim();
        if !mem_text.is_empty() {
            return Some(LocalIntent::with_str("memory_add", "text", mem_text));
        }
    }
    if let Some(caps) = re(
        &MEM_FORGET_RE,
        r"(?i)^(?:olvida\s+(?:que|lo\s+de)\s+|(?:borra|elimina|quita|olvida)\s+de\s+(?:tu\s+)?memoria\s+(?:que\s+|lo\s+de\s+)?)(.+)$",
    )
    .captures(raw_mem)
    {
        let target = caps[1].trim().trim_end_matches('.').trim();
        if !target.is_empty() {
            return Some(LocalIntent::with_str("memory_forget", "query", target));
        }
    }
    if re(
        &MEM_LIST_RE,
        r"^(?:que\s+(?:tienes|guardas)\s+en\s+(?:tu\s+)?memoria|muestrame\s+tu\s+memoria|lee\s+tu\s+memoria|que\s+recuerdas\s+de\s+mi)$",
    )
    .is_match(&f_clean)
    {
        return Some(LocalIntent::with_str("memory_query", "query", ""));
    }
    if let Some(caps) = re(
        &MEM_QUERY_RE,
        r"(?i)^(?:qu[eé]\s+recuerdas\s+(?:sobre|de)\s+|qu[eé]\s+sabes\s+(?:sobre|de)\s+mi\s+|qu[eé]\s+tienes\s+guardado\s+(?:sobre|de)\s+|busca\s+en\s+(?:tu\s+)?memoria\s+(?:sobre\s+)?)(.+)$",
    )
    .captures(raw_trimmed)
    {
        let q = trim_edge_punct(&caps[1]);
        if !q.is_empty() && q.split_whitespace().count() <= 6 {
            return Some(LocalIntent::with_str("memory_query", "query", q));
        }
    }

    // 0a1. Phone / FaceTime / WhatsApp Calling (mandatory confirmation before dialing!)
    if let Some(caps) = re(
        &CALL_WA_VID_RE,
        r"(?i)^(?:haz\s+una\s+|inicia\s+una\s+)?videollamada\s+(?:a\s+|con\s+)?(.+?)\s+(?:por|en)\s+whatsapp$|^(?:haz\s+una\s+)?videollamada\s+(?:por|en)\s+whatsapp\s+(?:a\s+|con\s+)(.+)$",
    )
    .captures(raw_trimmed)
    {
        let c = trim_edge_punct(&first_nonempty_group(&caps)).to_string();
        if !c.is_empty() && c.split_whitespace().count() <= 6 {
            let mut params = Map::new();
            params.insert("name".to_string(), Value::String(c));
            params.insert("channel".to_string(), Value::String("whatsapp".to_string()));
            params.insert("video".to_string(), Value::Bool(true));
            return Some(LocalIntent { action: "call_draft".to_string(), params });
        }
    }
    if let Some(caps) = re(
        &CALL_FT_VID_RE,
        r"(?i)^(?:(?:haz\s+una\s+)?videollamada\s+(?:a\s+|con\s+)?(.+?)\s+por\s+facetime|(?:haz\s+una\s+)?videollamada\s+por\s+facetime\s+(?:a\s+|con\s+)(.+)|facetime\s+(?:con\s+|a\s+)(.+))$",
    )
    .captures(raw_trimmed)
    {
        let c = trim_edge_punct(&first_nonempty_group(&caps)).to_string();
        if !c.is_empty() && c.split_whitespace().count() <= 6 {
            let mut params = Map::new();
            params.insert("name".to_string(), Value::String(c));
            params.insert("channel".to_string(), Value::String("facetime".to_string()));
            params.insert("video".to_string(), Value::Bool(true));
            return Some(LocalIntent { action: "call_draft".to_string(), params });
        }
    }
    if let Some(caps) = re(
        &CALL_VID_AUTO_RE,
        r"(?i)^(?:haz\s+una\s+|inicia\s+una\s+)?videollamada\s+(?:a|con)\s+(.+)$",
    )
    .captures(raw_trimmed)
    {
        let c = trim_edge_punct(&caps[1]).to_string();
        let cf = fold_text(&c);
        if !c.is_empty()
            && c.split_whitespace().count() <= 5
            && !cf.contains(" para ")
            && !cf.contains(" porque ")
            && !cf.contains(" cuando ")
        {
            let mut params = Map::new();
            params.insert("name".to_string(), Value::String(c));
            params.insert("channel".to_string(), Value::String("auto".to_string()));
            params.insert("video".to_string(), Value::Bool(true));
            return Some(LocalIntent { action: "call_draft".to_string(), params });
        }
    }
    if let Some(caps) = re(
        &CALL_FT_AUD_RE,
        r"(?i)^(?:facetime\s+(?:de\s+)?audio\s+(?:a|con)\s+(.+)|(?:llama|ll[aá]male|marca|m[aá]rcale)\s+a\s+(.+?)\s+por\s+facetime(?:\s+audio)?)$",
    )
    .captures(raw_trimmed)
    {
        let c = trim_edge_punct(&first_nonempty_group(&caps)).to_string();
        if !c.is_empty() && c.split_whitespace().count() <= 6 {
            let mut params = Map::new();
            params.insert("name".to_string(), Value::String(c));
            params.insert("channel".to_string(), Value::String("facetime_audio".to_string()));
            params.insert("video".to_string(), Value::Bool(false));
            return Some(LocalIntent { action: "call_draft".to_string(), params });
        }
    }
    if let Some(caps) = re(
        &CALL_WA_AUD_RE,
        r"(?i)^(?:(?:llama|ll[aá]male|marca|m[aá]rcale)\s+a\s+(.+?)\s+(?:por|en)\s+whatsapp|(?:haz\s+una\s+)?llamada(?:\s+de\s+voz)?\s+(?:de|por|en)\s+whatsapp\s+a\s+(.+)|(?:haz\s+una\s+)?llamada\s+a\s+(.+?)\s+(?:por|en)\s+whatsapp)$",
    )
    .captures(raw_trimmed)
    {
        let c = trim_edge_punct(&first_nonempty_group(&caps)).to_string();
        if !c.is_empty() && c.split_whitespace().count() <= 6 {
            let mut params = Map::new();
            params.insert("name".to_string(), Value::String(c));
            params.insert("channel".to_string(), Value::String("whatsapp".to_string()));
            params.insert("video".to_string(), Value::Bool(false));
            return Some(LocalIntent { action: "call_draft".to_string(), params });
        }
    }
    if let Some(caps) = re(
        &CALL_PHONE_RE,
        r"(?i)^(?:llama|ll[aá]male|marca|m[aá]rcale)\s+(?:a|al)\s+(.+?)\s+por\s+(?:tel[eé]fono|celular)$",
    )
    .captures(raw_trimmed)
    {
        let c = trim_edge_punct(&caps[1]).to_string();
        if !c.is_empty() && c.split_whitespace().count() <= 6 {
            let mut params = Map::new();
            params.insert("name".to_string(), Value::String(c));
            params.insert("channel".to_string(), Value::String("phone".to_string()));
            params.insert("video".to_string(), Value::Bool(false));
            return Some(LocalIntent { action: "call_draft".to_string(), params });
        }
    }
    if let Some(caps) = re(
        &CALL_AUTO_RE,
        r"(?i)^(?:(?:llama|ll[aá]male|marca|m[aá]rcale)\s+(?:a|al)\s+|(?:haz|hacer)\s+una\s+llamada\s+(?:a|al)\s+)(.+)$",
    )
    .captures(raw_trimmed)
    {
        let c = trim_edge_punct(&caps[1]).to_string();
        let cf = fold_text(&c);
        if !c.is_empty()
            && c.split_whitespace().count() <= 5
            && !cf.contains(" para ")
            && !cf.contains(" porque ")
            && !cf.contains(" cuando ")
        {
            let mut params = Map::new();
            params.insert("name".to_string(), Value::String(c));
            params.insert("channel".to_string(), Value::String("auto".to_string()));
            params.insert("video".to_string(), Value::Bool(false));
            return Some(LocalIntent { action: "call_draft".to_string(), params });
        }
    }
    if let Some(caps) = re(
        &CALL_LAST_RE,
        r"(?i)^(?:ll[aá]male|ll[aá]malo|ll[aá]mala|m[aá]rcale)(?:\s+(?:por|en)\s+(whatsapp|facetime|tel[eé]fono))?$",
    )
    .captures(raw_trimmed)
    {
        let ch_raw = caps.get(1).map(|m| fold_text(m.as_str())).unwrap_or_default();
        let ch = match ch_raw.as_str() {
            "whatsapp" => "whatsapp",
            "facetime" => "facetime_audio",
            "telefono" => "phone",
            _ => "auto",
        };
        let mut params = Map::new();
        params.insert("channel".to_string(), Value::String(ch.to_string()));
        params.insert("video".to_string(), Value::Bool(false));
        return Some(LocalIntent { action: "call_last".to_string(), params });
    }

    // 0a2. WhatsApp favorites add / remove (preserve accents from raw)
    if let Some(caps) = re(
        &WA_FAV_ADD_RE,
        r"(?i)^(?:(?:agrega|a[nñ]ade|pon)\s+a\s+(.+?)\s+a\s+(?:mis\s+)?favoritos\s+(?:de\s+|en\s+)?whatsapp|av[ií]same\s+cuando\s+(?:me\s+)?escriba\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|av[ií]same\s+de\s+(.+?)\s+(?:en|por)\s+whatsapp)$",
    )
    .captures(raw_trimmed)
    {
        let raw_c = first_nonempty_group(&caps);
        let contact = trim_edge_punct(&raw_c);
        if !contact.is_empty() && contact.split_whitespace().count() <= 6 {
            return Some(LocalIntent::with_str("wa_fav_add", "name", contact));
        }
    }
    if let Some(caps) = re(
        &WA_FAV_REM_RE,
        r"(?i)^(?:(?:quita|elimina|saca)\s+a\s+(.+?)\s+de\s+(?:mis\s+)?favoritos\s+(?:de\s+|en\s+)?whatsapp|(?:ya\s+no\s+me\s+avises|deja\s+de\s+avisarme)\s+de\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?)$",
    )
    .captures(raw_trimmed)
    {
        let raw_c = first_nonempty_group(&caps);
        let contact = trim_edge_punct(&raw_c);
        if !contact.is_empty() && contact.split_whitespace().count() <= 6 {
            return Some(LocalIntent::with_str("wa_fav_remove", "name", contact));
        }
    }

    // 0a3. WhatsApp open chat / last message from contact
    if let Some(caps) = re(
        &WA_OPEN_RE,
        r"(?i)^(?:abre|abrir)\s+(?:whatsapp\s+(?:con|de)\s+|el\s+chat\s+(?:de|con)\s+)(.+)$",
    )
    .captures(raw_trimmed)
    {
        let contact = trim_edge_punct(&caps[1]);
        if !contact.is_empty() && contact.split_whitespace().count() <= 6 {
            return Some(LocalIntent::with_str("wa_open", "name", contact));
        }
    }
    if let Some(caps) = re(
        &WA_LAST_RE,
        r"(?i)^(?:qu[eé]\s+me\s+escribi[oó]\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|[uú]ltimo\s+mensaje\s+de\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|l[eé]e(?:me)?\s+(?:el\s+mensaje|los\s+mensajes|lo\s+que\s+(?:me\s+)?escribi[oó])\s+de\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|l[eé]eme\s+lo\s+que\s+(?:me\s+)?escribi[oó]\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|qu[eé]\s+dice\s+(?:el\s+mensaje\s+de\s+)?(.+?)\s+(?:en|por)\s+whatsapp|qu[eé]\s+dijo\s+(.+?)\s+(?:en|por)\s+whatsapp)$",
    )
    .captures(raw_trimmed)
    {
        let raw_c = first_nonempty_group(&caps);
        let contact = trim_edge_punct(&raw_c);
        if !contact.is_empty() && contact.split_whitespace().count() <= 6 {
            return Some(LocalIntent::with_str("wa_last_from", "name", contact));
        }
    }

    // 0a4. WhatsApp send / reply draft (mandatory confirmation before sending!)
    let send_patterns: [(&OnceLock<Regex>, &str); 4] = [
        (
            &WA_SEND_RE1,
            r"(?i)^(?:m[aá]ndale|manda|env[ií]ale|env[ií]a)\s+(?:un\s+)?(?:mensaje(?:\s+(?:de|por)\s+whatsapp)?|whatsapp)\s+a\s+(.+?)\s*(?:diciendo(?:\s+que)?|que\s+diga|:)\s*(.+)$",
        ),
        (
            &WA_SEND_RE2,
            r"(?i)^(?:dile|escr[ií]bele)\s+a\s+(.+?)\s+(?:por|en)\s+whatsapp\s+(?:que|diciendo(?:\s+que)?|:)\s*(.+)$",
        ),
        (
            &WA_SEND_RE3,
            r"(?i)^escr[ií]bele\s+a\s+(.+?)\s+(?:diciendo(?:\s+que)?|que\s+diga|:)\s*(.+)$",
        ),
        (
            &WA_SEND_RE4,
            r"(?i)^(?:resp[oó]ndele|cont[eé]stale)\s+a\s+(.+?)\s+(?:por\s+whatsapp\s+)?(?:que|diciendo(?:\s+que)?|:)\s*(.+)$",
        ),
    ];
    for (cell, pat) in send_patterns {
        if let Some(caps) = re(cell, pat).captures(raw_trimmed) {
            let contact = trim_edge_punct(&caps[1]);
            let msg = caps[2].trim();
            if !contact.is_empty() && contact.split_whitespace().count() <= 6 && !msg.is_empty() {
                let mut params = Map::new();
                params.insert("name".to_string(), Value::String(contact.to_string()));
                params.insert("message".to_string(), Value::String(msg.to_string()));
                return Some(LocalIntent {
                    action: "wa_send_draft".to_string(),
                    params,
                });
            }
        }
    }
    if let Some(caps) = re(
        &WA_REPLY_LAST_RE,
        r"(?i)^(?:resp[oó]ndele|cont[eé]stale)\s+(?:por\s+whatsapp\s+)?(?:que|diciendo(?:\s+que)?|:)\s*(.+)$",
    )
    .captures(raw_trimmed)
    {
        let msg = caps[1].trim();
        if !msg.is_empty() {
            return Some(LocalIntent::with_str("wa_reply_last", "message", msg));
        }
    }

    // 0b. One-phrase routines ("modo estudio", "modo descanso")
    if Regex::new(
        r"^(?:(?:activa|pon|inicia|entra\s+en|empieza)\s+)?(?:el\s+)?modo\s+(?:estudio|estudiar|foco|concentracion|enfoque)$",
    )
    .unwrap()
    .is_match(&f_clean)
    {
        return Some(LocalIntent::with_str("routine", "name", "estudio"));
    }
    if Regex::new(r"^(?:(?:activa|pon|inicia|entra\s+en)\s+)?(?:el\s+)?modo\s+(?:descanso|relax|break)$")
        .unwrap()
        .is_match(&f_clean)
        || Regex::new(r"^(?:termina|sal\s+del|desactiva|apaga)\s+(?:el\s+)?modo\s+(?:estudio|foco|concentracion)$")
            .unwrap()
            .is_match(&f_clean)
    {
        return Some(LocalIntent::with_str("routine", "name", "descanso"));
    }

    // 0c. Quick app shortcuts that may contain " y "
    if Regex::new(r"^(?:abre|abrir)\s+(?:geometria|geometry)(?:\s+(?:y|and)\s+fisica)?$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("open_geometry"));
    }
    if Regex::new(r"^(?:abre|abrir)\s+(?:el\s+)?piano$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("open_piano"));
    }

    // 0d. Instant pure standalone greetings / check-ins (strict full-string match)
    if Regex::new(
        r"^(?:hola|holi|hey|ey|que\s+tal|que\s+onda|buenos\s+dias|buen\s+dia|buenas\s+tardes|buenas\s+noches|buenas)(?:\s+ada)?$",
    )
    .unwrap()
    .is_match(&f_clean)
    {
        return Some(LocalIntent::with_str("greeting", "kind", "hello"));
    }
    if Regex::new(
        r"^(?:(?:hola|hey|buenas)\s+)?(?:como\s+estas|como\s+andas|como\s+te\s+va|que\s+tal\s+estas)(?:\s+ada)?$",
    )
    .unwrap()
    .is_match(&f_clean)
    {
        return Some(LocalIntent::with_str("greeting", "kind", "how_are_you"));
    }

    let agentic_guard = re(
        &AGENTIC_GUARD,
        r"\b(?:por\s+que|porque|como\s+funciona|explica|explicame|resumen|resume|calendario|agenda|reunion|reuniones|evento|eventos|notion|drive|correo|email|obsidian|documento|archivo|codigo|script|python|swift|rust|git|commit|analiza|investiga|compara|traduce|escribe|redacta|calcula|demuestra|modo\s+profundo|profundiza|neon|orquestador)\b",
    );
    let compound_y = re(
        &COMPOUND_Y_RE,
        r"\s+y\s+(?:revisa|abre|pon|ponme|sube|baja|subele|bajale|dime|activa|desactiva|cambia|manda|envia|crea|busca|silencia|apaga|enciende|deten|pausa|reinicia|salta)\b",
    );

    // 1. Explicit music search/play allows longer song names
    if let Some(caps) = re(
        &PLAY_RE,
        r"^(?:pon|reproduce|ponme|escuchar|busca)\s+(?:la\s+cancion\s+|musica\s+(?:de\s+)?|en\s+youtube\s+)(.+)$",
    )
    .captures(&f_clean)
    {
        let tail = caps[1].trim();
        if !tail.is_empty()
            && !matches!(tail, "el pomodoro" | "pomodoro" | "modo lectura" | "modo lock")
            && !re(&PLAY_BAD_RE, r"\b(?:calendario|agenda|notion|nota|alarma|recordatorio)\b").is_match(tail)
            && !agentic_guard.is_match(tail)
            && !compound_y.is_match(tail)
        {
            return Some(LocalIntent::with_str("yt_play_query", "query", tail));
        }
    }

    // 2. Guard against long or compound multi-part sentences
    if f_clean.split_whitespace().count() > 9 {
        return None;
    }
    if f_clean.contains(" y ") && !f_clean.contains("blanco y negro") {
        return None;
    }

    // Session reset
    if Regex::new(
        r"\b(?:nueva\s+conversacion|reinicia\s+(?:la\s+)?conversacion|olvida\s+(?:todo|esto|la\s+conversacion)|empieza\s+de\s+cero|limpia\s+(?:la\s+)?sesion)\b",
    )
    .unwrap()
    .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("session_reset"));
    }

    // Quick apps & WhatsApp (before agentic guard)
    if Regex::new(r"^(?:abre|abrir)\s+(?:mi\s+|la\s+)?nota\s+(?:diaria|de\s+hoy)$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("open_daily_note"));
    }
    if Regex::new(r"^(?:abre|abrir)\s+(?:el\s+)?(?:calendario|notion\s+calendar)$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("open_calendar"));
    }
    if Regex::new(r"^(?:abre|abrir)\s+kandly$").unwrap().is_match(&f_clean) {
        return Some(LocalIntent::empty("open_kandly"));
    }
    if Regex::new(r"^(?:abre|abrir)\s+whatsapp$").unwrap().is_match(&f_clean) {
        return Some(LocalIntent::with_str("wa_open", "name", ""));
    }
    if Regex::new(
        r"^(?:(?:ver|dime|cuales\s+son|quienes\s+son)\s+)?(?:mis\s+|la\s+lista\s+de\s+|lista\s+de\s+)?favoritos\s+de\s+whatsapp$",
    )
    .unwrap()
    .is_match(&f_clean)
        || Regex::new(r"^de\s+quien(?:es)?\s+me\s+avisas\s+en\s+whatsapp$")
            .unwrap()
            .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("wa_fav_list"));
    }
    if Regex::new(
        r"^(?:leelo|leelos|lee\s+(?:el\s+mensaje|los\s+mensajes)(?:\s+de\s+whatsapp)?|leeme\s+(?:el\s+mensaje|los\s+mensajes)(?:\s+de\s+whatsapp)?)$",
    )
    .unwrap()
    .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("wa_read_pending"));
    }
    if Regex::new(
        r"^(?:que\s+mensajes\s+me\s+llegaron|mensajes\s+pendientes(?:\s+de\s+whatsapp)?|resumen\s+pendiente\s+de\s+whatsapp|que\s+me\s+perdi\s+en\s+whatsapp)$",
    )
    .unwrap()
    .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("wa_deferred_summary"));
    }
    if Regex::new(
        r"^(?:tengo\s+(?:mensajes\s+(?:nuevos\s+|sin\s+leer\s+)?(?:de|en)\s+)?whatsapp|mensajes\s+(?:nuevos\s+|sin\s+leer\s+)?(?:de|en)\s+whatsapp|revisa\s+(?:mi\s+|el\s+)?whatsapp|quien\s+me\s+escribio(?:\s+(?:en|por)\s+whatsapp)?)$",
    )
    .unwrap()
    .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("wa_unread"));
    }
    if Regex::new(r"\b(?:libera\s+(?:la\s+)?ram|descarga\s+(?:los\s+)?modelos)\b.*\bkandly\b")
        .unwrap()
        .is_match(&f_clean)
        || Regex::new(r"\bkandly\b.*\b(?:libera|descarga\s+modelos)\b")
            .unwrap()
            .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("kandly_unload"));
    }

    // System health check
    if Regex::new(
        r"^(?:todo\s+bien|esta\s+todo\s+bien|revisa\s+(?:el\s+)?sistema|estado\s+del\s+sistema|diagnostico(?:\s+del\s+sistema)?|como\s+esta\s+(?:el\s+)?(?:sistema|mac))$",
    )
    .unwrap()
    .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("health_check"));
    }

    // AeroSpace workspace switch
    if let Some(caps) = re(
        &WS_RE,
        r"^(?:(?:ve|ir|cambia|cambiate|pasa|llevame)\s+)?(?:(?:al|a\s+el|a)\s+)?(?:workspace|escritorio|espacio)\s+(\S+)$",
    )
    .captures(&f_clean)
    {
        if let Some(n) = parse_spanish_num(&caps[1]) {
            return Some(LocalIntent::with_i64("aerospace_workspace", "n", n));
        }
    }

    // Agentic & informational-question guards
    if agentic_guard.is_match(&f_clean)
        || re(
            &INFO_Q_GUARD,
            r"^(?:que\s+es|que\s+son|quien\s+|quienes\s+|cual\s+es|cuales\s+son|cuanto\s+(?:cuesta|vale|mide|pesa|dura)|donde\s+|cuando\s+|como\s+se\s+|dime\s+sobre|cuentame\s+sobre|hablame\s+de|que\s+significa)\b",
        )
        .is_match(&f_clean)
    {
        return None;
    }

    // Time & Date
    if Regex::new(r"^(?:que\s+hora\s+es|dime\s+la\s+hora|la\s+hora|hora\s+actual)$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("time_now"));
    }
    if Regex::new(r"^(?:que\s+(?:dia|fecha)\s+es(?:\s+hoy)?|dime\s+la\s+fecha|fecha\s+de\s+hoy)$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("date_now"));
    }

    // Battery
    if f_clean == "bateria"
        || Regex::new(
            r"\b(?:cuanta\s+bateria|nivel\s+de\s+bateria|estado\s+de\s+(?:la\s+)?bateria|como\s+esta\s+la\s+bateria)\b",
        )
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("battery_status"));
    }

    // Pomodoro
    if f_clean.contains("pomodoro") || matches!(f_clean.as_str(), "pomo" | "pomo status") {
        if Regex::new(r"\b(?:estado|como\s+va|cuanto\s+falta|tiempo|status)\b")
            .unwrap()
            .is_match(&f_clean)
        {
            return Some(LocalIntent::empty("pomo_status"));
        }
        if Regex::new(r"\b(?:salta|saltar|siguiente|skip|brinca)\b")
            .unwrap()
            .is_match(&f_clean)
        {
            return Some(LocalIntent::empty("pomo_skip"));
        }
        if Regex::new(r"\b(?:reinicia|reiniciar|resetea|reset|cero)\b")
            .unwrap()
            .is_match(&f_clean)
        {
            return Some(LocalIntent::empty("pomo_reset"));
        }
        if matches!(f_clean.as_str(), "pomodoro" | "pomo")
            || Regex::new(
                r"\b(?:pon|inicia|iniciar|empieza|empezar|comienza|arranca|activa|activar|pausa|pausar|deten|detener|para|parar|reanuda|reanudar|alterna|toggle|play|stop)\b",
            )
            .unwrap()
            .is_match(&f_clean)
        {
            return Some(LocalIntent::empty("pomo_toggle"));
        }
        return None;
    }

    // Reading Mode (Grayscale)
    if Regex::new(r"\b(?:modo\s+lectura|escala\s+de\s+grises|blanco\s+y\s+negro)\b")
        .unwrap()
        .is_match(&f_clean)
    {
        if Regex::new(r"\b(?:estado|esta\s+activo|status)\b").unwrap().is_match(&f_clean) {
            return Some(LocalIntent::empty("reading_status"));
        }
        if Regex::new(r"\b(?:activa|activar|enciende|encender|pon|habilita|prender|prende|on)\b")
            .unwrap()
            .is_match(&f_clean)
        {
            return Some(LocalIntent::empty("reading_on"));
        }
        if Regex::new(r"\b(?:desactiva|desactivar|apaga|apagar|quita|quitar|deshabilita|off|color)\b")
            .unwrap()
            .is_match(&f_clean)
        {
            return Some(LocalIntent::empty("reading_off"));
        }
        if matches!(f_clean.as_str(), "modo lectura" | "escala de grises" | "blanco y negro")
            || Regex::new(r"\b(?:cambia|alterna|toggle)\b").unwrap().is_match(&f_clean)
        {
            return Some(LocalIntent::empty("reading_toggle"));
        }
        return None;
    }
    if Regex::new(r"^(?:vuelve\s+a\s+color|pon\s+en\s+color|quita\s+el\s+blanco\s+y\s+negro)$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("reading_off"));
    }

    // Social Lock
    if Regex::new(r"\b(?:modo\s+lock|bloqueo\s+(?:social|de\s+redes)|redes\s+sociales|social\s+lock)\b")
        .unwrap()
        .is_match(&f_clean)
    {
        if Regex::new(r"\b(?:estado|esta\s+activo|status)\b").unwrap().is_match(&f_clean) {
            return Some(LocalIntent::empty("lock_status"));
        }
        if Regex::new(r"\b(?:desbloquea|desactiva|desactivar|quita|quitar|apaga|off)\b")
            .unwrap()
            .is_match(&f_clean)
        {
            return Some(LocalIntent::empty("lock_off"));
        }
        if Regex::new(r"\b(?:bloquea|activa|activar|enciende|pon|on)\b")
            .unwrap()
            .is_match(&f_clean)
        {
            return Some(LocalIntent::empty("lock_on"));
        }
        if matches!(f_clean.as_str(), "modo lock" | "social lock" | "bloqueo social" | "bloqueo de redes")
            || Regex::new(r"\b(?:cambia|alterna|toggle)\b").unwrap().is_match(&f_clean)
        {
            return Some(LocalIntent::empty("lock_toggle"));
        }
        return None;
    }

    // Volume (relative before absolute)
    if let Some(caps) = re(
        &VOL_REL_RE,
        r"\b(sube|subir|subele|aumenta|baja|bajar|bajale|reduce|disminuye)\s+(?:el\s+|al\s+)?volumen\s+(?:en\s+|un\s+|unos\s+)?(\d{1,3})(?:\s*(?:%|por\s+ciento))?$",
    )
    .captures(&f_clean)
    {
        let verb = &caps[1];
        let delta = caps[2].parse::<i64>().unwrap_or(15).clamp(1, 100);
        if matches!(verb, "sube" | "subir" | "subele" | "aumenta") {
            return Some(LocalIntent::with_i64("volume_up", "delta", delta));
        }
        return Some(LocalIntent::with_i64("volume_down", "delta", delta));
    }
    if let Some(caps) = re(
        &VOL_ABS_RE,
        r"^(?:(?:pon|ponme|ajusta|deja|fija|establece|cambia|sube|subir|subele|baja|bajar|bajale)\s+(?:el\s+|al\s+)?volumen\s+(?:a|al|en)\s+|(?:pon|ponme|ajusta|deja|fija|establece)\s+(?:el\s+)?volumen\s+|volumen\s+(?:a|al|en)\s+|volumen\s+)(\d{1,3})(?:\s*(?:%|por\s+ciento))?$",
    )
    .captures(&f_clean)
    {
        let lvl = caps[1].parse::<i64>().unwrap_or(50).clamp(0, 100);
        return Some(LocalIntent::with_i64("volume_set", "level", lvl));
    }
    if matches!(f_clean.as_str(), "sube volumen" | "mas volumen" | "subele" | "sube el volumen")
        || Regex::new(r"\b(?:sube|subir|subele|mas|aumenta)\s+(?:el\s+|al\s+)?(?:volumen|sonido|audio)\b")
            .unwrap()
            .is_match(&f_clean)
    {
        return Some(LocalIntent::with_i64("volume_up", "delta", 15));
    }
    if matches!(f_clean.as_str(), "baja volumen" | "menos volumen" | "bajale" | "baja el volumen")
        || Regex::new(r"\b(?:baja|bajar|bajale|menos|reduce|disminuye)\s+(?:el\s+|al\s+)?(?:volumen|sonido|audio)\b")
            .unwrap()
            .is_match(&f_clean)
    {
        return Some(LocalIntent::with_i64("volume_down", "delta", 15));
    }
    if Regex::new(r"^(?:silencia(?:\s+el\s+(?:volumen|audio|sonido|mac))?|mute|pon\s+en\s+silencio|sin\s+sonido)$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("volume_mute"));
    }
    if Regex::new(r"^(?:quita\s+el\s+silencio|desmutear|unmute|reactiva\s+el\s+(?:sonido|audio|volumen))$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("volume_unmute"));
    }
    if Regex::new(r"\b(?:que\s+volumen|nivel\s+de\s+volumen|como\s+esta\s+el\s+volumen)\b")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("volume_status"));
    }

    // YouTube Audio controls
    if Regex::new(r"^(?:pausa|pausar|reanuda|reanudar|play|continua)(?:\s+(?:la\s+)?(?:musica|cancion|youtube|audio))?$")
        .unwrap()
        .is_match(&f_clean)
        || Regex::new(r"^(?:pon|reproduce)\s+(?:la\s+)?musica$").unwrap().is_match(&f_clean)
    {
        return Some(LocalIntent::empty("yt_toggle"));
    }
    if Regex::new(r"^(?:deten|para|apaga|stop)\s+(?:la\s+)?(?:musica|cancion|youtube)$")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("yt_stop"));
    }
    if Regex::new(r"\b(?:siguiente\s+cancion|proxima\s+cancion|cambia\s+de\s+cancion|pasa\s+la\s+cancion|next\s+track)\b")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("yt_next"));
    }
    if Regex::new(r"\b(?:cancion\s+anterior|regresa\s+(?:la\s+)?cancion|anterior\s+cancion|previous\s+track)\b")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("yt_prev"));
    }

    // Wallpaper
    if Regex::new(r"\b(?:cambia|siguiente|rota|nuevo)\s+(?:el\s+)?(?:wallpaper|fondo(?:\s+de\s+pantalla)?)\b")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("wallpaper_next"));
    }

    // Bluetooth connect / disconnect
    if let Some(caps) = re(
        &BT_RE,
        r"^(conecta|conectar|desconecta|desconectar)\s+(?:mis\s+|los\s+|el\s+|la\s+)?(audifonos|auriculares|earbuds|bocina|buds)?\s*(.*)$",
    )
    .captures(&f_clean)
    {
        let verb = &caps[1];
        let dev_word = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let tail = caps.get(3).map(|m| m.as_str().trim()).unwrap_or("");
        if !dev_word.is_empty() || !tail.is_empty() {
            let act = if verb.starts_with("conecta") {
                "bt_connect"
            } else {
                "bt_disconnect"
            };
            return Some(LocalIntent::with_str(act, "name", tail));
        }
    }

    // Audio EQ preset (MUST precede audio_eq_toggle!)
    if let Some(caps) = re(
        &EQ_PRESET_RE,
        r"^(?:(?:pon|cambia|activa)\s+)?(?:el\s+)?(?:preset|ecualizador|eq)\s+(?:en\s+|a\s+|modo\s+)?(standard|estandar|bass boost|bajos|vocal|voz|acoustic|acustico|studio|estudio|night|noche)$",
    )
    .captures(&f_clean)
    {
        if let Some(preset) = eq_preset_canon(&caps[1]) {
            return Some(LocalIntent::with_str("audio_eq_preset", "preset", preset));
        }
    }

    // Audio EQ toggle / Mic lock / Find buds
    if matches!(f_clean.as_str(), "ecualizador" | "eq")
        || Regex::new(
            r"\b(?:activa|activar|desactiva|desactivar|enciende|apaga|pon|quita|cambia|alterna|toggle)\s+(?:el\s+)?(?:ecualizador|eq)\b",
        )
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("audio_eq_toggle"));
    }
    if Regex::new(r"\b(?:bloquea|desbloquea|alterna)\s+(?:el\s+)?microfono\b")
        .unwrap()
        .is_match(&f_clean)
    {
        return Some(LocalIntent::empty("audio_mic_toggle"));
    }
    if Regex::new(
        r"\b(?:deten|detener|para|parar|apaga|quita|stop)\s+(?:el\s+sonido\s+(?:de\s+)?)?(?:mis\s+|los\s+)?(?:audifonos|auriculares|earbuds)\b",
    )
    .unwrap()
    .is_match(&f_clean)
    {
        return Some(LocalIntent::with_str("audio_find_buds", "side", "stop"));
    }
    if Regex::new(r"\b(?:encuentra|busca|suena)\s+(?:mis\s+|los\s+)?(?:audifonos|auriculares|earbuds)\b")
        .unwrap()
        .is_match(&f_clean)
    {
        let side = if f_clean.contains("izquierd") {
            "left"
        } else if f_clean.contains("derech") {
            "right"
        } else if Regex::new(r"\b(?:deten|para|stop)\b").unwrap().is_match(&f_clean) {
            "stop"
        } else {
            "both"
        };
        return Some(LocalIntent::with_str("audio_find_buds", "side", side));
    }

    None
}
