"""Jarvo HQ: logika pluginu bez FastAPI i bez importów Hermesa: re-eksport z modułu natywnego jarvo_rdzen.

Logika: rust/jarvo-rdzen/src/hq_hq_core.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_hq_core.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_hq_core import (ACTIVITY_LIMIT, ATTACH_MARK, HUASHU_ROOT, JARVO_DIR,  # noqa: F401
                                          JARVO_JS_ROOT, KIND_BY_EXT, KROJE_ROOT, LIB_ROOT, LINKS_FILE,
                                          LINKS_MAX, LINK_TTL, MALARZ_ROOT, OPEN, PREVIEW_KANBAN, SITE_DIRS,
                                          SILNIKJAVA_ROOT, TASK_COLS, TEKSTOWE, TOOL_LABELS, TOOL_VERBS_EN,
                                          TYPY_MIME, UPLOAD_MAX, ZAREZERWOWANE, Any, HOME, Iterable, Path,
                                          Roots, _TU, _clip, _columns, _connect_ro, _hermes_root, _last_event,
                                          _modul, _payload, _tables, _within, activity_from_messages,
                                          compose_message, dataclass, decisions, file_entry, importlib, json,
                                          lib_file, link_for, link_root, links_load, load_fleet, os,
                                          polecenie_folderu, przenosne, re, read_board, read_session_messages,
                                          safe_path, safe_upload_name, sciezki, site_file, site_root, sqlite3,
                                          sys, time, tool_label, typ_pliku, upload_target)

# tests/test_prompt_hermesa.py czyta stałą z AST bez importu modułu (ta sama wartość co w rdzeniu)
PREVIEW_ROOTS = ("workspaces", "missions", "knowledge", "inbox")
