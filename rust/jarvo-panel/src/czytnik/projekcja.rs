//! Projekcja wiadomości Hermesa 1.0.8 (`hermes_cli.web_routers.sessions._project_for_display`,
//! commit a6a705983d77be85fa50121eb5f7768f4f6c321d) w części, którą czyta panel: rodzaj wiersza, streszczenia
//! kompresji (`session_rules.turns`, `agent.compaction_display`) i wycinanie bloków rozumowania ze streszczeń
//! z komentarzem Codeksa (`agent.history_commentary`, `agent.agent_runtime_helpers.strip_think_blocks`,
//! `agent.memory_context.fence_recalled_context`). Redakcja tajemnic idzie przez `crate::utajnij`.

use std::sync::LazyLock;

use fancy_regex::{Regex as FancyRegex, RegexBuilder as FancyRegexBuilder};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::system;
use jarvo_fundament::wzor_py::{wzor_py, wzor_py_granice};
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
const COMPRESSION_CONTINUATION_USER_CONTENT: &str = concat!(
    "Continue from the compressed conversation context above. ",
    "This marker exists because no human user turn was available.",
);
const LEGACY_COMPRESSION_CONTINUATION_USER_CONTENT: &str = concat!(
    "Continue from the compressed conversation context above. This marker exists because the compacted ",
    "transcript contained no preserved user turn.",
);
const SUMMARY_END_MARKER: &str = "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---";
const MERGED_PRIOR_CONTEXT_HEADER: &str = "[PRIOR CONTEXT — for reference only; not a new message]";
const MERGED_SUMMARY_DELIMITER: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";
const CONTENT_REFUSED_DISPLAY_KIND: &str = "content_refused";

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

/// Projekcja wiadomości Hermesa (`_project_for_display`) w zakresie, który czyta `normalizuj`: rodzaj wiersza
/// (`display_kind`) i widoczna treść streszczenia kompresji (`display_content`).
pub(super) fn projektuj(mut message: Map<String, Value>) -> Map<String, Value> {
    if !message.get("display_kind").is_some_and(prawdziwa)
        && let Some(rodzaj) = untyped_failed_turn_display_kind(message.get("role"), message.get("content"))
    {
        message.insert("display_kind".to_owned(), Value::String(rodzaj.to_owned()));
    }
    if is_untyped_scaffold_notice(&message) || is_compression_continuation_marker(&message) {
        message.insert("display_kind".to_owned(), Value::String("hidden".to_owned()));
        return message;
    }
    if rola(&message) == Some("user")
        && let Some(Value::String(wpisana)) = message.get("display_metadata").and_then(|m| m.get("withheld_prompt"))
    {
        let wpisana = Value::String(wpisana.clone());
        message.insert("display_content".to_owned(), wpisana);
    }
    if is_compaction_summary_message(&message) {
        match tresc_bez_streszczenia(&message) {
            None => {
                if !message.get("display_kind").is_some_and(prawdziwa) {
                    message.insert("display_kind".to_owned(), Value::String("hidden".to_owned()));
                }
            }
            Some(tresc) => {
                message.insert("display_content".to_owned(), tresc);
                if message.get("display_kind").and_then(Value::as_str) != Some(CONTENT_REFUSED_DISPLAY_KIND) {
                    message.remove("display_kind");
                }
            }
        }
    }
    if let Some(tresc) = streszczenie_bez_rozumowania(&message) {
        message.insert("display_content".to_owned(), Value::String(tresc));
    }
    message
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
    if super::NIEUDANA_TURA.contains(&s) {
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
        Some(Value::String(s)) => s.trim_start_matches(system::py_isspace).starts_with("[System:"),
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
                if let Some(t) = part_text(item)
                    && !t.is_empty()
                {
                    out.push(t);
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

fn strip_context_summary_handoff(content: &Value) -> Option<Value> {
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
                Some(Value::String(prior))
            }
        }
        Value::Array(items) => {
            let mut prior_blocks: Vec<Value> = Vec::new();
            let mut found_delimiter = false;
            for item in items {
                if let Some(t) = part_text(item)
                    && let Some((before, _)) = t.split_once(MERGED_SUMMARY_DELIMITER)
                {
                    if !system::py_strip(before).is_empty() {
                        prior_blocks.push(with_part_text(item, before));
                    }
                    found_delimiter = true;
                    break;
                }
                prior_blocks.push(item.clone());
            }
            if !found_delimiter {
                let mut legacy_blocks: Vec<Value> = Vec::new();
                for (index, item) in items.iter().enumerate() {
                    if let Some(t) = part_text(item)
                        && let Some((_, po)) = t.split_once(SUMMARY_END_MARKER)
                    {
                        let remainder = po.trim_start_matches(system::py_isspace);
                        if !remainder.is_empty() {
                            legacy_blocks.push(with_part_text(item, remainder));
                        }
                        legacy_blocks.extend_from_slice(&items[index + 1..]);
                        return if legacy_blocks.is_empty() {
                            None
                        } else {
                            Some(Value::Array(legacy_blocks))
                        };
                    }
                }
                return None;
            }
            let mut do_usuniecia = None;
            for (index, item) in prior_blocks.iter_mut().enumerate() {
                let Some(t) = part_text(item) else {
                    continue;
                };
                let lstripped = t.trim_start_matches(system::py_isspace);
                if let Some(leading) = lstripped.strip_prefix(MERGED_PRIOR_CONTEXT_HEADER) {
                    let leading = leading.trim_start_matches(system::py_isspace).to_owned();
                    if !leading.is_empty() {
                        let nowy = with_part_text(item, &leading);
                        *item = nowy;
                    } else {
                        do_usuniecia = Some(index);
                    }
                    break;
                }
            }
            if let Some(index) = do_usuniecia {
                prior_blocks.remove(index);
            }
            if prior_blocks.is_empty() {
                None
            } else {
                Some(Value::Array(prior_blocks))
            }
        }
        _ => None,
    }
}
fn bez_ramki_powtorzenia(content: Value) -> Value {
    match content {
        Value::String(s) => {
            let t = s.trim_start_matches(system::py_isspace);
            if let Some(rest) = t.strip_prefix(INFLIGHT_TASK_REPLAY_HEADER) {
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
        if let Some(rest) = t.strip_prefix(marker)
            && rest.starts_with('\n')
        {
            return Some(rest.trim_start_matches('\n').to_owned());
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

/// Treść bez ramek kompresji (`project_compaction_message_for_display`); `None`: samo streszczenie, nic do pokazania.
fn tresc_bez_streszczenia(m: &Map<String, Value>) -> Option<Value> {
    let tresc = bez_ramki_powtorzenia(strip_context_summary_handoff(m.get("content")?)?);
    Some(if rola(m) == Some("user") {
        bez_scalonego_markera_kontynuacji(tresc)
    } else {
        tresc
    })
}

// ---- komentarze historii (agent/history_commentary.py) ----

/// Streszczenie w wierszu asystenta z komentarzem Codeksa: widoczna treść bez bloków rozumowania i po redakcji.
fn streszczenie_bez_rozumowania(m: &Map<String, Value>) -> Option<String> {
    if rola(m) != Some("assistant")
        || !m.get("codex_message_items").is_some_and(prawdziwa)
        || m.get("display_kind").and_then(Value::as_str) == Some("hidden")
        || !super::jest_podsumowaniem(m)
    {
        return None;
    }
    let tresc = m.get("display_content").or_else(|| m.get("content"))?.as_str()?;
    if !commentary_items(m).iter().any(|text| tresc.contains(text.as_str())) {
        return None;
    }
    let finals = final_items(m);
    if !finals.is_empty() && system::py_strip(tresc) == finals.join("\n") {
        return None;
    }
    Some(visible_commentary(tresc))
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
        let pasuje = phases.contains(&normalized_phase.as_deref());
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
            if pm.get("type").and_then(Value::as_str) == Some("output_text")
                && let Some(Value::String(s)) = pm.get("text")
            {
                tekst.push_str(s);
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
    tool_call_pairs: Vec<FancyRegex>,
    unterminated_reasoning: FancyRegex,
    orphan_reasoning: Regex,
    stray_tool_closer: Regex,
    unterminated_tool_a: FancyRegex,
    unterminated_tool_b: FancyRegex,
    unterminated_tool_c: Regex,
    name_eq: FancyRegex,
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
                let wzor = wzor_py_granice(&format!("<{TOOL_TAG_PREFIX}{esc}\\b[^>]*>.*?</{TOOL_TAG_PREFIX}{esc}>"));
                FancyRegexBuilder::new(&wzor)
                    .case_insensitive(true)
                    .dot_matches_new_line(true)
                    .build()
                    .expect("wzorzec bloku narzędzia")
            })
            .collect();
        let unterminated_reasoning = {
            let wzor = wzor_py_granice(&format!("(?:^|\\n)[ \\t]*<(?:{think_alt})\\b[^>]*>.*"));
            FancyRegexBuilder::new(&wzor)
                .case_insensitive(true)
                .dot_matches_new_line(true)
                .build()
                .expect("wzorzec niezakonczonego rozumowania")
        };
        let orphan_reasoning = Regex::new(&wzor_py(&format!("(?i)</?(?:{think_alt})>\\s*")))
            .expect("wzorzec sierocych znacznikow rozumowania");
        let stray_tool_closer = Regex::new(&wzor_py(&format!(
            "(?i)</{TOOL_TAG_PREFIX}(?:{tool_alt}|function)>\\s*"
        )))
        .expect("wzorzec sierocych zamkniec narzedzi");
        let unterminated_tool_a = {
            let wzor = wzor_py_granice(&format!("^[ \\t]*<{TOOL_TAG_PREFIX}(?:{tool_alt})\\b[^>]*>.*"));
            FancyRegexBuilder::new(&wzor)
                .case_insensitive(true)
                .dot_matches_new_line(true)
                .build()
                .expect("wzorzec niezakonczonego narzedzia a")
        };
        let unterminated_tool_b =
            FancyRegexBuilder::new(&wzor_py_granice("^[ \\t]*[\\w.:-]*</?arg_(?:key|value)\\b[^\\n]*"))
                .case_insensitive(true)
                .build()
                .expect("wzorzec niezakonczonego narzedzia b");
        let unterminated_tool_c =
            Regex::new("(?i)^[^\\n<]*</arg_(?:key|value)>[ \\t\\r]*").expect("wzorzec niezakonczonego narzedzia c");
        let name_eq = FancyRegexBuilder::new(&wzor_py_granice("\\bname\\s*="))
            .case_insensitive(true)
            .build()
            .expect("wzorzec name=");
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
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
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
        if !wz.name_eq.is_match(otwarcie).unwrap_or(false) {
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
            matches!(
                tekst.as_bytes()[poczatek - 1],
                b'\n' | b'\r' | b'.' | b'!' | b'?' | b':'
            )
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
            if let Ok(Some(m)) = wz.unterminated_tool_a.find(slice)
                && m.start() == 0
            {
                out.push_str(&tekst[last..pos]);
                last = start + m.end();
                pos = last;
                continue;
            }
            if let Ok(Some(m)) = wz.unterminated_tool_b.find(slice)
                && m.start() == 0
            {
                out.push_str(&tekst[last..pos]);
                last = start + m.end();
                pos = last;
                continue;
            }
            if let Some(m) = wz.unterminated_tool_c.find(slice)
                && m.start() == 0
            {
                let end = start + m.end();
                if end == tekst.len() || tekst.as_bytes()[end] == b'\n' {
                    out.push_str(&tekst[last..pos]);
                    last = end;
                    pos = end;
                    continue;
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
    if !tekst.contains('<') {
        return tekst.to_owned();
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

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    fn projekcja(wiersz: Value) -> Value {
        let Value::Object(m) = wiersz else { unreachable!() };
        Value::Object(projektuj(m))
    }

    #[test]
    fn rodzaj_wiersza_nieudanej_tury_i_streszczenia() {
        let zwykly = json!({"role": "user", "content": "Cześć, żółć! 😀 e\u{0301}"});
        assert_eq!(projekcja(zwykly.clone()), zwykly);
        for tekst in &super::super::NIEUDANA_TURA[..2] {
            let tresc = format!("  {tekst}\n");
            assert_eq!(
                projekcja(json!({"role": "assistant", "content": tresc})),
                json!({"role": "assistant", "content": tresc, "display_kind": "failed_turn"})
            );
        }
        let oznaczony = json!({"role": "assistant", "content": super::super::NIEUDANA_TURA[0], "display_kind": "x"});
        assert_eq!(projekcja(oznaczony.clone()), oznaczony);
        assert_eq!(
            projekcja(json!({"role": "user", "content": "[CONTEXT SUMMARY]: skrót"})),
            json!({"role": "user", "content": "[CONTEXT SUMMARY]: skrót", "display_kind": "hidden"})
        );
    }

    /// Wiadomość, którą Hermes wstrzymał, ma w bazie zastępczą treść, a tekst właściciela w `display_metadata`.
    #[test]
    fn wstrzymana_wiadomosc_pokazuje_tekst_wlasciciela() {
        let meta = json!({"withheld_prompt": "mój tekst"});
        for tresc in ["zastępcza", "[CONTEXT SUMMARY]: skrót"] {
            let m = projekcja(json!({"role": "user", "content": tresc, "display_kind": "x", "display_metadata": meta}));
            assert_eq!(m["display_content"], "mój tekst", "{tresc}");
        }
        let agent = projekcja(json!({"role": "assistant", "content": "a", "display_metadata": meta}));
        assert_eq!(agent.get("display_content"), None);
    }

    /// Streszczenie dopisane do wiersza asystenta: widać tylko jego wcześniejszą treść, a z komentarzem Codeksa
    /// także bez bloków rozumowania.
    #[test]
    fn streszczenie_scalone_z_odpowiedzia_pokazuje_sama_odpowiedz() {
        let tresc = format!(
            "{MERGED_PRIOR_CONTEXT_HEADER}\nsprawdzam <think>x</think>plik\n{MERGED_SUMMARY_DELIMITER}\n{SUMMARY_PREFIX} skrót"
        );
        let wiersz = json!({"role": "assistant", "content": tresc});
        assert_eq!(
            projekcja(wiersz.clone())["display_content"],
            "sprawdzam <think>x</think>plik"
        );
        let mut z_komentarzem = wiersz;
        z_komentarzem["codex_message_items"] = json!([{"type": "message", "role": "assistant", "phase": "commentary",
            "content": [{"type": "output_text", "text": "sprawdzam <think>x</think>plik"}]}]);
        assert_eq!(projekcja(z_komentarzem)["display_content"], "sprawdzam plik");
    }
}
