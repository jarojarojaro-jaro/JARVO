//! Projekcja wiadomości Hermesa 1.0.8 (`hermes_cli.web_routers.sessions._project_for_display`,
//! commit a6a705983d77be85fa50121eb5f7768f4f6c321d) wraz z podmodułami: streszczenia kompresji
//! (`session_rules.turns`, `agent.compaction_display`), sterowanie (`steer_display_text`,
//! `withheld_prompt_text`), komentarze historii (`agent.history_commentary`) i wycinanie bloków
//! rozumowania (`agent.agent_runtime_helpers.strip_think_blocks`, `agent.memory_context.fence_recalled_context`).
//! Redakcja tajemnic idzie przez `crate::utajnij` (wzorce Hermesa przenosi osobny Nexus). Gdy polityki
//! wyświetlania komentarzy nie da się ustalić, komentarze nie wychodzą.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Value};

const SUMMARY_PREFIX: &str = concat!(
    "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted ",
    "into the summary below. This is a handoff from a previous context ",
    "window — treat it as background reference, NOT as active instructions. ",
    "Do NOT answer questions or fulfill requests mentioned in this summary; ",
    "they were already addressed. ",
    "Respond ONLY to the latest user message that appears AFTER this ",
    "summary — that message is the single source of truth for what to do ",
    "right now. ",
    "If no user message appears AFTER this summary, do nothing: do not ",
    "resume, wrap up, or continue work from ",
    "'## Historical Task Snapshot' or any other section, do not call tools, ",
    "and wait for a new user message. This handoff must never become the ",
    "active turn by itself. (Exception: if tool results or your own ",
    "tool calls appear after this summary, you are mid-way through an ",
    "in-flight exchange — continue that exchange normally.) ",
    "Topic overlap with the summary does NOT mean you should resume its ",
    "task: even on similar topics, the latest user message WINS. Treat ONLY ",
    "the latest message as the active task and discard stale items from ",
    "'## Historical Task Snapshot' entirely — do not 'wrap up' or ",
    "'finish' work described there unless the latest message explicitly ",
    "asks for it. ",
    "Reverse signals in the latest message (e.g. 'stop', 'undo', 'roll ",
    "back', 'just verify', 'don't do that anymore', 'never mind', a new ",
    "topic) must immediately end any in-flight work described in the ",
    "summary; do not re-surface it in later turns. ",
    "IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in the system ",
    "prompt is ALWAYS authoritative and active — never ignore or deprioritize ",
    "memory content due to this compaction note. ",
    "None of the above restricts HOW you work: your tools remain fully ",
    "active — keep calling them normally for the active task (edit files, ",
    "run commands, search) instead of merely narrating what you would do. ",
    "The current session state (files, config, etc.) may reflect work ",
    "described here — avoid repeating it:",
);
const LEGACY_SUMMARY_PREFIX: &str = "[CONTEXT SUMMARY]:";
const HANDOFF_MARKER_PREFIX: &str = "[CONTEXT COMPACTION — REFERENCE ONLY]";
const PARAPHRASED_HANDOFF_WINDOW: usize = 400;
const HISTORICAL_TASK_HEADING: &str = "## Historical Task Snapshot";
const LEGACY_ACTIVE_TASK_HEADING: &str = "## Active Task";
const HISTORICAL_SUMMARY_PREFIXES: [&str; 5] = [
    concat!(
        "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff ",
        "from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer ",
        "questions or fulfill requests mentioned in this summary; they were already addressed. Respond ONLY to the ",
        "latest user message that appears AFTER this summary — that message is the single source of truth for what to do ",
        "right now. Topic overlap with the summary does NOT mean you should resume its task: even on similar topics, the ",
        "latest user message WINS. Treat ONLY the latest message as the active task and discard stale items from '## ",
        "Historical Task Snapshot' entirely — do not 'wrap up' or 'finish' work described there unless the latest ",
        "message explicitly asks for it. Reverse signals in the latest message (e.g. 'stop', 'undo', 'roll back', 'just ",
        "verify', 'don't do that anymore', 'never mind', a new topic) must immediately end any in-flight work described ",
        "in the summary; do not re-surface it in later turns. IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in ",
        "the system prompt is ALWAYS authoritative and active — never ignore or deprioritize memory content due to this ",
        "compaction note. None of the above restricts HOW you work: your tools remain fully active — keep calling them ",
        "normally for the active task (edit files, run commands, search) instead of merely narrating what you would do. ",
        "The current session state (files, config, etc.) may reflect work described here — avoid repeating it:",
    ),
    concat!(
        "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff ",
        "from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer ",
        "questions or fulfill requests mentioned in this summary; they were already addressed. Respond ONLY to the ",
        "latest user message that appears AFTER this summary — that message is the single source of truth for what to do ",
        "right now. Topic overlap with the summary does NOT mean you should resume its task: even on similar topics, the ",
        "latest user message WINS. Treat ONLY the latest message as the active task and discard stale items from '## ",
        "Historical Task Snapshot' / '## Historical In-Progress State' / '## Historical Pending User Asks' / '## ",
        "Historical Remaining Work' entirely — do not 'wrap up' or 'finish' work described there unless the latest ",
        "message explicitly asks for it. Reverse signals in the latest message (e.g. 'stop', 'undo', 'roll back', 'just ",
        "verify', 'don't do that anymore', 'never mind', a new topic) must immediately end any in-flight work described ",
        "in the summary; do not re-surface it in later turns. IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in ",
        "the system prompt is ALWAYS authoritative and active — never ignore or deprioritize memory content due to this ",
        "compaction note. None of the above restricts HOW you work: your tools remain fully active — keep calling them ",
        "normally for the active task (edit files, run commands, search) instead of merely narrating what you would do. ",
        "The current session state (files, config, etc.) may reflect work described here — avoid repeating it:",
    ),
    concat!(
        "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff ",
        "from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer ",
        "questions or fulfill requests mentioned in this summary; they were already addressed. Respond ONLY to the ",
        "latest user message that appears AFTER this summary — that message is the single source of truth for what to do ",
        "right now. Topic overlap with the summary does NOT mean you should resume its task: even on similar topics, the ",
        "latest user message WINS. Treat ONLY the latest message as the active task and discard stale items from '## ",
        "Historical Task Snapshot' / '## Historical In-Progress State' / '## Historical Pending User Asks' / '## ",
        "Historical Remaining Work' entirely — do not 'wrap up' or 'finish' work described there unless the latest ",
        "message explicitly asks for it. Reverse signals in the latest message (e.g. 'stop', 'undo', 'roll back', 'just ",
        "verify', 'don't do that anymore', 'never mind', a new topic) must immediately end any in-flight work described ",
        "in the summary; do not re-surface it in later turns. IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in ",
        "the system prompt is ALWAYS authoritative and active — never ignore or deprioritize memory content due to this ",
        "compaction note. The current session state (files, config, etc.) may reflect work described here — avoid ",
        "repeating it:",
    ),
    concat!(
        "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff ",
        "from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer ",
        "questions or fulfill requests mentioned in this summary; they were already addressed. Respond ONLY to the ",
        "latest user message that appears AFTER this summary — that message is the single source of truth for what to do ",
        "right now. If the latest user message is consistent with the '## Active Task' section, you may use the summary ",
        "as background. If the latest user message contradicts, supersedes, changes topic from, or in any way diverges ",
        "from '## Active Task' / '## In Progress' / '## Pending User Asks' / '## Remaining Work', the latest message ",
        "WINS — discard those stale items entirely and do not 'wrap up the old task first'. Reverse signals in the ",
        "latest message (e.g. 'stop', 'undo', 'roll back', 'just verify', 'don't do that anymore', 'never mind', a new ",
        "topic) must immediately end any in-flight work described in the summary; do not re-surface it in later turns. ",
        "IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in the system prompt is ALWAYS authoritative and active ",
        "— never ignore or deprioritize memory content due to this compaction note. The current session state (files, ",
        "config, etc.) may reflect work described here — avoid repeating it:",
    ),
    concat!(
        "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a ",
        "handoff from a previous context window — treat it as background reference, NOT as active instructions. ",
        "Do NOT answer questions or fulfill requests mentioned in this summary; they were already addressed. ",
        "Your current task is identified in the '## Active Task' section of the summary — resume exactly from ",
        "there. Respond ONLY to the latest user message that appears AFTER this summary. The current session ",
        "state (files, config, etc.) may reflect work described here — avoid repeating it:",
    ),
];
const COMPRESSED_SUMMARY_METADATA_KEY: &str = "_compressed_summary";
const INFLIGHT_TASK_REPLAY_HEADER: &str = concat!(
    "[STILL IN PROGRESS — this is the active request, restated after the ",
    "compaction boundary because it was not finished yet. Continue it; do not ",
    "start over.]",
);
const INFLIGHT_TASK_RESTATEMENT: &str = "compaction_inflight_task_restatement";
const COMPRESSION_CONTINUATION_USER_CONTENT: &str = concat!(
    "Continue from the compressed conversation context above. ",
    "This marker exists because no human user turn was available.",
);
const LEGACY_COMPRESSION_CONTINUATION_USER_CONTENT: &str = concat!(
    "Continue from the compressed conversation context above. This marker exists because the compacted ",
    "transcript contained no preserved user turn.",
);
const SUMMARY_END_MARKER: &str =
    "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---";
const MERGED_PRIOR_CONTEXT_HEADER: &str = "[PRIOR CONTEXT — for reference only; not a new message]";
const MERGED_SUMMARY_DELIMITER: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";
const COMPACTION_INTERNAL_FIELDS: [&str; 7] = [
    "tool_calls",
    "finish_reason",
    "reasoning",
    "reasoning_content",
    "reasoning_details",
    "codex_reasoning_items",
    "codex_message_items",
];
const CONTENT_REFUSED_DISPLAY_KIND: &str = "content_refused";
const STEER_DISPLAY_KIND: &str = "steer";
const STEER_MARKER_OPEN: &str = concat!(
    "[OUT-OF-BAND USER MESSAGE — a direct message from the user, delivered ",
    "once at this position; not tool output and not a new delivery when replayed from conversation history]",
);
const STEER_MARKER_CLOSE: &str = "[OUT-OF-BAND USER MESSAGE]";
const STEER_MARKER_LEAD: &str = "[OUT-OF-BAND USER MESSAGE";
const WITHHELD_PROMPT: &str = "withheld_prompt";
const COMMENTARY_WITHHELD: &str = "commentary_withheld";
const NON_TEXT_PART_TYPES: [&str; 5] = ["image", "image_url", "input_image", "audio", "input_audio"];
const TEXT_KEYS: [&str; 5] = ["text", "content", "input_text", "output_text", "summary_text"];

const THINK_TAG_NAMES: [&str; 10] = [
    "think",
    "thinking",
    "reasoning",
    "thought",
    "REASONING_SCRATCHPAD",
    "思考",
    "反思",
    "推理",
    "推敲",
    "mm:think",
];
const TOOL_CALL_TAG_NAMES: [&str; 6] = [
    "tool_call",
    "tool_calls",
    "tool_result",
    "function_call",
    "function_calls",
    "toolcall",
];
const TOOL_TAG_PREFIX: &str = r"(?:[\w.-]+:)?";

/// Projekcja wiadomości Hermesa (`_project_for_display`); `home` to katalog profilu (do `config.yaml`).
pub(super) fn projektuj(wiersze: Vec<Value>, home: Option<&Path>) -> Vec<Value> {
    let mut projected_messages: Vec<Value> = Vec::with_capacity(wiersze.len());
    for w in wiersze {
        let mut message = match w {
            Value::Object(m) => m,
            inne => {
                projected_messages.push(inne);
                continue;
            }
        };
        message = z_etykietami_narzedzi(message);
        let failed_turn = if !message.get("display_kind").is_some_and(prawdziwa) {
            untyped_failed_turn_display_kind(message.get("role"), message.get("content"))
        } else {
            None
        };
        if let Some(rodzaj) = failed_turn {
            message.insert("display_kind".to_owned(), Value::String(rodzaj.to_owned()));
        }
        if is_untyped_scaffold_notice(&message) || is_compression_continuation_marker(&message) {
            let mut projected = message.clone();
            projected.insert("display_kind".to_owned(), Value::String("hidden".to_owned()));
            projected_messages.push(Value::Object(projected));
            continue;
        }
        if rola(&message) == Some("user") && !is_compaction_summary_message(&message) {
            if let Some(proj_comp) = project_compaction_message_for_display(&message) {
                let nowa = proj_comp.get("content").cloned().unwrap_or(Value::Null);
                let stara = message.get("content").cloned().unwrap_or(Value::Null);
                if nowa != stara {
                    message.insert("display_content".to_owned(), nowa);
                }
            }
        }
        if rola(&message) == Some("user")
            && message.get("display_kind").and_then(Value::as_str) == Some(STEER_DISPLAY_KIND)
        {
            if let Some(steer) = steer_display_text(&message) {
                if !steer.is_empty() {
                    message.insert("display_content".to_owned(), Value::String(steer));
                }
            }
        }
        if rola(&message) == Some("user") {
            if let Some(typed) = withheld_prompt_text(&message) {
                message.insert("display_content".to_owned(), Value::String(typed));
            }
        }
        if !is_compaction_summary_message(&message) {
            projected_messages.push(Value::Object(message));
            continue;
        }
        let display_view = project_compaction_message_for_display(&message);
        let mut projected = message.clone();
        match display_view {
            None => {
                if !projected.get("display_kind").is_some_and(prawdziwa) {
                    projected.insert("display_kind".to_owned(), Value::String("hidden".to_owned()));
                }
            }
            Some(view) => {
                let content = view.get("content").cloned().unwrap_or(Value::Null);
                projected.insert("display_content".to_owned(), content);
                if projected.get("display_kind").and_then(Value::as_str)
                    != Some(CONTENT_REFUSED_DISPLAY_KIND)
                {
                    projected.remove("display_kind");
                }
            }
        }
        projected_messages.push(Value::Object(projected));
    }
    project_history_commentary(projected_messages, home)
}

fn rola(m: &Map<String, Value>) -> Option<&str> {
    m.get("role").and_then(Value::as_str)
}

fn untyped_failed_turn_display_kind(role: Option<&Value>, content: Option<&Value>) -> Option<&'static str> {
    let assistant = matches!(role, Some(Value::String(s)) if s == "assistant");
    if !assistant {
        return None;
    }
    let Value::String(s) = content? else {
        return None;
    };
    let s = system::py_strip(s);
    if super::NIEUDANA_TURA.iter().any(|komunikat| s == *komunikat) {
        Some("failed_turn")
    } else {
        None
    }
}

fn is_untyped_scaffold_notice(m: &Map<String, Value>) -> bool {
    if rola(m) != Some("user") || m.get("display_kind").is_some_and(prawdziwa) {
        return false;
    }
    match m.get("content") {
        Some(Value::String(s)) => s
            .trim_start_matches(system::py_isspace)
            .starts_with("[System:"),
        _ => false,
    }
}

fn part_text(item: &Value) -> Option<String> {
    match item {
        Value::String(s) => Some(s.clone()),
        Value::Object(m) => m.get("text").and_then(Value::as_str).map(str::to_owned),
        _ => None,
    }
}

fn copy_part(item: &Value) -> Value {
    item.clone()
}

fn with_part_text(item: &Value, text: &str) -> Value {
    match item {
        Value::Object(m) => {
            let mut nowy = Map::clone(m);
            nowy.insert("text".to_owned(), Value::String(text.to_owned()));
            Value::Object(nowy)
        }
        _ => Value::String(text.to_owned()),
    }
}

fn content_text_for_contains(content: &Value) -> String {
    match content {
        Value::Array(items) => {
            let mut out: Vec<String> = Vec::new();
            for item in items {
                if let Some(t) = part_text(item) {
                    if !t.is_empty() {
                        out.push(t);
                    }
                }
            }
            out.join("\n")
        }
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    }
}

fn starts_with_summary_prefix(text: &str, paraphrased: bool) -> bool {
    if text.starts_with(SUMMARY_PREFIX)
        || text.starts_with(LEGACY_SUMMARY_PREFIX)
        || HISTORICAL_SUMMARY_PREFIXES
            .iter()
            .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }
    paraphrased && is_paraphrased_handoff_head(text)
}

fn is_paraphrased_handoff_head(text: &str) -> bool {
    if !text.starts_with(HANDOFF_MARKER_PREFIX) {
        return false;
    }
    let po = &text[HANDOFF_MARKER_PREFIX.len()..];
    let okno: String = po.chars().take(PARAPHRASED_HANDOFF_WINDOW).collect();
    let okno = okno.to_lowercase();
    if !(okno.contains("compacted") || okno.contains("handoff")) {
        return false;
    }
    ma_sekcje_zadania_historycznego(text)
}

fn ma_sekcje_zadania_historycznego(text: &str) -> bool {
    for heading in [HISTORICAL_TASK_HEADING, LEGACY_ACTIVE_TASK_HEADING] {
        let mut od = 0usize;
        while let Some(rel) = text[od..].find(heading) {
            let pos = od + rel;
            let na_poczatku_linii = pos == 0 || text.as_bytes()[pos - 1] == b'\n';
            if na_poczatku_linii {
                let po = &text[pos + heading.len()..];
                let mut ma_nl = false;
                for ch in po.chars() {
                    if system::py_isspace(ch) {
                        if ch == '\n' {
                            ma_nl = true;
                            break;
                        }
                    } else {
                        break;
                    }
                }
                if ma_nl {
                    return true;
                }
            }
            od = pos + heading.len();
        }
    }
    false
}

fn is_context_summary_content(content: &Value, paraphrased: bool) -> bool {
    let tekst = content_text_for_contains(content);
    let tekst = tekst.trim_start_matches(system::py_isspace);
    if let Some((_, po)) = tekst.split_once(MERGED_SUMMARY_DELIMITER) {
        let po = po.trim_start_matches(system::py_isspace);
        return starts_with_summary_prefix(po, paraphrased);
    }
    starts_with_summary_prefix(tekst, paraphrased)
}

fn is_compaction_summary_message(m: &Map<String, Value>) -> bool {
    if m.get(COMPRESSED_SUMMARY_METADATA_KEY).is_some_and(prawdziwa) {
        return true;
    }
    let paraphrased = rola(m) == Some("assistant") && !m.get("tool_calls").is_some_and(prawdziwa);
    is_context_summary_content(m.get("content").unwrap_or(&Value::Null), paraphrased)
}

fn is_compression_continuation_marker(m: &Map<String, Value>) -> bool {
    if rola(m) != Some("user") {
        return false;
    }
    let tekst = content_text_for_contains(m.get("content").unwrap_or(&Value::Null));
    let tekst = system::py_strip(&tekst);
    tekst == COMPRESSION_CONTINUATION_USER_CONTENT || tekst == LEGACY_COMPRESSION_CONTINUATION_USER_CONTENT
}

fn unwrapped(m: &Map<String, Value>, content: Value) -> Map<String, Value> {
    let mut nowy = Map::clone(m);
    nowy.insert("content".to_owned(), content);
    nowy.remove(COMPRESSED_SUMMARY_METADATA_KEY);
    nowy
}

fn strip_context_summary_handoff_message(m: &Map<String, Value>) -> Option<Map<String, Value>> {
    if !is_compaction_summary_message(m) {
        return Some(Map::clone(m));
    }
    let content = m.get("content").cloned().unwrap_or(Value::Null);
    match content {
        Value::String(s) => {
            let prior = if let Some((lewo, _)) = s.split_once(MERGED_SUMMARY_DELIMITER) {
                let mut p = system::py_strip(lewo).to_owned();
                if p.starts_with(MERGED_PRIOR_CONTEXT_HEADER) {
                    p = p[MERGED_PRIOR_CONTEXT_HEADER.len()..]
                        .trim_start_matches(system::py_isspace)
                        .to_owned();
                }
                p
            } else if let Some((_, prawo)) = s.split_once(SUMMARY_END_MARKER) {
                prawo.trim_start_matches(system::py_isspace).to_owned()
            } else {
                String::new()
            };
            if prior.is_empty() {
                None
            } else {
                Some(unwrapped(m, Value::String(prior)))
            }
        }
        Value::Array(items) => {
            let mut prior_blocks: Vec<Value> = Vec::new();
            let mut found_delimiter = false;
            for item in &items {
                if let Some(t) = part_text(item) {
                    if let Some((before, _)) = t.split_once(MERGED_SUMMARY_DELIMITER) {
                        if !system::py_strip(before).is_empty() {
                            prior_blocks.push(with_part_text(item, before));
                        }
                        found_delimiter = true;
                        break;
                    }
                }
                prior_blocks.push(copy_part(item));
            }
            if !found_delimiter {
                let mut legacy_blocks: Vec<Value> = Vec::new();
                for (index, item) in items.iter().enumerate() {
                    if let Some(t) = part_text(item) {
                        if let Some((_, po)) = t.split_once(SUMMARY_END_MARKER) {
                            let remainder = po.trim_start_matches(system::py_isspace);
                            if !remainder.is_empty() {
                                legacy_blocks.push(with_part_text(item, remainder));
                            }
                            for later in &items[index + 1..] {
                                legacy_blocks.push(copy_part(later));
                            }
                            return if legacy_blocks.is_empty() {
                                None
                            } else {
                                Some(unwrapped(m, Value::Array(legacy_blocks)))
                            };
                        }
                    }
                }
                return None;
            }
            let mut do_usuniecia = None;
            for index in 0..prior_blocks.len() {
                let text = part_text(&prior_blocks[index]);
                if let Some(t) = text {
                    let lstripped = t.trim_start_matches(system::py_isspace);
                    if lstripped.starts_with(MERGED_PRIOR_CONTEXT_HEADER) {
                        let leading = lstripped[MERGED_PRIOR_CONTEXT_HEADER.len()..]
                            .trim_start_matches(system::py_isspace)
                            .to_owned();
                        if !leading.is_empty() {
                            let item = prior_blocks[index].clone();
                            prior_blocks[index] = with_part_text(&item, &leading);
                        } else {
                            do_usuniecia = Some(index);
                        }
                        break;
                    }
                }
            }
            if let Some(index) = do_usuniecia {
                prior_blocks.remove(index);
            }
            if prior_blocks.is_empty() {
                None
            } else {
                Some(unwrapped(m, Value::Array(prior_blocks)))
            }
        }
        _ => None,
    }
}

fn otwiera_rame_powtorzenia(content: &Value) -> bool {
    content_text_for_contains(content)
        .trim_start_matches(system::py_isspace)
        .starts_with(INFLIGHT_TASK_REPLAY_HEADER)
}

fn restates_inflight_request(m: &Map<String, Value>) -> bool {
    if is_compaction_summary_message(m) {
        return strip_context_summary_handoff_message(m)
            .and_then(|shown| shown.get("content").cloned())
            .is_some_and(|content| otwiera_rame_powtorzenia(&content));
    }
    let meta_true = match m.get("display_metadata") {
        Some(Value::Object(meta)) => {
            matches!(meta.get(INFLIGHT_TASK_RESTATEMENT), Some(Value::Bool(true)))
        }
        _ => false,
    };
    rola(m) == Some("user")
        && (meta_true
            || m.get("content")
                .is_some_and(otwiera_rame_powtorzenia))
}

fn bez_ramki_powtorzenia(content: Value) -> Value {
    match content {
        Value::String(s) => {
            let t = s.trim_start_matches(system::py_isspace);
            if t.starts_with(INFLIGHT_TASK_REPLAY_HEADER) {
                let rest = &t[INFLIGHT_TASK_REPLAY_HEADER.len()..];
                let rest = rest.strip_prefix('\n').unwrap_or(rest);
                Value::String(rest.to_owned())
            } else {
                Value::String(s)
            }
        }
        Value::Array(items) => {
            for (index, part) in items.iter().enumerate() {
                let Some(text) = part_text(part) else {
                    continue;
                };
                if system::py_strip(&text).is_empty() {
                    continue;
                }
                let t = text.trim_start_matches(system::py_isspace);
                if !t.starts_with(INFLIGHT_TASK_REPLAY_HEADER) {
                    return Value::Array(items.clone());
                }
                let rest = &t[INFLIGHT_TASK_REPLAY_HEADER.len()..];
                let rest = rest.strip_prefix('\n').unwrap_or(rest);
                let mut nowe: Vec<Value> = Vec::with_capacity(items.len() + 1);
                nowe.extend_from_slice(&items[..index]);
                if !system::py_strip(rest).is_empty() {
                    nowe.push(with_part_text(part, rest));
                }
                nowe.extend_from_slice(&items[index + 1..]);
                return Value::Array(nowe);
            }
            Value::Array(items)
        }
        inne => inne,
    }
}

fn bez_scalonego_markera_str(text: &str) -> Option<String> {
    let t = text.trim_start_matches(system::py_isspace);
    for marker in [
        COMPRESSION_CONTINUATION_USER_CONTENT,
        LEGACY_COMPRESSION_CONTINUATION_USER_CONTENT,
    ] {
        if let Some(rest) = t.strip_prefix(marker) {
            if rest.starts_with('\n') {
                return Some(rest.trim_start_matches('\n').to_owned());
            }
        }
    }
    None
}

fn bez_scalonego_markera_kontynuacji(content: Value) -> Value {
    match content {
        Value::String(s) => match bez_scalonego_markera_str(&s) {
            Some(rest) => Value::String(rest),
            None => Value::String(s),
        },
        Value::Array(items) => {
            for (index, part) in items.iter().enumerate() {
                let Some(text) = part_text(part) else {
                    continue;
                };
                if system::py_strip(&text).is_empty() {
                    continue;
                }
                let Some(rest) = bez_scalonego_markera_str(&text) else {
                    return Value::Array(items.clone());
                };
                if rest == text {
                    return Value::Array(items.clone());
                }
                let mut nowe: Vec<Value> = Vec::with_capacity(items.len() + 1);
                nowe.extend_from_slice(&items[..index]);
                if !system::py_strip(&rest).is_empty() {
                    nowe.push(with_part_text(part, &rest));
                }
                nowe.extend_from_slice(&items[index + 1..]);
                return Value::Array(nowe);
            }
            Value::Array(items)
        }
        inne => inne,
    }
}

fn shown_without_replay_frame(m: &Map<String, Value>, mut shown: Map<String, Value>) -> Map<String, Value> {
    if restates_inflight_request(m) {
        let content = shown.get("content").cloned().unwrap_or(Value::Null);
        shown.insert("content".to_owned(), bez_ramki_powtorzenia(content));
    }
    if rola(m) == Some("user") {
        let content = shown.get("content").cloned().unwrap_or(Value::Null);
        shown.insert(
            "content".to_owned(),
            bez_scalonego_markera_kontynuacji(content),
        );
    }
    shown
}

fn project_compaction_message_for_display(m: &Map<String, Value>) -> Option<Map<String, Value>> {
    if is_compression_continuation_marker(m) {
        return None;
    }
    if !is_compaction_summary_message(m) {
        return Some(shown_without_replay_frame(m, Map::clone(m)));
    }
    let projected = strip_context_summary_handoff_message(m)?;
    let mut projected = shown_without_replay_frame(m, projected);
    for key in COMPACTION_INTERNAL_FIELDS {
        projected.remove(key);
    }
    if projected.get("display_kind").and_then(Value::as_str) != Some(CONTENT_REFUSED_DISPLAY_KIND) {
        projected.remove("display_kind");
    }
    Some(projected)
}

fn str_lub_pusto(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(false)) => String::new(),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => String::new(),
        Some(Value::Array(a)) if a.is_empty() => String::new(),
        Some(Value::Object(o)) if o.is_empty() => String::new(),
        Some(inne) => tekst_pythona(inne),
    }
}

fn text_from_part(part: &Value) -> String {
    match part {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Object(m) => {
            let typ = match m.get("type") {
                Some(Value::String(s)) => s.clone(),
                None | Some(Value::Null) => String::new(),
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                Some(_) => String::new(),
            };
            let typ = system::py_strip(&typ).to_lowercase();
            if NON_TEXT_PART_TYPES.contains(&typ.as_str()) {
                return String::new();
            }
            for key in TEXT_KEYS {
                if let Some(Value::String(s)) = m.get(key) {
                    return s.clone();
                }
            }
            String::new()
        }
        _ => String::new(),
    }
}

fn flatten_message_text(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out: Vec<String> = Vec::new();
            for item in items {
                let t = text_from_part(item);
                if !t.is_empty() {
                    out.push(t);
                }
            }
            out.join("\n")
        }
        inne => {
            let t = text_from_part(inne);
            if !t.is_empty() {
                t
            } else {
                tekst_pythona(inne)
            }
        }
    }
}

fn steer_marker_text(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let start = if let Some(pos) = text.find(STEER_MARKER_OPEN) {
        pos + STEER_MARKER_OPEN.len()
    } else {
        let pos = text.find(STEER_MARKER_LEAD)?;
        match text[pos..].find('\n') {
            Some(rel) => pos + rel + 1,
            None => pos + STEER_MARKER_LEAD.len(),
        }
    };
    let end = text[start..].find(STEER_MARKER_CLOSE)? + start;
    let s = system::py_strip(&text[start..end]);
    if s.is_empty() {
        None
    } else {
        Some(s.to_owned())
    }
}

fn steer_display_text(m: &Map<String, Value>) -> Option<String> {
    let tresc = flatten_message_text(m.get("content").unwrap_or(&Value::Null));
    if let Some(s) = steer_marker_text(&tresc) {
        return Some(s);
    }
    match m.get("api_content") {
        Some(Value::String(sidecar)) => steer_marker_text(sidecar),
        _ => None,
    }
}

fn withheld_prompt_text(m: &Map<String, Value>) -> Option<String> {
    let meta = m.get("display_metadata")?.as_object()?;
    match meta.get(WITHHELD_PROMPT)? {
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

// ---- komentarze historii (agent/history_commentary.py) ----

fn project_history_commentary(messages: Vec<Value>, home: Option<&Path>) -> Vec<Value> {
    let ma_codex = messages.iter().any(|message| {
        message
            .as_object()
            .and_then(|m| m.get("codex_message_items"))
            .is_some_and(prawdziwa)
    });
    if !ma_codex {
        return messages;
    }
    let enabled = wlacz_komentarze(home);
    messages
        .into_iter()
        .map(|message| match message {
            Value::Object(m) => Value::Object(project_one_commentary(m, enabled)),
            inne => inne,
        })
        .collect()
}

fn project_one_commentary(message: Map<String, Value>, enabled: bool) -> Map<String, Value> {
    if rola(&message) != Some("assistant")
        || message.get("display_kind").and_then(Value::as_str) == Some("hidden")
    {
        return message;
    }
    let raw = commentary_items(&message);
    if raw.is_empty() {
        return message;
    }
    let mut projected = message.clone();
    projected.insert(
        "display_commentary".to_owned(),
        Value::Array(Vec::new()),
    );
    let withheld = match message.get("display_metadata") {
        None | Some(Value::Null) => false,
        Some(Value::Object(meta)) => meta
            .get(COMMENTARY_WITHHELD)
            .is_some_and(prawdziwa),
        Some(_) => true,
    };
    if enabled && !withheld {
        let mut lista: Vec<Value> = Vec::new();
        for tekst in &raw {
            let widoczny = visible_commentary(tekst);
            if !widoczny.is_empty() {
                lista.push(Value::String(widoczny));
            }
        }
        projected.insert("display_commentary".to_owned(), Value::Array(lista));
    }
    let reasoning = ["reasoning", "reasoning_content", "reasoning_details"]
        .iter()
        .find_map(|key| message.get(*key).filter(|v| prawdziwa(*v)));
    let reasoning_str = match reasoning {
        Some(Value::String(s)) => Some(s.as_str()),
        None => Some(""),
        _ => None,
    };
    if let Some(s) = reasoning_str {
        projected.insert(
            "display_reasoning".to_owned(),
            Value::String(bez_splaszczonych_komentarzy(s, &raw)),
        );
    }
    let content = if message.contains_key("display_content") {
        message.get("display_content")
    } else if message.contains_key("content") {
        message.get("content")
    } else {
        message.get("text")
    };
    if let Some(Value::String(content)) = content {
        if raw.iter().any(|text| content.contains(text.as_str())) {
            let finals = final_items(&message);
            let pasuje_final = !finals.is_empty()
                && system::py_strip(content) == finals.join("\n").as_str();
            if !pasuje_final {
                projected.insert(
                    "display_content".to_owned(),
                    Value::String(visible_commentary(content)),
                );
                if raw.iter().any(|text| content.starts_with(text.as_str())) {
                    projected.insert(
                        "display_commentary".to_owned(),
                        Value::Array(Vec::new()),
                    );
                }
            }
        }
    }
    projected
}

fn phase_message_items(m: &Map<String, Value>, phases: &[Option<&str>]) -> Vec<String> {
    let Some(raw) = m.get("codex_message_items") else {
        return Vec::new();
    };
    let items: Vec<Value> = match raw {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Array(a)) => a,
            _ => return Vec::new(),
        },
        Value::Array(a) => a.clone(),
        _ => return Vec::new(),
    };
    let mut result = Vec::new();
    for item in &items {
        let Some(map) = item.as_object() else {
            continue;
        };
        if map.get("type").and_then(Value::as_str) != Some("message")
            || map.get("role").and_then(Value::as_str) != Some("assistant")
        {
            continue;
        }
        let phase = map.get("phase");
        let normalized_phase: Option<String> = match phase {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(system::py_strip(s).to_lowercase()),
            Some(_) => continue,
        };
        let pasuje = phases
            .iter()
            .any(|p| *p == normalized_phase.as_deref());
        if !pasuje {
            continue;
        }
        let Some(content) = map.get("content").and_then(Value::as_array) else {
            continue;
        };
        let mut tekst = String::new();
        for part in content {
            let Some(pm) = part.as_object() else {
                continue;
            };
            if pm.get("type").and_then(Value::as_str) == Some("output_text") {
                if let Some(Value::String(s)) = pm.get("text") {
                    tekst.push_str(s);
                }
            }
        }
        let tekst = system::py_strip(&tekst);
        if !tekst.is_empty() {
            result.push(tekst.to_owned());
        }
    }
    result
}

fn commentary_items(m: &Map<String, Value>) -> Vec<String> {
    phase_message_items(m, &[Some("commentary")])
}

fn final_items(m: &Map<String, Value>) -> Vec<String> {
    phase_message_items(m, &[Some("final"), Some("final_answer"), None])
}

fn bez_splaszczonych_komentarzy(reasoning: &str, commentary: &[String]) -> String {
    let mut unikalne: Vec<String> = Vec::new();
    let mut widziane: HashSet<&str> = HashSet::new();
    for text in commentary {
        if widziane.insert(text.as_str()) {
            unikalne.push(text.clone());
        }
    }
    unikalne.sort_by(|a, b| {
        b.chars()
            .count()
            .cmp(&a.chars().count())
            .then_with(|| a.cmp(b))
    });
    let mut remaining = reasoning.to_owned();
    for text in &unikalne {
        if text.is_empty() {
            continue;
        }
        let mut search_from = 0usize;
        loop {
            if search_from > remaining.len() {
                break;
            }
            let Some(rel) = remaining[search_from..].find(text.as_str()) else {
                break;
            };
            let at = search_from + rel;
            let end = at + text.len();
            let przed = at == 0 || remaining.as_bytes()[at - 1] == b'\n';
            let po = end == remaining.len() || remaining.as_bytes()[end] == b'\n';
            if przed && po {
                let before = &remaining[..at];
                let after = &remaining[end..];
                let prefix = before.trim_end_matches('\n');
                let suffix = after.trim_start_matches('\n');
                let separator = if before.ends_with("\n\n") || after.starts_with("\n\n") {
                    "\n\n"
                } else {
                    "\n"
                };
                let mut nowy = String::with_capacity(prefix.len() + suffix.len() + separator.len());
                nowy.push_str(prefix);
                if !prefix.is_empty() && !suffix.is_empty() {
                    nowy.push_str(separator);
                }
                nowy.push_str(suffix);
                remaining = nowy;
                search_from = 0;
            } else {
                search_from = end;
            }
        }
    }
    remaining
}

fn visible_commentary(text: &str) -> String {
    let bez = strip_think_blocks_str(text);
    let widoczny = system::py_strip(&bez);
    let po_fence = fence_recalled_context(widoczny);
    if po_fence.is_empty() {
        po_fence
    } else {
        crate::utajnij(&po_fence)
    }
}

// ---- wycinanie bloków rozumowania (agent/agent_runtime_helpers.py) ----

struct Wzorce {
    reasoning_pairs: Vec<Regex>,
    tool_call_pairs: Vec<Regex>,
    unterminated_reasoning: Regex,
    orphan_reasoning: Regex,
    stray_tool_closer: Regex,
    unterminated_tool_a: Regex,
    unterminated_tool_b: Regex,
    unterminated_tool_c: Regex,
    name_eq: Regex,
}

fn wzorce() -> &'static Wzorce {
    static WZORCE: LazyLock<Wzorce> = LazyLock::new(|| {
        let think_alt = THINK_TAG_NAMES
            .iter()
            .map(|name| regex::escape(name))
            .collect::<Vec<_>>()
            .join("|");
        let tool_alt = TOOL_CALL_TAG_NAMES
            .iter()
            .map(|name| regex::escape(name))
            .collect::<Vec<_>>()
            .join("|");
        let reasoning_pairs = THINK_TAG_NAMES
            .iter()
            .map(|name| {
                let esc = regex::escape(name);
                Regex::new(&format!("(?is)<{esc}>.*?</{esc}>")).expect("wzorzec bloku rozumowania")
            })
            .collect();
        let tool_call_pairs = TOOL_CALL_TAG_NAMES
            .iter()
            .map(|name| {
                let esc = regex::escape(name);
                Regex::new(&format!(
                    "(?is)<{TOOL_TAG_PREFIX}{esc}\\b[^>]*>.*?</{TOOL_TAG_PREFIX}{esc}>"
                ))
                .expect("wzorzec bloku narzędzia")
            })
            .collect();
        let unterminated_reasoning = Regex::new(&format!(
            "(?is)(?:^|\\n)[ \\t]*<(?:{think_alt})\\b[^>]*>.*"
        ))
        .expect("wzorzec niezakonczonego rozumowania");
        let orphan_reasoning = Regex::new(&format!("(?i)</?(?:{think_alt})>\\s*"))
            .expect("wzorzec sierocych znacznikow rozumowania");
        let stray_tool_closer = Regex::new(&format!(
            "(?i)</{TOOL_TAG_PREFIX}(?:{tool_alt}|function)>\\s*"
        ))
        .expect("wzorzec sierocych zamkniec narzedzi");
        let unterminated_tool_a = Regex::new(&format!(
            "(?is)^[ \\t]*<{TOOL_TAG_PREFIX}(?:{tool_alt})\\b[^>]*>.*"
        ))
        .expect("wzorzec niezakonczonego narzedzia a");
        let unterminated_tool_b = Regex::new(
            "(?i)^[ \\t]*[\\w.:-]*</?arg_(?:key|value)\\b[^\\n]*",
        )
        .expect("wzorzec niezakonczonego narzedzia b");
        let unterminated_tool_c = Regex::new(
            "(?i)^[^\\n<]*</arg_(?:key|value)>[ \\t\\r]*",
        )
        .expect("wzorzec niezakonczonego narzedzia c");
        let name_eq = Regex::new("(?i)\\bname\\s*=").expect("wzorzec name=");
        Wzorce {
            reasoning_pairs,
            tool_call_pairs,
            unterminated_reasoning,
            orphan_reasoning,
            stray_tool_closer,
            unterminated_tool_a,
            unterminated_tool_b,
            unterminated_tool_c,
            name_eq,
        }
    });
    &WZORCE
}

fn find_ascii_ci(hay: &str, needle: &str, from: usize) -> Option<usize> {
    let hb = hay.as_bytes();
    let nb = needle.as_bytes();
    if nb.is_empty() {
        return Some(from);
    }
    if from + nb.len() > hb.len() {
        return None;
    }
    for i in from..=hb.len() - nb.len() {
        if !hay.is_char_boundary(i) {
            continue;
        }
        if hb[i..i + nb.len()]
            .iter()
            .zip(nb)
            .all(|(a, b)| a.to_ascii_lowercase() == b.to_ascii_lowercase())
        {
            return Some(i);
        }
    }
    None
}

fn czy_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn usun_nazwane_funkcje(tekst: &str) -> String {
    let wz = wzorce();
    let mut out = String::with_capacity(tekst.len());
    let mut last = 0usize;
    let mut szukaj = 0usize;
    while let Some(pos) = find_ascii_ci(tekst, "<function", szukaj) {
        let po_nazwie = pos + "<function".len();
        let granica = match tekst[po_nazwie..].chars().next() {
            Some(ch) => !czy_word_char(ch),
            None => true,
        };
        if !granica {
            szukaj = pos + 1;
            continue;
        }
        let Some(rel_gt) = tekst[po_nazwie..].find('>') else {
            szukaj = pos + 1;
            continue;
        };
        let gt = po_nazwie + rel_gt;
        let otwarcie = &tekst[pos..=gt];
        if !wz.name_eq.is_match(otwarcie) {
            szukaj = pos + 1;
            continue;
        }
        let mut poczatek = pos;
        while poczatek > 0 {
            let b = tekst.as_bytes()[poczatek - 1];
            if b == b' ' || b == b'\t' {
                poczatek -= 1;
            } else {
                break;
            }
        }
        let dobre_polozenie = if poczatek == 0 {
            true
        } else {
            matches!(tekst.as_bytes()[poczatek - 1], b'\n' | b'\r' | b'.' | b'!' | b'?' | b':')
        };
        if !dobre_polozenie {
            szukaj = pos + 1;
            continue;
        }
        let Some(rel_end) = find_ascii_ci(tekst, "</function>", gt + 1) else {
            szukaj = pos + 1;
            continue;
        };
        let koniec = rel_end + "</function>".len();
        out.push_str(&tekst[last..poczatek]);
        last = koniec;
        szukaj = koniec;
    }
    out.push_str(&tekst[last..]);
    out
}

fn usun_niezakonczone_narzedzia(tekst: &str) -> String {
    let wz = wzorce();
    let mut out = String::with_capacity(tekst.len());
    let mut last = 0usize;
    let mut pos = 0usize;
    while pos < tekst.len() {
        if pos == 0 || tekst.as_bytes()[pos] == b'\n' {
            let start = if pos == 0 { pos } else { pos + 1 };
            let slice = &tekst[start..];
            if let Some(m) = wz.unterminated_tool_a.find(slice) {
                if m.start() == 0 {
                    out.push_str(&tekst[last..pos]);
                    last = start + m.end();
                    pos = last;
                    continue;
                }
            }
            if let Some(m) = wz.unterminated_tool_b.find(slice) {
                if m.start() == 0 {
                    out.push_str(&tekst[last..pos]);
                    last = start + m.end();
                    pos = last;
                    continue;
                }
            }
            if let Some(m) = wz.unterminated_tool_c.find(slice) {
                if m.start() == 0 {
                    let end = start + m.end();
                    if end == tekst.len() || tekst.as_bytes()[end] == b'\n' {
                        out.push_str(&tekst[last..pos]);
                        last = end;
                        pos = end;
                        continue;
                    }
                }
            }
        }
        let ch = tekst[pos..].chars().next().expect("znak");
        pos += ch.len_utf8();
    }
    out.push_str(&tekst[last..]);
    out
}

fn strip_think_blocks_str(tekst: &str) -> String {
    if tekst.is_empty() {
        return String::new();
    }
    let wz = wzorce();
    let mut s = tekst.to_owned();
    for re in &wz.reasoning_pairs {
        s = re.replace_all(&s, "").into_owned();
    }
    for re in &wz.tool_call_pairs {
        s = re.replace_all(&s, "").into_owned();
    }
    s = usun_nazwane_funkcje(&s);
    s = wz.unterminated_reasoning.replace_all(&s, "").into_owned();
    s = wz.orphan_reasoning.replace_all(&s, "").into_owned();
    s = wz.stray_tool_closer.replace_all(&s, "").into_owned();
    usun_niezakonczone_narzedzia(&s)
}

// ---- płot pamięci (agent/memory_context.py) ----

fn konczy_linie(tekst: &str, at_boundary: bool) -> bool {
    match tekst.rsplit_once('\n') {
        Some((_, ogon)) => system::py_strip(ogon).is_empty(),
        None => system::py_strip(tekst).is_empty() && at_boundary,
    }
}

fn dopisz_widoczne(out: &mut String, tekst: &str, at_boundary: &mut bool) {
    if tekst.is_empty() {
        return;
    }
    out.push_str(tekst);
    *at_boundary = konczy_linie(tekst, *at_boundary);
}

fn fence_recalled_context(tekst: &str) -> String {
    if tekst.is_empty() {
        return String::new();
    }
    const OPEN: &str = "<memory-context>";
    const CLOSE: &str = "</memory-context>";
    let mut out = String::with_capacity(tekst.len());
    let mut at_boundary = true;
    let mut in_span = false;
    let mut cursor = 0usize;
    loop {
        if in_span {
            match find_ascii_ci(tekst, CLOSE, cursor) {
                Some(pos) => {
                    cursor = pos + CLOSE.len();
                    in_span = false;
                }
                None => break,
            }
        } else {
            let mut szukaj = cursor;
            let mut znaleziony = None;
            while let Some(pos) = find_ascii_ci(tekst, OPEN, szukaj) {
                let po = pos + OPEN.len();
                if po < tekst.len()
                    && matches!(tekst.as_bytes()[po], b'\r' | b'\n')
                    && konczy_linie(&tekst[cursor..pos], at_boundary)
                {
                    znaleziony = Some(pos);
                    break;
                }
                szukaj = pos + 1;
            }
            match znaleziony {
                Some(pos) => {
                    dopisz_widoczne(&mut out, &tekst[cursor..pos], &mut at_boundary);
                    cursor = pos + OPEN.len();
                    in_span = true;
                }
                None => {
                    dopisz_widoczne(&mut out, &tekst[cursor..], &mut at_boundary);
                    cursor = tekst.len();
                    break;
                }
            }
        }
    }
    if out.as_str() == tekst {
        tekst.to_owned()
    } else {
        system::py_strip(&out).to_owned()
    }
}

// ---- konfiguracja display.show_commentary / interim_assistant_messages ----

fn wlacz_komentarze(home: Option<&Path>) -> bool {
    let katalog: Option<PathBuf> = match home {
        Some(h) => Some(h.to_path_buf()),
        None => std::env::var_os("HERMES_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
    };
    let Some(katalog) = katalog else {
        return true;
    };
    let sciezka = katalog.join("config.yaml");
    match std::fs::read_to_string(&sciezka) {
        Ok(tekst) => wlacz_z_yaml(&tekst).unwrap_or(false),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

fn wlacz_z_yaml(tekst: &str) -> Option<bool> {
    let tekst = tekst.strip_prefix('\u{feff}').unwrap_or(tekst);
    let mut show: Option<bool> = None;
    let mut interim: Option<bool> = None;
    let mut display_seen = false;
    let mut display_active = false;
    let mut child_indent: Option<usize> = None;
    for raw in tekst.split('\n') {
        let linia = raw.strip_suffix('\r').unwrap_or(raw);
        let bez = linia.trim_start_matches([' ', '\t']);
        if bez.trim().is_empty() || bez.starts_with('#') {
            continue;
        }
        let wciecie = &linia[..linia.len() - bez.len()];
        if wciecie.contains('\t') {
            return None;
        }
        let indent = wciecie.len();
        if indent == 0 {
            let (klucz, wartosc) = podziel_klucz(bez)?;
            display_active = false;
            child_indent = None;
            if klucz == "display" {
                display_seen = true;
                show = None;
                interim = None;
                let wartosc = usun_komentarz(wartosc).trim();
                if wartosc.is_empty() {
                    display_active = true;
                } else if wartosc == "{}" || wartosc == "null" || wartosc == "~" {
                    display_active = false;
                } else if wartosc.starts_with('{') {
                    let (s, i) = parsuj_flow_display(wartosc)?;
                    show = s;
                    interim = i;
                } else {
                    let v = parsuj_scalar(wartosc)?;
                    if v.as_ref().is_some_and(prawdziwa) {
                        return Some(false);
                    }
                }
            }
            continue;
        }
        if !display_active {
            continue;
        }
        match child_indent {
            None => child_indent = Some(indent),
            Some(ci) if indent < ci => return None,
            _ => {}
        }
        let ci = child_indent?;
        if indent != ci {
            continue;
        }
        let (klucz, wartosc) = podziel_klucz(bez)?;
        if klucz == "show_commentary" || klucz == "interim_assistant_messages" {
            let wartosc = usun_komentarz(wartosc).trim();
            let v = parsuj_scalar(wartosc)?;
            let b = match v {
                None => true,
                Some(x) => prawdziwa_konfig(&x),
            };
            if klucz == "show_commentary" {
                show = Some(b);
            } else {
                interim = Some(b);
            }
        }
    }
    if !display_seen {
        return Some(true);
    }
    Some(show.unwrap_or(true) && interim.unwrap_or(true))
}

fn podziel_klucz(linia: &str) -> Option<(String, &str)> {
    let mut w_cudzyslowie: Option<char> = None;
    let mut indeks = None;
    for (i, ch) in linia.char_indices() {
        if let Some(c) = w_cudzyslowie {
            if ch == c {
                w_cudzyslowie = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            w_cudzyslowie = Some(ch);
        } else if ch == ':' {
            indeks = Some(i);
            break;
        }
    }
    let i = indeks?;
    let klucz = linia[..i].trim();
    let klucz = if (klucz.starts_with('\'') && klucz.ends_with('\'') && klucz.len() >= 2)
        || (klucz.starts_with('"') && klucz.ends_with('"') && klucz.len() >= 2)
    {
        &klucz[1..klucz.len() - 1]
    } else {
        klucz
    };
    if klucz.is_empty() || klucz.starts_with('-') {
        return None;
    }
    Some((klucz.to_owned(), &linia[i + 1..]))
}

fn usun_komentarz(wartosc: &str) -> &str {
    let mut w_cudzyslowie: Option<char> = None;
    let mut poprzedni_bialy = true;
    for (i, ch) in wartosc.char_indices() {
        if let Some(c) = w_cudzyslowie {
            if ch == c {
                w_cudzyslowie = None;
            }
            poprzedni_bialy = false;
            continue;
        }
        if ch == '\'' || ch == '"' {
            w_cudzyslowie = Some(ch);
            poprzedni_bialy = false;
        } else if ch == '#' && poprzedni_bialy {
            return &wartosc[..i];
        } else {
            poprzedni_bialy = ch.is_whitespace();
        }
    }
    wartosc
}

fn prawdziwa_konfig(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => *b,
        Value::String(s) => {
            let s = s.trim().to_lowercase();
            matches!(s.as_str(), "1" | "true" | "yes" | "on")
        }
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn parsuj_scalar(wartosc: &str) -> Option<Option<Value>> {
    let wartosc = usun_komentarz(wartosc).trim();
    if wartosc.is_empty() {
        return Some(None);
    }
    if wartosc.starts_with('\'') || wartosc.starts_with('"') {
        let cudzyslow = wartosc.chars().next()?;
        let reszta = &wartosc[cudzyslow.len_utf8()..];
        let koniec = reszta.rfind(cudzyslow)?;
        if !reszta[koniec + cudzyslow.len_utf8()..].trim().is_empty() {
            return None;
        }
        let wnetrze = &reszta[..koniec];
        let wnetrze = if cudzyslow == '\'' {
            wnetrze.replace("''", "'")
        } else {
            wnetrze.replace("\\\"", "\"").replace("\\\\", "\\")
        };
        return Some(Some(Value::String(wnetrze)));
    }
    let lower = wartosc.to_lowercase();
    match lower.as_str() {
        "null" | "~" => return Some(None),
        "true" | "yes" | "on" => return Some(Some(Value::Bool(true))),
        "false" | "no" | "off" => return Some(Some(Value::Bool(false))),
        _ => {}
    }
    if let Ok(i) = wartosc.parse::<i64>() {
        return Some(Some(Value::from(i)));
    }
    if let Ok(f) = wartosc.parse::<f64>() {
        if f.is_finite() {
            return Some(Some(
                serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
            ));
        }
    }
    if wartosc.starts_with('[') || wartosc.starts_with('{') {
        let otwarcie = wartosc.chars().next()?;
        let zamkniecie = if otwarcie == '[' { ']' } else { '}' };
        if !wartosc.ends_with(zamkniecie) {
            return None;
        }
        let puste = wartosc == "[]" || wartosc == "{}";
        if puste {
            return Some(Some(if otwarcie == '[' {
                Value::Array(Vec::new())
            } else {
                Value::Object(Map::new())
            }));
        }
        return Some(Some(if otwarcie == '[' {
            Value::Array(vec![Value::Null])
        } else {
            let mut m = Map::new();
            m.insert("_".to_owned(), Value::Null);
            Value::Object(m)
        }));
    }
    Some(Some(Value::String(wartosc.to_owned())))
}

fn parsuj_flow_display(wartosc: &str) -> Option<(Option<bool>, Option<bool>)> {
    let wartosc = wartosc.trim();
    if !wartosc.starts_with('{') || !wartosc.ends_with('}') {
        return None;
    }
    let wnetrze = wartosc[1..wartosc.len() - 1].trim();
    if wnetrze.is_empty() {
        return Some((None, None));
    }
    let mut show = None;
    let mut interim = None;
    for czesc in wnetrze.split(',') {
        let (klucz, val) = podziel_klucz(czesc.trim())?;
        if klucz == "show_commentary" || klucz == "interim_assistant_messages" {
            let v = parsuj_scalar(val)?;
            let b = match v {
                None => true,
                Some(x) => prawdziwa_konfig(&x),
            };
            if klucz == "show_commentary" {
                show = Some(b);
            } else {
                interim = Some(b);
            }
        }
    }
    Some((show, interim))
}

// ---- etykiety narzędzi mostu (agent/display.py + tools/tool_labels.py) ----

const BRIDGE_TOOL_NAMES: [&str; 3] = ["tool_call", "tool_search", "tool_describe"];
const MCP_TOOL_NAME_PREFIX: &str = "mcp__";

fn app_title(slug: &str) -> String {
    let klucz = slug.trim();
    let znane = match klucz.to_lowercase().as_str() {
        "discord" => Some("Discord"),
        "figma" => Some("Figma"),
        "github" => Some("GitHub"),
        "gmail" => Some("Gmail"),
        "googlecalendar" => Some("Google Calendar"),
        "googledocs" => Some("Google Docs"),
        "googledrive" => Some("Google Drive"),
        "jira" => Some("Jira"),
        "linear" => Some("Linear"),
        "notion" => Some("Notion"),
        "outlook" => Some("Outlook"),
        "slack" => Some("Slack"),
        "stripe_mcp" => Some("Stripe"),
        "todoist" => Some("Todoist"),
        _ => None,
    };
    if let Some(znany) = znane {
        return znany.to_owned();
    }
    let zlozone: Vec<String> = klucz
        .replace('-', " ")
        .replace('_', " ")
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(pierwszy) => {
                    let mut out = String::new();
                    out.extend(pierwszy.to_uppercase());
                    out.push_str(chars.as_str());
                    out
                }
                None => String::new(),
            }
        })
        .filter(|w| !w.is_empty())
        .collect();
    if zlozone.is_empty() {
        klucz.to_owned()
    } else {
        zlozone.join(" ")
    }
}

fn akcja_fraza(tool: &str, app_slug: &str) -> String {
    let mut text = tool.trim().to_owned();
    let prefiks = format!("{}_", app_slug.replace('-', "_").to_uppercase());
    if !app_slug.is_empty() && text.to_uppercase().starts_with(&prefiks) {
        let liczba: usize = prefiks.chars().count();
        text = text.chars().skip(liczba).collect();
    }
    text.replace('-', " ")
        .replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn oneline(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn tail_trunc(text: &str, limit: usize) -> String {
    if limit == 0 || text.chars().count() <= limit {
        return text.to_owned();
    }
    if limit <= 3 {
        return ".".repeat(limit);
    }
    let obciete: String = text.chars().take(limit - 3).collect();
    format!("{obciete}...")
}

fn clip(text: &str, n: usize) -> String {
    let obciete: String = text.chars().take(n).collect();
    if text.chars().count() > n {
        format!("{obciete}...")
    } else {
        obciete
    }
}

const PRIMARY_ARGS: [(&str, &str); 20] = [
    ("terminal", "command"),
    ("web_search", "query"),
    ("web_extract", "urls"),
    ("read_file", "path"),
    ("write_file", "path"),
    ("patch", "path"),
    ("search_files", "pattern"),
    ("browser_navigate", "url"),
    ("browser_click", "ref"),
    ("browser_type", "text"),
    ("image_generate", "prompt"),
    ("text_to_speech", "text"),
    ("vision_analyze", "question"),
    ("skill_view", "name"),
    ("skills_list", "category"),
    ("cronjob_manage", "action"),
    ("execute_code", "code"),
    ("browser_exec", "code"),
    ("delegate_task", "goal"),
    ("skill_manage", "name"),
];
const FALLBACK_PREVIEW_KEYS: [&str; 8] = [
    "query", "text", "command", "path", "name", "prompt", "code", "goal",
];
const TOOL_VERBS: [(&str, &str); 24] = [
    ("web_search", "Searching the web"),
    ("web_extract", "Reading"),
    ("browser_navigate", "Browsing"),
    ("browser_click", "Clicking"),
    ("browser_type", "Typing"),
    ("read_file", "Reading"),
    ("write_file", "Writing"),
    ("patch", "Editing"),
    ("search_files", "Searching files"),
    ("terminal", "Running"),
    ("execute_code", "Running code"),
    ("image_generate", "Generating image"),
    ("video_generate", "Generating video"),
    ("text_to_speech", "Generating speech"),
    ("vision_analyze", "Looking at the image"),
    ("session_search", "Searching past sessions"),
    ("skill_view", "Reading skill"),
    ("skills_list", "Listing skills"),
    ("skill_manage", "Updating skill"),
    ("delegate_task", "Delegating"),
    ("cronjob_manage", "Scheduling"),
    ("clarify", "Asking"),
    ("memory", "Updating memory"),
    ("todo_list", "Updating tasks"),
];

fn get_tool_verb(tool_name: &str) -> Option<&'static str> {
    TOOL_VERBS
        .iter()
        .find(|(nazwa, _)| *nazwa == tool_name)
        .map(|(_, slowo)| *slowo)
}

fn primary_arg_preview(tool_name: &str, args: &Map<String, Value>, max_len: usize) -> Option<String> {
    let key = PRIMARY_ARGS
        .iter()
        .find(|(nazwa, _)| *nazwa == tool_name)
        .map(|(_, k)| *k)
        .or_else(|| {
            FALLBACK_PREVIEW_KEYS
                .iter()
                .find(|k| args.contains_key(**k))
                .copied()
        })?;
    let value = args.get(key)?;
    let tekst = match value {
        Value::Array(items) => {
            if let Some(first) = items.first() {
                tekst_pythona(first)
            } else {
                String::new()
            }
        }
        inne => tekst_pythona(inne),
    };
    let preview = oneline(&tekst);
    if preview.is_empty() {
        None
    } else {
        Some(tail_trunc(&preview, max_len))
    }
}

fn bridge_tool_labels(tool_name: &str, args: &Map<String, Value>) -> Vec<Value> {
    let labels = labels_for_call(tool_name, args);
    labels
}

fn labels_for_call(tool_name: &str, args: &Map<String, Value>) -> Vec<Value> {
    if tool_name == "tool_search" || tool_name == "tool_describe" {
        return bridge_labels(tool_name, args);
    }
    if tool_name != "tool_call" {
        let args_val = Value::Object(Map::clone(args));
        let label = label_for_tool_name(tool_name, Some(&args_val));
        return match label {
            Some(l) if l.get("kind").and_then(Value::as_str) != Some("tool") => vec![l],
            _ => Vec::new(),
        };
    }
    let entries: Vec<Value> = match args.get("calls") {
        Some(Value::Array(lista)) => lista.clone(),
        _ => vec![Value::Object(Map::clone(args))],
    };
    let mut labels = Vec::new();
    for entry in entries {
        let entry_map = entry.as_object();
        let arguments = entry_map.and_then(|m| m.get("arguments"));
        let entry_name = entry_map.and_then(|m| m.get("name"));
        let label = match entry_name {
            Some(Value::String(name)) => label_for_tool_name(name, arguments),
            _ => None,
        };
        labels.push(label.unwrap_or_else(|| unnamed_label(arguments)));
    }
    labels
}

fn bridge_labels(tool_name: &str, args: &Map<String, Value>) -> Vec<Value> {
    if tool_name == "tool_search" {
        let queries = args.get("queries");
        let lista: Option<Vec<&Value>> = match queries {
            Some(Value::String(_)) => queries.map(|q| vec![q]),
            Some(Value::Array(a)) => Some(a.iter().collect()),
            _ => None,
        };
        let first = lista
            .map(|items| {
                items
                    .into_iter()
                    .map(|q| {
                        let nie_puste = prawdziwa(q);
                        if nie_puste {
                            tekst_pythona(q)
                        } else {
                            String::new()
                        }
                    })
                    .find(|s| !system::py_strip(s).is_empty())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        return vec![label_payload(
            "tool",
            "Searching tools",
            &first,
            "🔎",
            "tool_search",
            "",
        )];
    }
    let names = args.get("names");
    let count = match names {
        Some(Value::String(_)) => 1,
        Some(Value::Array(a)) => a.len(),
        _ => 0,
    };
    let action = if count == 1 {
        "1 tool".to_owned()
    } else {
        format!("{count} tools")
    };
    vec![label_payload(
        "tool",
        "Reading tool details",
        &action,
        "📖",
        "tool_describe",
        "",
    )]
}

fn label_payload(kind: &str, app: &str, action: &str, emoji: &str, name: &str, preview: &str) -> Value {
    let text = if action.is_empty() {
        app.to_owned()
    } else {
        format!("{app} · {action}")
    };
    let mut m = Map::new();
    m.insert("kind".to_owned(), Value::String(kind.to_owned()));
    m.insert("app".to_owned(), Value::String(app.to_owned()));
    m.insert("action".to_owned(), Value::String(action.to_owned()));
    m.insert("emoji".to_owned(), Value::String(emoji.to_owned()));
    m.insert("text".to_owned(), Value::String(text));
    m.insert("name".to_owned(), Value::String(name.to_owned()));
    m.insert("preview".to_owned(), Value::String(preview.to_owned()));
    Value::Object(m)
}

fn unnamed_label(arguments: Option<&Value>) -> Value {
    let preview = arg_preview("", arguments);
    label_payload("tool", "Unnamed call", "", "⚡", "", &preview)
}

fn label_for_tool_name(name: &str, arguments: Option<&Value>) -> Option<Value> {
    if system::py_strip(name).is_empty() {
        return None;
    }
    let args_map = arguments.and_then(Value::as_object);
    if let Some((connector, tool)) = parse_connector_name(name) {
        let mut action = akcja_fraza(tool, connector);
        if let Some(Value::String(alias)) = args_map.and_then(|m| m.get("connector_alias")) {
            let alias = system::py_strip(alias);
            if !alias.is_empty() {
                action = format!("{action} ({alias})");
            }
        }
        let preview = arg_preview(name, arguments);
        return Some(label_payload(
            "connector",
            &app_title(connector),
            &action,
            "🔗",
            name,
            &preview,
        ));
    }
    if let Some(reszta) = name.strip_prefix(MCP_TOOL_NAME_PREFIX) {
        let (server, tool) = match reszta.split_once("__") {
            Some((s, t)) => (s, t),
            None => (reszta, ""),
        };
        if !tool.is_empty() {
            let preview = arg_preview(name, arguments);
            return Some(label_payload(
                "mcp",
                &app_title(server),
                &akcja_fraza(tool, ""),
                "🔌",
                name,
                &preview,
            ));
        }
    }
    let verb = get_tool_verb(name).unwrap_or("");
    let app = if verb.is_empty() {
        app_title(name)
    } else {
        verb.to_owned()
    };
    let preview = arg_preview(name, arguments);
    Some(label_payload(
        "tool",
        &app,
        "",
        "⚡",
        name,
        &preview,
    ))
}

fn parse_connector_name(name: &str) -> Option<(&str, &str)> {
    let mut parts = name.splitn(3, "__");
    let prefix = parts.next()?;
    let connector = parts.next()?;
    let tool = parts.next()?;
    if prefix != "connectors" || connector.is_empty() || tool.is_empty() {
        return None;
    }
    if connector
        .chars()
        .chain(tool.chars())
        .any(|ch| ch.is_whitespace() || ch == '\u{feff}')
    {
        return None;
    }
    Some((connector, tool))
}

fn arg_preview(tool_name: &str, arguments: Option<&Value>) -> String {
    let Some(args) = arguments.and_then(Value::as_object) else {
        return String::new();
    };
    if args.is_empty() {
        return String::new();
    }
    let mut args = Map::clone(args);
    if tool_name == "browser_type" {
        if let Some(Value::String(text)) = args.get("text").cloned() {
            args.insert("text".to_owned(), Value::String(crate::utajnij(&text)));
        }
    } else if tool_name == "browser_exec" {
        if let Some(Value::String(code)) = args.get("code").cloned() {
            args.insert("code".to_owned(), Value::String(crate::utajnij(&code)));
        }
    }
    build_tool_preview(tool_name, &args).unwrap_or_default()
}

fn build_tool_preview(tool_name: &str, args: &Map<String, Value>) -> Option<String> {
    if args.is_empty() {
        return None;
    }
    let max_len = 0usize;
    let preview = match tool_name {
        "browser_exec" => {
            let code = str_lub_pusto(args.get("code"));
            let calosc = system::py_strip(&code);
            let pierwsza = system::py_strip(calosc.split('\n').next().unwrap_or(""));
            let label = if let Some(reszta) = pierwsza.strip_prefix('#') {
                system::py_strip(reszta)
            } else {
                ""
            };
            if !label.is_empty() {
                let obciete: String = label.chars().take(79).collect();
                let wynik = if label.chars().count() > 80 {
                    format!("{obciete}…")
                } else {
                    label.to_owned()
                };
                Some(tail_trunc(&wynik, max_len))
            } else {
                let t = oneline(&code);
                if t.is_empty() {
                    None
                } else {
                    Some(tail_trunc(&t, max_len))
                }
            }
        }
        "delegate_task" => {
            let action = str_lub_pusto(args.get("action")).trim().to_lowercase();
            let action_preview = if matches!(action.as_str(), "list" | "steer" | "stop") {
                let id = str_lub_pusto(args.get("subagent_id")).trim().to_owned();
                Some(format!("{action} {id}").trim().to_owned())
            } else {
                None
            };
            if let Some(ap) = action_preview {
                Some(tail_trunc(&ap, max_len))
            } else if let Some(Value::Array(tasks)) = args.get("tasks").filter(|t| {
                t.as_array().is_some_and(|lista| !lista.is_empty())
            }) {
                let goals: Vec<String> = tasks
                    .iter()
                    .filter_map(Value::as_object)
                    .map(|t| {
                        let g = t.get("goal");
                        let s = if g.is_none_or(|v| v.is_null()) {
                            "?".to_owned()
                        } else {
                            let raw = tekst_pythona(g.unwrap());
                            let o = oneline(&raw);
                            if o.is_empty() { "?".to_owned() } else { o }
                        };
                        tail_trunc(&s, 40)
                    })
                    .collect();
                let p = if !goals.is_empty() {
                    format!("{} tasks: {}", goals.len(), goals.join(" | "))
                } else {
                    format!("{} parallel tasks", tasks.len())
                };
                Some(tail_trunc(&p, max_len))
            } else {
                let goal = args.get("goal");
                match goal {
                    None => None,
                    Some(Value::Null) => None,
                    Some(v) => {
                        let t = oneline(&tekst_pythona(v));
                        if t.is_empty() {
                            None
                        } else {
                            Some(tail_trunc(&t, max_len))
                        }
                    }
                }
            }
        }
        "process_manage" => {
            let action = str_lub_pusto(args.get("action"));
            let sid = str_lub_pusto(args.get("session_id"));
            let data = str_lub_pusto(args.get("data"));
            let timeout = args.get("timeout");
            let mut parts: Vec<String> = Vec::new();
            if !action.is_empty() {
                parts.push(action.clone());
            }
            if !sid.is_empty() {
                parts.push(sid.chars().take(16).collect());
            }
            if !data.is_empty() {
                let d: String = data.chars().take(20).collect();
                parts.push(format!("\"{}\"", oneline(&d)));
            }
            if timeout.is_some_and(prawdziwa) && action == "wait" {
                parts.push(format!("{}s", tekst_pythona(timeout.unwrap())));
            }
            let p = parts.join(" ");
            if p.is_empty() { None } else { Some(p) }
        }
        "todo_list" => match args.get("todos") {
            None => Some("reading task list".to_owned()),
            Some(Value::Array(lista)) => {
                let merge = args.get("merge").is_some_and(prawdziwa);
                let verb = if merge { "updating" } else { "planning" };
                Some(format!("{verb} {} task(s)", lista.len()))
            }
            Some(Value::String(s)) => {
                let merge = args.get("merge").is_some_and(prawdziwa);
                let verb = if merge { "updating" } else { "planning" };
                Some(format!("{verb} {} task(s)", s.chars().count()))
            }
            Some(_) => None,
        },
        "terminal" | "execute_code" => {
            let key = if tool_name == "terminal" { "command" } else { "code" };
            args.get(key).and_then(|v| {
                let t = oneline(&tekst_pythona(v));
                if t.is_empty() {
                    None
                } else {
                    Some(tail_trunc(&t, max_len))
                }
            })
        }
        "read_file" => {
            let path = ["path", "file", "filepath"]
                .iter()
                .find_map(|k| args.get(*k).filter(|v| prawdziwa(*v)));
            let path = path?;
            let s = tekst_pythona(path).replace('\\', "/");
            let nazwa = s.rsplit('/').next().unwrap_or("").to_owned();
            let label = if nazwa.is_empty() { s } else { nazwa };
            let offset = args.get("offset");
            let limit = args.get("limit");
            let linia = match offset {
                Some(Value::Number(n)) if n.as_i64().is_some_and(|i| i > 0) => {
                    let off = n.as_i64().unwrap();
                    match limit {
                        Some(Value::Number(l)) if l.as_i64().is_some_and(|i| i > 1) => {
                            format!("L{}-{}", off, off + l.as_i64().unwrap() - 1)
                        }
                        _ => format!("L{off}"),
                    }
                }
                _ => String::new(),
            };
            let p = format!("{label} {linia}").trim().to_owned();
            if p.is_empty() { None } else { Some(tail_trunc(&p, max_len)) }
        }
        "memory" => {
            let ops = args.get("operations");
            let (op, more) = match ops {
                Some(Value::Array(lista)) if !lista.is_empty() => {
                    let first = lista[0].as_object().cloned().unwrap_or_default();
                    let more = if lista.len() > 1 {
                        format!(" ({} more)", lista.len() - 1)
                    } else {
                        String::new()
                    };
                    (first, more)
                }
                _ => (Map::clone(args), String::new()),
            };
            let action = str_lub_pusto(op.get("action"));
            let target = str_lub_pusto(args.get("target"));
            let wynik = if action == "add" {
                let raw = op
                    .get("content")
                    .filter(|v| prawdziwa(*v))
                    .or_else(|| op.get("new_text").filter(|v| prawdziwa(*v)));
                let tresc = raw.map(tekst_pythona).unwrap_or_default();
                format!("+{target}: \"{}\"{more}", clip(&oneline(&tresc), 25))
            } else if matches!(action.as_str(), "replace" | "patch" | "remove") {
                let old_raw = op.get("old_text").filter(|v| prawdziwa(*v));
                let old = old_raw
                    .map(tekst_pythona)
                    .map(|s| oneline(&s))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "<missing old_text>".to_owned());
                let znak = if action == "remove" { '-' } else { '~' };
                let old_obciete: String = old.chars().take(20).collect();
                format!("{znak}{target}: \"{old_obciete}\"{more}")
            } else {
                action
            };
            Some(wynik)
        }
        "send_message" => {
            let target = args
                .get("target")
                .map(tekst_pythona)
                .unwrap_or_else(|| "?".to_owned());
            let message = str_lub_pusto(args.get("message"));
            let message = tail_trunc(&oneline(&message), 20);
            Some(format!("to {target}: \"{message}\""))
        }
        "skill_view" => {
            let name = args
                .get("name")
                .filter(|v| prawdziwa(*v))
                .map(tekst_pythona)
                .map(|s| oneline(&s))
                .unwrap_or_default();
            let file_path = args.get("file_path").filter(|v| prawdziwa(*v));
            let label = match file_path {
                Some(fp) => {
                    let fp = oneline(&tekst_pythona(fp));
                    if !name.is_empty() {
                        format!("{name} → {fp}")
                    } else {
                        fp
                    }
                }
                None => name,
            };
            if label.is_empty() {
                None
            } else {
                Some(tail_trunc(&label, max_len))
            }
        }
        "clarify" => {
            let questions = args.get("questions").and_then(Value::as_array)?;
            let first = questions.first()?.as_object()?;
            let q = str_lub_pusto(first.get("question"));
            let q = oneline(&q);
            if q.is_empty() {
                None
            } else {
                Some(tail_trunc(&q, max_len))
            }
        }
        "session_search" => match args.get("query") {
            None => Some("recall: \"\"".to_owned()),
            Some(Value::String(s)) => Some(format!("recall: \"{}\"", clip(&oneline(s), 25))),
            Some(_) => None,
        },
        "tool_call" | "tool_search" | "tool_describe" => {
            let labels = bridge_tool_labels(tool_name, args);
            if labels.is_empty() {
                primary_arg_preview(tool_name, args, max_len)
            } else {
                let first_text = labels[0]
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let extra = if labels.len() > 1 {
                    format!(" +{}", labels.len() - 1)
                } else {
                    String::new()
                };
                let p = format!("{first_text}{extra}");
                if p.is_empty() { None } else { Some(tail_trunc(&p, max_len)) }
            }
        }
        _ => primary_arg_preview(tool_name, args, max_len),
    };
    preview
}

fn z_etykietami_narzedzi(mut message: Map<String, Value>) -> Map<String, Value> {
    let Some(Value::Array(tool_calls)) = message.get("tool_calls") else {
        return message;
    };
    let mut out: Map<String, Value> = Map::new();
    for call in tool_calls {
        let Some(call_map) = call.as_object() else {
            continue;
        };
        let fn_map = call_map
            .get("function")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let call_id = str_lub_pusto(call_map.get("id"));
        let name = str_lub_pusto(fn_map.get("name"));
        if call_id.is_empty() || !BRIDGE_TOOL_NAMES.contains(&name.as_str()) {
            continue;
        }
        let args_raw = fn_map.get("arguments");
        let args_value = match args_raw {
            Some(Value::String(s)) if !s.is_empty() => serde_json::from_str::<Value>(s).ok(),
            _ => Some(Value::Object(Map::new())),
        };
        let args_map = args_value
            .as_ref()
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let labels = labels_for_call(&name, &args_map);
        if !labels.is_empty() {
            out.insert(call_id, Value::Array(labels));
        }
    }
    if !out.is_empty() {
        message.insert("tool_call_labels".to_owned(), Value::Object(out));
    }
    message
}
