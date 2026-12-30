//! Native macOS Accessibility (`AXUIElement`) helper for locating and pressing
//! WhatsApp Desktop's Voice / Video Call button safely without blind coordinates
//! or slow AppleScript `entire contents` traversals.
//!
//! Exit codes (for `sequoia-ada wa-ax-call`):
//! - 0: button found (and clicked unless `--dry-run`)
//! - 1: WhatsApp not running or invalid usage
//! - 2: Accessibility permission (`AXIsProcessTrusted`) missing
//! - 3: Call button could not be reliably identified (chat left open safely)

use crate::classify::fold_text;
use crate::exec::run_cmd_timeout;
use serde_json::json;
use std::collections::VecDeque;
use std::ffi::{c_void, CStr};
use std::os::raw::c_char;
use std::ptr;

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFArrayRef = *const c_void;
type AXUIElementRef = *const c_void;
type AXError = i32;
type CFIndex = isize;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_AX_ERROR_SUCCESS: AXError = 0;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFArrayGetTypeID() -> usize;
    fn CFStringCreateWithCString(
        alloc: CFTypeRef,
        c_str: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
    fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: u32) -> CFIndex;
    fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: u32,
    ) -> bool;
    fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> CFTypeRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventCreateKeyboardEvent(
        source: *const c_void,
        virtual_key: u16,
        key_down: bool,
    ) -> CFTypeRef;
    fn CGEventSetFlags(event: CFTypeRef, flags: u64);
    fn CGEventPost(tap: u32, event: CFTypeRef);
}

const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;

const VK_A: u16 = 0;
const VK_F: u16 = 3;
const VK_V: u16 = 9;
const VK_RETURN: u16 = 36;
const VK_ESCAPE: u16 = 53;
const VK_DOWN_ARROW: u16 = 125;

fn post_key(vk: u16, cmd: bool) {
    unsafe {
        let down = CGEventCreateKeyboardEvent(ptr::null(), vk, true);
        if !down.is_null() {
            if cmd {
                CGEventSetFlags(down, K_CG_EVENT_FLAG_MASK_COMMAND);
            }
            CGEventPost(K_CG_HID_EVENT_TAP, down);
            CFRelease(down);
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
        let up = CGEventCreateKeyboardEvent(ptr::null(), vk, false);
        if !up.is_null() {
            if cmd {
                CGEventSetFlags(up, K_CG_EVENT_FLAG_MASK_COMMAND);
            }
            CGEventPost(K_CG_HID_EVENT_TAP, up);
            CFRelease(up);
        }
    }
}

/// Native CoreGraphics keyboard helper for WhatsApp Desktop (no `System Events` required).
///
/// Subcommands:
///   - `paste-enter`: Cmd+V, sleep 220ms, Return
///   - `search-select`: Escape, Cmd+F, Cmd+A, Cmd+V, DownArrow, Return
///   - `dismiss-esc`: Escape
///   - `trust-check`: print `{"trusted": <bool>}` and return 0/2
pub fn run_wa_ax_send_cli(args: &[String]) -> i32 {
    let mode = args.first().map(|s| s.as_str()).unwrap_or("");
    let trusted = unsafe { AXIsProcessTrusted() };
    if mode == "trust-check" {
        println!("{}", json!({ "trusted": trusted }));
        return if trusted { 0 } else { 2 };
    }
    if !trusted {
        println!("{}", json!({ "ok": false, "error": "accessibility_denied" }));
        return 2;
    }
    match mode {
        "paste-enter" => {
            post_key(VK_V, true);
            std::thread::sleep(std::time::Duration::from_millis(220));
            post_key(VK_RETURN, false);
            println!("{}", json!({ "ok": true, "mode": mode }));
            0
        }
        "search-select" => {
            post_key(VK_ESCAPE, false);
            std::thread::sleep(std::time::Duration::from_millis(120));
            post_key(VK_F, true);
            std::thread::sleep(std::time::Duration::from_millis(280));
            post_key(VK_A, true);
            std::thread::sleep(std::time::Duration::from_millis(100));
            post_key(VK_V, true);
            std::thread::sleep(std::time::Duration::from_millis(650));
            post_key(VK_DOWN_ARROW, false);
            std::thread::sleep(std::time::Duration::from_millis(150));
            post_key(VK_RETURN, false);
            std::thread::sleep(std::time::Duration::from_millis(500));
            println!("{}", json!({ "ok": true, "mode": mode }));
            0
        }
        "dismiss-esc" => {
            post_key(VK_ESCAPE, false);
            std::thread::sleep(std::time::Duration::from_millis(150));
            println!("{}", json!({ "ok": true, "mode": mode }));
            0
        }
        _ => {
            println!("{}", json!({ "ok": false, "error": "unknown_mode" }));
            1
        }
    }
}

struct CfOwned(CFTypeRef);

impl CfOwned {
    fn from_retained(p: CFTypeRef) -> Option<Self> {
        if p.is_null() {
            None
        } else {
            Some(Self(p))
        }
    }

    fn retain(p: CFTypeRef) -> Option<Self> {
        if p.is_null() {
            None
        } else {
            unsafe { Some(Self(CFRetain(p))) }
        }
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
            self.0 = ptr::null();
        }
    }
}

fn cf_str(s: &str) -> Option<CfOwned> {
    let cs = std::ffi::CString::new(s).ok()?;
    let ptr = unsafe { CFStringCreateWithCString(ptr::null(), cs.as_ptr(), K_CF_STRING_ENCODING_UTF8) };
    CfOwned::from_retained(ptr)
}

fn cf_to_string(v: CFTypeRef) -> Option<String> {
    if v.is_null() {
        return None;
    }
    unsafe {
        if CFGetTypeID(v) != CFStringGetTypeID() {
            return None;
        }
        let len = CFStringGetLength(v);
        let max_size = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
        let mut buf: Vec<u8> = vec![0u8; max_size.max(1) as usize];
        if CFStringGetCString(
            v,
            buf.as_mut_ptr() as *mut c_char,
            buf.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
        ) {
            let s = CStr::from_ptr(buf.as_ptr() as *const c_char)
                .to_string_lossy()
                .into_owned();
            Some(s)
        } else {
            None
        }
    }
}

fn ax_copy_attr(el: AXUIElementRef, attr_name: &str) -> Option<CfOwned> {
    let key = cf_str(attr_name)?;
    let mut out: CFTypeRef = ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(el, key.0, &mut out) };
    if err == K_AX_ERROR_SUCCESS {
        CfOwned::from_retained(out)
    } else {
        None
    }
}

fn ax_attr_string(el: AXUIElementRef, attr_name: &str) -> String {
    ax_copy_attr(el, attr_name)
        .and_then(|v| cf_to_string(v.0))
        .unwrap_or_default()
}

fn ax_copy_array(el: AXUIElementRef, attr_name: &str) -> Vec<CfOwned> {
    let Some(arr) = ax_copy_attr(el, attr_name) else {
        return Vec::new();
    };
    unsafe {
        if CFGetTypeID(arr.0) != CFArrayGetTypeID() {
            return Vec::new();
        }
        let count = CFArrayGetCount(arr.0);
        let mut items = Vec::with_capacity(count.max(0) as usize);
        for i in 0..count {
            let val = CFArrayGetValueAtIndex(arr.0, i);
            if let Some(owned) = CfOwned::retain(val) {
                items.push(owned);
            }
        }
        items
    }
}

fn strip_bidi_marks(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        .collect()
}

pub fn matches_whatsapp_call_button(
    ident: &str,
    desc: &str,
    title: &str,
    help: &str,
    video: bool,
) -> bool {
    let id = ident.trim();
    if video {
        if id == "NavigationBar_VideoCallButton" {
            return true;
        }
    } else if id == "NavigationBar_CallButton" {
        return true;
    }

    // Avoid clicking unrelated tab/toolbar/chat-bar buttons when identifier is known
    if id.starts_with("TabBarButton_")
        || id.starts_with("ChatBar_")
        || id.starts_with("ChatList")
        || id == "NavigationBar_MoreButton"
        || id == "NavigationBar_NewChatButton"
        || id == "NavigationBar_HeaderViewButton"
    {
        return false;
    }

    let d = fold_text(&strip_bidi_marks(desc));
    let t = fold_text(&strip_bidi_marks(title));
    let h = fold_text(&strip_bidi_marks(help));
    let combined = format!("{} {} {}", d, t, h);

    if video {
        combined.contains("videollamada")
            || combined.contains("video call")
            || combined.contains("llamada de video")
    } else {
        if combined.contains("video") {
            return false;
        }
        combined.contains("iniciar llamada")
            || combined.contains("llamada de voz")
            || combined.contains("voice call")
            || combined.contains("audio call")
            || d == "call"
            || d == "llamar"
            || t == "call"
            || t == "llamar"
    }
}

fn find_whatsapp_pid() -> Option<i32> {
    let out = run_cmd_timeout(
        &["pgrep", "-f", r"/WhatsApp\.app/Contents/MacOS/WhatsApp$"],
        2.5,
        None,
    )
    .ok()?;
    if out.status != 0 {
        return None;
    }
    out.stdout
        .lines()
        .find_map(|ln| ln.trim().parse::<i32>().ok())
}

pub fn run_wa_ax_call_cli(args: &[String]) -> i32 {
    let mut video = false;
    let mut dry_run = false;
    let mut expect_contact: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "video" | "--video" => video = true,
            "audio" | "voice" => video = false,
            "--dry-run" => dry_run = true,
            "--expect" => {
                if let Some(v) = args.get(i + 1) {
                    if !v.trim().is_empty() {
                        expect_contact = Some(v.trim().to_string());
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }

    if !unsafe { AXIsProcessTrusted() } {
        println!("{}", json!({"ok": false, "error": "accessibility_denied"}));
        return 2;
    }

    let Some(pid) = find_whatsapp_pid() else {
        println!("{}", json!({"ok": false, "error": "whatsapp_not_running"}));
        return 1;
    };

    let Some(ax_app) = CfOwned::from_retained(unsafe { AXUIElementCreateApplication(pid) }) else {
        println!("{}", json!({"ok": false, "error": "ax_app_failed"}));
        return 1;
    };

    let windows = ax_copy_array(ax_app.0, "AXWindows");
    let Some(win) = windows.first() else {
        println!("{}", json!({"ok": false, "error": "no_window"}));
        return 3;
    };

    // Bounded BFS over AX tree, skipping heavy message/chat scroll lists so traversal stays <50ms.
    let mut queue: VecDeque<(CfOwned, usize)> = VecDeque::new();
    if let Some(w_ref) = CfOwned::retain(win.0) {
        queue.push_back((w_ref, 0));
    }

    let mut visited = 0usize;
    let mut header_name = String::new();
    let mut matched: Option<(CfOwned, String, String)> = None;

    while let Some((el, depth)) = queue.pop_front() {
        visited += 1;
        if visited > 1200 {
            break;
        }
        let role = ax_attr_string(el.0, "AXRole");
        if role == "AXButton" {
            let ident = ax_attr_string(el.0, "AXIdentifier");
            let desc = strip_bidi_marks(&ax_attr_string(el.0, "AXDescription"));
            if ident == "NavigationBar_HeaderViewButton" && !desc.trim().is_empty() {
                header_name = desc.trim().to_string();
            }
            let title = strip_bidi_marks(&ax_attr_string(el.0, "AXTitle"));
            let help = strip_bidi_marks(&ax_attr_string(el.0, "AXHelp"));
            if matched.is_none()
                && matches_whatsapp_call_button(&ident, &desc, &title, &help, video)
            {
                let label = if !desc.is_empty() {
                    desc
                } else if !title.is_empty() {
                    title
                } else {
                    help
                };
                matched = Some((el, ident, label));
                if !header_name.is_empty() || expect_contact.is_none() {
                    break;
                }
                continue;
            }
        } else if depth < 14
            && !matches!(role.as_str(), "AXScrollArea" | "AXTable" | "AXList")
        {
            for ch in ax_copy_array(el.0, "AXChildren") {
                queue.push_back((ch, depth + 1));
            }
        }
    }

    let Some((btn, ident, label)) = matched else {
        println!(
            "{}",
            json!({
                "ok": false,
                "error": "button_not_found",
                "mode": if video { "video" } else { "audio" },
                "header": header_name,
                "visited": visited,
            })
        );
        return 3;
    };

    // Safety check: if caller specified expected contact name and header is visible, warn on mismatch.
    if let Some(ref exp) = expect_contact {
        let ef = fold_text(exp);
        let hf = fold_text(&header_name);
        let lf = fold_text(&label);
        if !ef.is_empty() && !hf.is_empty() && !hf.contains(&ef) && !ef.contains(&hf) && !lf.contains(&ef) {
            // Check primary token overlap (e.g., "David Papu" vs "David")
            let e0 = ef.split_whitespace().next().unwrap_or("");
            let h0 = hf.split_whitespace().next().unwrap_or("");
            if e0.chars().count() < 3 || e0 != h0 {
                println!(
                    "{}",
                    json!({
                        "ok": false,
                        "error": "contact_mismatch",
                        "expected": exp,
                        "header": header_name,
                        "button_id": ident,
                        "button_label": label,
                    })
                );
                return 3;
            }
        }
    }

    if dry_run {
        println!(
            "{}",
            json!({
                "ok": true,
                "dry_run": true,
                "mode": if video { "video" } else { "audio" },
                "header": header_name,
                "button_id": ident,
                "button_label": label,
                "visited": visited,
            })
        );
        return 0;
    }

    let Some(press) = cf_str("AXPress") else {
        return 1;
    };
    let rc = unsafe { AXUIElementPerformAction(btn.0, press.0) };
    if rc == K_AX_ERROR_SUCCESS {
        println!(
            "{}",
            json!({
                "ok": true,
                "clicked": true,
                "mode": if video { "video" } else { "audio" },
                "header": header_name,
                "button_id": ident,
                "button_label": label,
            })
        );
        0
    } else {
        println!(
            "{}",
            json!({
                "ok": false,
                "error": "press_failed",
                "ax_error": rc,
                "button_id": ident,
            })
        );
        3
    }
}
