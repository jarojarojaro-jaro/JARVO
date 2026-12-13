#!/usr/bin/env python3
"""Test A/B i pomiar czasu dla czytaj_przyrostowo(..., hermes=True) na prawdziwym SessionDB Hermesa.

Uruchamianie (interpreter Hermesa):
    PYTHONPATH=/home/jaro/.local/share/jarvo/program/hermes/f97608f178d1:/home/jaro/dev/JARVO-gemini-2/hq/plugin \
      /home/jaro/.local/share/jarvo/program/hermes/f97608f178d1/.venv/bin/python \
      tests/live/czytnik_hermes_ab.py [--ziarno 1312] [--kroki 600] [--pomiar]
"""

from __future__ import annotations

import argparse
import difflib
import json
import random
import sqlite3
import statistics
import sys
import tempfile
import time
from collections import Counter
from pathlib import Path
from typing import Any

# Dopisz lokalny hq/plugin jeśli nie podano go w PYTHONPATH (Hermesa podaje wywołujący).
_PLUGIN_DIR = Path(__file__).resolve().parents[2] / "hq" / "plugin"
if str(_PLUGIN_DIR) not in sys.path:
    sys.path.insert(0, str(_PLUGIN_DIR))

import czytnik as cz  # noqa: E402
from agent.context_compressor import (  # noqa: E402
    LEGACY_SUMMARY_PREFIX,
    SUMMARY_PREFIX,
    _MERGED_PRIOR_CONTEXT_HEADER,
    _MERGED_SUMMARY_DELIMITER,
    _SUMMARY_END_MARKER,
)
from agent.turn_failure_copy import FAILED_TURN_NOTICE, PARTIAL_FAILED_TURN_NOTICE  # noqa: E402
from hermes_state import SessionDB  # noqa: E402


def _zapisz_config_home(home: Path, *, show_commentary: bool = True, interim: bool = True) -> None:
    (home / "config.yaml").write_text(
        f"display:\n  show_commentary: {'true' if show_commentary else 'false'}\n"
        f"  interim_assistant_messages: {'true' if interim else 'false'}\n",
        encoding="utf-8",
    )


def _wyzeruj_indeks_legacy(db_path: Path, sid: str) -> None:
    """Symuluje sesję sprzed wprowadzenia kolumn display_order / display_identity (tylko na pliku tymczasowym)."""
    conn = sqlite3.connect(db_path)
    try:
        with conn:
            conn.execute(
                "UPDATE messages SET display_order = NULL, display_identity = NULL WHERE session_id = ?",
                (sid,),
            )
    finally:
        conn.close()


def _zakoduj_tresc(content: Any) -> Any:
    if isinstance(content, str) or content is None:
        return content
    return cz.PREFIKS_JSON + json.dumps(content)


def _wstaw_legacy_sql(
    db_path: Path,
    sid: str,
    *,
    role: str,
    content: Any,
    timestamp: float,
    compressed_summary: int = 0,
    display_kind: str | None = None,
    display_metadata: dict | None = None,
    active: int = 1,
    compacted: int = 0,
) -> int:
    """Wstawia wiersz w formacie starego Hermesa (bez display_identity i z wyzerowanym display_order)."""
    encoded = _zakoduj_tresc(content)
    meta_json = json.dumps(display_metadata) if display_metadata is not None else None
    conn = sqlite3.connect(db_path)
    try:
        with conn:
            cur = conn.execute(
                "INSERT INTO messages (session_id, role, content, timestamp, _compressed_summary, "
                "active, compacted, display_kind, display_metadata, display_identity) "
                "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)",
                (sid, role, encoded, timestamp, compressed_summary, active, compacted, display_kind, meta_json),
            )
            row_id = int(cur.lastrowid)
            conn.execute(
                "UPDATE messages SET display_order = NULL, display_identity = NULL WHERE id = ?",
                (row_id,),
            )
            return row_id
    finally:
        conn.close()


def _codex_items(komentarz: str, final: str | None = None) -> list[dict[str, Any]]:
    items: list[dict[str, Any]] = [
        {
            "type": "message",
            "role": "assistant",
            "phase": "commentary",
            "content": [{"type": "output_text", "text": komentarz}],
        }
    ]
    if final is not None:
        items.append(
            {
                "type": "message",
                "role": "assistant",
                "phase": "final",
                "content": [{"type": "output_text", "text": final}],
            }
        )
    return items


def _kanoniczny_json(pozycje: list[dict] | None) -> str:
    return json.dumps(pozycje, sort_keys=True, ensure_ascii=False)


def _diff_json(przyrost: list[dict] | None, pelny: list[dict] | None) -> str:
    a = json.dumps(przyrost, sort_keys=True, ensure_ascii=False, indent=2).splitlines(keepends=True)
    b = json.dumps(pelny, sort_keys=True, ensure_ascii=False, indent=2).splitlines(keepends=True)
    return "".join(difflib.unified_diff(b, a, fromfile="pelny", tofile="przyrostowo", n=3))


class GeneratorHermesa:
    """Deterministyczny generator operacji na prawdziwym SessionDB."""

    def __init__(self, db: SessionDB, db_path: Path, home: Path, rng: random.Random):
        self.db = db
        self.db_path = db_path
        self.home = home
        self.rng = rng
        self.ts = 1_700_000_000.0
        self.seq = 0
        self.stany: dict[str, dict | None] = {}
        self.poprzednie: dict[str, list[dict] | None] = {}
        self.liczniki: Counter[str] = Counter()
        self.kroki_wykonane = 0
        self.pierwsza_roznica: dict[str, Any] | None = None

    def _next_ts(self) -> float:
        self.ts += 1.0
        return self.ts

    def _next_id(self) -> int:
        self.seq += 1
        return self.seq

    def sprawdz(self, sid: str, opis_akcji: str) -> bool:
        self.kroki_wykonane += 1
        poz_p, stan_p, rodzaj_p = cz.czytaj_przyrostowo(
            self.db_path, sid, self.stany.get(sid), hermes=True, home=self.home
        )
        poz_f, _, rodzaj_f = cz.czytaj_przyrostowo(
            self.db_path, sid, None, hermes=True, home=self.home
        )
        self.liczniki[rodzaj_p] += 1

        j_p = _kanoniczny_json(poz_p)
        j_f = _kanoniczny_json(poz_f)
        blad_kontraktu = None
        if j_p != j_f:
            blad_kontraktu = "roznica_tresci"
        elif rodzaj_p == "bez_zmian" and self.poprzednie.get(sid) is not None and poz_p is not self.poprzednie[sid]:
            blad_kontraktu = "naruszenie_tozsamosci_listy_bez_zmian"
        elif rodzaj_p == "przyrost" and self.poprzednie.get(sid) is not None:
            stare = self.poprzednie[sid] or []
            if poz_p is None or not all(a is b for a, b in zip(stare, poz_p)):
                blad_kontraktu = "naruszenie_niezmiennosci_prefiksu_przyrost"

        if blad_kontraktu is not None and self.pierwsza_roznica is None:
            self.pierwsza_roznica = {
                "krok": self.kroki_wykonane,
                "sesja": sid,
                "akcja": opis_akcji,
                "rodzaj": rodzaj_p,
                "rodzaj_pelny": rodzaj_f,
                "powod": blad_kontraktu,
                "diff": _diff_json(poz_p, poz_f) if blad_kontraktu == "roznica_tresci" else "",
            }
            return False

        self.stany[sid] = stan_p
        self.poprzednie[sid] = poz_p
        return True

    def _aktywne(self, sid: str) -> list[dict[str, Any]]:
        return self.db.get_messages(sid, include_compacted=False)

    def _utworz_sesje(self, sid: str, tytul: str) -> None:
        self.db.create_session(sid, source="api_server", display_name=tytul, model="test-model")

    def akcja_user(self, sid: str) -> str:
        n = self._next_id()
        ts = self._next_ts()
        wariant = self.rng.choice(("zwykly", "steer", "multimodal", "z_kontekstem_pamieci"))
        if wariant == "zwykly":
            self.db.append_message(sid, "user", f"Pytanie uzytkownika #{n}", timestamp=ts)
        elif wariant == "steer":
            self.db.append_message(sid, "user", f"Korekta kursu #{n}", display_kind="steer", timestamp=ts)
        elif wariant == "multimodal":
            content = [
                {"type": "text", "text": f"Zrzut ekranu #{n}"},
                {"type": "image_url", "image_url": {"url": f"https://example.invalid/{n}.png"}},
            ]
            self.db.append_message(sid, "user", content, timestamp=ts)
        else:
            self.db.append_message(
                sid,
                "user",
                f"Zadanie z pamiecia #{n}\n<memory-context>ukryty wpis</memory-context>",
                timestamp=ts,
            )
        return f"user:{wariant}"

    def akcja_assistant(self, sid: str) -> str:
        n = self._next_id()
        ts = self._next_ts()
        wariant = self.rng.choice(("zwykly", "reasoning", "reasoning_content", "nieoznaczona_nieudana", "oznaczona_nieudana"))
        if wariant == "zwykly":
            self.db.append_message(sid, "assistant", f"Odpowiedz #{n}", timestamp=ts)
        elif wariant == "reasoning":
            self.db.append_message(
                sid,
                "assistant",
                f"Odpowiedz z mysla #{n}",
                reasoning=f"Krok rozumowania #{n}",
                reasoning_details=[{"type": "text", "text": f"szczegol #{n}"}],
                timestamp=ts,
            )
        elif wariant == "reasoning_content":
            self.db.append_message(
                sid,
                "assistant",
                f"Odpowiedz z reasoning_content #{n}",
                reasoning_content=f"Mysl RC #{n}",
                timestamp=ts,
            )
        elif wariant == "nieoznaczona_nieudana":
            tekst = self.rng.choice((FAILED_TURN_NOTICE, PARTIAL_FAILED_TURN_NOTICE))
            self.db.append_message(sid, "assistant", tekst, timestamp=ts)
        else:
            self.db.append_message(
                sid,
                "assistant",
                FAILED_TURN_NOTICE,
                display_kind="failed_turn",
                display_metadata={"failure_reason": "timeout"},
                timestamp=ts,
            )
        return f"assistant:{wariant}"

    def akcja_narzedzia(self, sid: str) -> str:
        n = self._next_id()
        call_id = f"call_{n}"
        wariant = self.rng.choice(("terminal", "bridge_search", "bridge_call", "wsad_2"))
        if wariant == "terminal":
            tcalls = [{"id": call_id, "type": "function", "function": {"name": "terminal", "arguments": json.dumps({"command": f"echo {n}"})}}]
            self.db.append_message(
                sid, "assistant", "", tool_calls=tcalls, reasoning=f"uruchomie echo {n}", timestamp=self._next_ts()
            )
            self.db.append_message(
                sid, "tool", f"wynik-{n}", tool_call_id=call_id, tool_name="terminal", timestamp=self._next_ts()
            )
        elif wariant == "bridge_search":
            tcalls = [{"id": call_id, "type": "function", "function": {"name": "tool_search", "arguments": json.dumps({"queries": ["gmail"]})}}]
            self.db.append_message(sid, "assistant", "", tool_calls=tcalls, timestamp=self._next_ts())
            self.db.append_message(sid, "tool", "[]", tool_call_id=call_id, tool_name="tool_search", timestamp=self._next_ts())
        elif wariant == "bridge_call":
            tcalls = [{
                "id": call_id,
                "type": "function",
                "function": {"name": "tool_call", "arguments": json.dumps({"name": "mcp__demo__ping", "arguments": {"x": n}})},
            }]
            self.db.append_message(sid, "assistant", "", tool_calls=tcalls, reasoning_content=f"wołam mcp {n}", timestamp=self._next_ts())
            self.db.append_message(sid, "tool", f"pong {n}", tool_call_id=call_id, tool_name="tool_call", timestamp=self._next_ts())
        else:
            c1, c2 = f"call_{n}a", f"call_{n}b"
            batch = [
                {
                    "role": "assistant",
                    "content": "",
                    "tool_calls": [
                        {"id": c1, "type": "function", "function": {"name": "read_file", "arguments": '{"path": "a.txt"}'}},
                        {"id": c2, "type": "function", "function": {"name": "read_file", "arguments": '{"path": "b.txt"}'}},
                    ],
                    "reasoning": f"czytam dwa pliki #{n}",
                    "timestamp": self._next_ts(),
                },
                {"role": "tool", "content": "tresc A", "tool_call_id": c1, "tool_name": "read_file", "timestamp": self._next_ts()},
                {"role": "tool", "content": "tresc B", "tool_call_id": c2, "tool_name": "read_file", "timestamp": self._next_ts()},
            ]
            self.db.append_messages_batch(sid, batch)
        return f"narzedzia:{wariant}"

    def akcja_codex(self, sid: str) -> str:
        n = self._next_id()
        ts = self._next_ts()
        wariant = self.rng.choice(("komentarz_i_final", "komentarz_w_tresci", "komentarz_think", "komentarz_ze_streszczeniem"))
        kom = f"Sprawdzam katalog #{n}."
        fin = f"Gotowe rozwiazanie #{n}."
        if wariant == "komentarz_i_final":
            self.db.append_message(
                sid,
                "assistant",
                fin,
                reasoning=f"{kom}\n\nPrywatna mysl #{n}",
                codex_message_items=_codex_items(kom, fin),
                timestamp=ts,
            )
        elif wariant == "komentarz_w_tresci":
            self.db.append_message(
                sid,
                "assistant",
                f"{kom}\n{fin}",
                reasoning=kom,
                codex_message_items=_codex_items(kom, None),
                timestamp=ts,
            )
        elif wariant == "komentarz_think":
            kom_t = f"<think>wewnetrzne</think>Komentarz publiczny #{n}"
            self.db.append_message(
                sid,
                "assistant",
                fin,
                reasoning=f"{kom_t}\nReszta mysli",
                codex_message_items=_codex_items(kom_t, fin),
                timestamp=ts,
            )
        else:
            tresc = f"{_MERGED_PRIOR_CONTEXT_HEADER}\n{kom}\n{_MERGED_SUMMARY_DELIMITER}\n{SUMMARY_PREFIX}\nStreszczenie #{n}"
            self.db.append_message(
                sid,
                "assistant",
                tresc,
                _compressed_summary=True,
                codex_message_items=_codex_items(kom, None),
                timestamp=ts,
            )
        return f"codex:{wariant}"

    def akcja_model_only(self, sid: str) -> str:
        n = self._next_id()
        self.db.append_message(
            sid,
            "user",
            f"Wewnetrzny bodziec #{n}",
            display_metadata={"model_only": True, "source": "internal"},
            timestamp=self._next_ts(),
        )
        return "model_only"

    def akcja_reakcja_lub_edycja(self, sid: str) -> str:
        aktywne = self._aktywne(sid)
        if not aktywne:
            return self.akcja_user(sid)
        wariant = self.rng.choice(("reakcja", "usun_reakcje", "edytuj_user", "display_kind"))
        if wariant in ("reakcja", "usun_reakcje"):
            cel = self.rng.choice(aktywne)
            emoji = self.rng.choice(("👍", "🔥", "✅")) if wariant == "reakcja" else None
            self.db.set_message_reaction(sid, cel["id"], emoji)
            return f"meta:{wariant}"
        if wariant == "edytuj_user":
            uzytkownicy = [m for m in aktywne if m["role"] == "user" and isinstance(m.get("content"), str)]
            if uzytkownicy:
                cel = self.rng.choice(uzytkownicy)
                stara = cel["content"]
                # Czasem dokładnie ta sama długość bajtowa
                if len(stara) >= 4 and self.rng.random() < 0.5:
                    nowa = ("Z" if stara[0] != "Z" else "A") + stara[1:]
                else:
                    nowa = f"{stara} [edytowane {self._next_id()}]"
                self.db.set_user_message_content(sid, cel["id"], nowa)
                return "meta:edytuj_user"
        tekstowi = [m for m in aktywne if isinstance(m.get("content"), str) and m["content"]]
        if tekstowi:
            cel = tekstowi[-1]
            self.db.set_latest_matching_message_display_kind(
                sid,
                role=cel["role"],
                content=cel["content"],
                display_kind=self.rng.choice(("steer", "failed_turn")),
                display_metadata={"marked": self._next_id()},
            )
            return "meta:display_kind"
        return self.akcja_user(sid)

    def akcja_kompresja(self, sid: str, *, wariant: str | None = None) -> str:
        aktywne = self._aktywne(sid)
        if len(aktywne) < 2:
            self.akcja_user(sid)
            self.akcja_assistant(sid)
            aktywne = self._aktywne(sid)
        n = self._next_id()
        if wariant is None:
            wariant = self.rng.choice(("samodzielna", "scalona_granica", "scalona_koniec", "multimodal_bez_flagi", "z_watermarkiem"))
        tail = aktywne[-2:] if len(aktywne) >= 3 else aktywne[-1:]

        if wariant == "samodzielna":
            compacted = [
                {
                    "role": "user",
                    "content": f"{SUMMARY_PREFIX}\nPodsumowanie sesji #{n}\n{_SUMMARY_END_MARKER}",
                    "_compressed_summary": True,
                    "timestamp": self._next_ts(),
                },
                *[{k: v for k, v in m.items() if k != "id"} for m in tail],
            ]
            self.db.archive_and_compact(sid, compacted, tail_count=len(tail))
        elif wariant == "scalona_granica":
            compacted = [
                {
                    "role": "user",
                    "content": (
                        f"{_MERGED_PRIOR_CONTEXT_HEADER}\nZachowane pytanie #{n}\n"
                        f"{_MERGED_SUMMARY_DELIMITER}\n{SUMMARY_PREFIX}\nStreszczenie #{n}"
                    ),
                    "_compressed_summary": True,
                    "timestamp": self._next_ts(),
                },
                {
                    "role": "assistant",
                    "content": f"Kontynuacja po scaleniu #{n}",
                    "timestamp": self._next_ts(),
                },
            ]
            self.db.archive_and_compact(sid, compacted)
        elif wariant == "scalona_koniec":
            compacted = [
                {
                    "role": "user",
                    "content": f"{LEGACY_SUMMARY_PREFIX} Stare podsumowanie #{n}\n{_SUMMARY_END_MARKER}\nZywe pytanie #{n}",
                    "_compressed_summary": True,
                    "timestamp": self._next_ts(),
                }
            ]
            self.db.archive_and_compact(sid, compacted)
        elif wariant == "multimodal_bez_flagi":
            # Nośnik kompresji w treści listowej bez flagi _compressed_summary=True
            compacted = [
                {
                    "role": "user",
                    "content": [
                        {"type": "text", "text": f"{_MERGED_PRIOR_CONTEXT_HEADER}\nPytanie z obrazem #{n}"},
                        {"type": "image_url", "image_url": {"url": f"https://example.invalid/c{n}.png"}},
                        {"type": "text", "text": f"{_MERGED_SUMMARY_DELIMITER}\n{SUMMARY_PREFIX}\nStreszczenie mm #{n}"},
                    ],
                    "_compressed_summary": False,
                    "timestamp": self._next_ts(),
                }
            ]
            self.db.archive_and_compact(sid, compacted)
        else:
            wm = self.db.get_active_message_watermark(sid)
            # Wiersz dopisany po watermarku (symulacja równoległego zapisu w trakcie kompresji)
            self.db.append_message(sid, "user", f"Wiadomosc po watermarku #{n}", timestamp=self._next_ts())
            compacted = [
                {
                    "role": "user",
                    "content": f"{SUMMARY_PREFIX}\nPodsumowanie z watermarkiem #{n}",
                    "_compressed_summary": True,
                    "timestamp": self._next_ts(),
                }
            ]
            self.db.archive_and_compact(sid, compacted, watermark=wm)
        return f"kompresja:{wariant}"

    def akcja_rewind(self, sid: str) -> str:
        aktywne = self._aktywne(sid)
        uzytkownicy = [m for m in aktywne if m["role"] == "user" and not (m.get("display_metadata") or {}).get("model_only")]
        if not uzytkownicy:
            return self.akcja_user(sid)
        wariant = self.rng.choice(("rewind_to_message", "rewind_user_turn"))
        if wariant == "rewind_user_turn":
            try:
                self.db.rewind_user_turn(sid, -1)
                return "rewind:user_turn"
            except Exception:
                pass
        cel = self.rng.choice(uzytkownicy[-3:])
        try:
            self.db.rewind_to_message(sid, cel["id"])
            return "rewind:to_message"
        except Exception:
            return self.akcja_user(sid)

    def akcja_zamknij_i_wznow(self, sid: str) -> str:
        self.db.end_session(sid, "user_exit")
        self.db.reopen_session(sid)
        self.db.append_message(sid, "user", f"Po wznowieniu #{self._next_id()}", timestamp=self._next_ts())
        return "wznowienie"

    def akcja_legacy_specjalna(self, sid: str) -> str:
        """Operacje w sesji bez indeksu wyświetlania (ćwiczą _legacy_display_page)."""
        wariant = self.rng.choice((
            "dopisz_zwykly_sql",
            "dopisz_duplikat_sql",
            "dopisz_nosnik_mm_bez_flagi_i_kopie",
            "dopisz_nosnik_tekst_i_kopie",
            "dopisz_sessiondb",
            "odbuduj_i_znow_wyzeruj",
        ))
        n = self._next_id()
        ts = self._next_ts()
        if wariant == "dopisz_zwykly_sql":
            _wstaw_legacy_sql(self.db_path, sid, role="user", content=f"Legacy tekst #{n}", timestamp=ts)
            return "legacy:dopisz_zwykly_sql"
        if wariant == "dopisz_duplikat_sql":
            # Duplikat istniejącego wiersza w sesji legacy
            conn = sqlite3.connect(self.db_path)
            try:
                w = conn.execute(
                    "SELECT role, content, timestamp FROM messages "
                    "WHERE session_id = ? AND (active = 1 OR compacted = 1) AND role IN ('user', 'assistant') "
                    "ORDER BY id DESC LIMIT 1",
                    (sid,),
                ).fetchone()
            finally:
                conn.close()
            if w is not None:
                _wstaw_legacy_sql(
                    self.db_path,
                    sid,
                    role=w[0],
                    content=cz._dekoduj_tresc(w[1]),
                    timestamp=float(w[2]),
                )
                return "legacy:dopisz_duplikat_sql"
        if wariant == "dopisz_nosnik_mm_bez_flagi_i_kopie":
            # Najpierw wstawia nośnik kompresji listowy BEZ flagi _compressed_summary (w sesji legacy),
            # a osobno zwraca opis — kopię o tym samym ts może dopisać następny krok lub zaraz po sprawdzeniu.
            mm = [
                {"type": "text", "text": f"{_MERGED_PRIOR_CONTEXT_HEADER}\nPytanie MM legacy #{n}"},
                {"type": "text", "text": f"{_MERGED_SUMMARY_DELIMITER}\n{SUMMARY_PREFIX}\nStreszczenie #{n}"},
            ]
            _wstaw_legacy_sql(self.db_path, sid, role="user", content=mm, timestamp=ts, compressed_summary=0)
            if not self.sprawdz(sid, "legacy:nosnik_mm_bez_flagi"):
                return "legacy:nosnik_mm_bez_flagi"
            # Teraz dopisz rozpakowaną treść z tym samym timestampem (jak po kompresji w starym formacie)
            _wstaw_legacy_sql(
                self.db_path,
                sid,
                role="user",
                content=[{"type": "text", "text": f"Pytanie MM legacy #{n}"}],
                timestamp=ts,
                compressed_summary=0,
            )
            return "legacy:kopia_po_nosniku_mm_bez_flagi"
        if wariant == "dopisz_nosnik_tekst_i_kopie":
            tresc = f"{_MERGED_PRIOR_CONTEXT_HEADER}\nPytanie tekst legacy #{n}\n{_MERGED_SUMMARY_DELIMITER}\n{SUMMARY_PREFIX}\nStreszczenie #{n}"
            _wstaw_legacy_sql(self.db_path, sid, role="user", content=tresc, timestamp=ts, compressed_summary=0)
            if not self.sprawdz(sid, "legacy:nosnik_tekst_bez_flagi"):
                return "legacy:nosnik_tekst_bez_flagi"
            _wstaw_legacy_sql(
                self.db_path, sid, role="user", content=f"Pytanie tekst legacy #{n}", timestamp=ts, compressed_summary=0
            )
            return "legacy:kopia_po_nosniku_tekst"
        if wariant == "odbuduj_i_znow_wyzeruj":
            # Prawdziwy backfill _ensure_display_order w SessionDB (read_only=False)
            self.db.get_messages(sid, include_compacted=True)
            if not self.sprawdz(sid, "legacy:po_backfill"):
                return "legacy:po_backfill"
            _wyzeruj_indeks_legacy(self.db_path, sid)
            return "legacy:wyzeruj_ponownie"
        self.db.append_message(sid, "assistant", f"Legacy przez SessionDB #{n}", timestamp=ts)
        return "legacy:dopisz_sessiondb"

    def uruchom_scenariusze_celowane(self) -> bool:
        """Gwarantowane scenariusze brzegowe na początku testu A/B."""
        sesje = [
            ("s-glowna", "Glowna sesja testowa"),
            ("s-kompresje", "Sesja z kompresjami"),
            ("s-codex", "Sesja z komentarzami Codex"),
            ("s-legacy", "Sesja bez indeksu"),
            ("s-pusta", "Sesja pusta"),
        ]
        for sid, tytul in sesje:
            self._utworz_sesje(sid, tytul)
            if not self.sprawdz(sid, "init_pusta"):
                return False

        # 1. s-glowna: pełen cykl rozmowy, narzędzia, bridge tools, nieudane tury, model_only, reakcje, rewind, wznowienie
        for fn in (
            lambda: self.akcja_user("s-glowna"),
            lambda: self.akcja_narzedzia("s-glowna"),
            lambda: self.akcja_assistant("s-glowna"),
            lambda: self.akcja_model_only("s-glowna"),
            lambda: self.akcja_reakcja_lub_edycja("s-glowna"),
            lambda: self.akcja_zamknij_i_wznow("s-glowna"),
            lambda: self.akcja_rewind("s-glowna"),
        ):
            opis = fn()
            if not self.sprawdz("s-glowna", f"cel:{opis}"):
                return False

        # 2. s-kompresje: wszystkie warianty kompresji + multimodalny nośnik BEZ flagi _compressed_summary dopisany przyrostowo
        self.akcja_user("s-kompresje")
        self.akcja_assistant("s-kompresje")
        if not self.sprawdz("s-kompresje", "cel:zasiew_kompresje"):
            return False
        for war in ("samodzielna", "scalona_granica", "scalona_koniec", "multimodal_bez_flagi", "z_watermarkiem"):
            opis = self.akcja_kompresja("s-kompresje", wariant=war)
            if not self.sprawdz("s-kompresje", f"cel:{opis}"):
                return False
        # Dopisanie multimodalnego nośnika kompresji bez _compressed_summary jako nowego wiersza (testuje ścieżkę przyrostową!)
        self.db.append_message(
            "s-kompresje",
            "user",
            [
                {"type": "text", "text": f"{_MERGED_PRIOR_CONTEXT_HEADER}\nPytanie MM dopisane"},
                {"type": "image_url", "image_url": {"url": "https://example.invalid/dopisane.png"}},
                {"type": "text", "text": f"{_MERGED_SUMMARY_DELIMITER}\n{SUMMARY_PREFIX}\nStreszczenie dopisane"},
            ],
            _compressed_summary=False,
            timestamp=self._next_ts(),
        )
        if not self.sprawdz("s-kompresje", "cel:dopisz_mm_nosnik_bez_flagi"):
            return False
        # Rewind na kompozytowym nośniku z zachowaniem handoff (prawdziwe rewind_user_turn)
        try:
            self.db.rewind_user_turn("s-kompresje", -1)
            if not self.sprawdz("s-kompresje", "cel:rewind_user_turn_kompozyt"):
                return False
        except Exception:
            pass

        # 3. s-codex: różne warianty codex_message_items + zwykły dopisek po nich
        for _ in range(4):
            opis = self.akcja_codex("s-codex")
            if not self.sprawdz("s-codex", f"cel:{opis}"):
                return False
        self.db.append_message("s-codex", "user", "Kolejne pytanie po codex", timestamp=self._next_ts())
        if not self.sprawdz("s-codex", "cel:user_po_codex"):
            return False

        # 4. s-legacy: zasiew, wyzerowanie indeksu, sprawdzenie nośnika MM bez flagi + jego rozpakowanej kopii
        self.db.append_message("s-legacy", "user", "Pierwsze pytanie legacy", timestamp=self._next_ts())
        self.db.append_message("s-legacy", "assistant", "Pierwsza odpowiedz legacy", timestamp=self._next_ts())
        _wyzeruj_indeks_legacy(self.db_path, "s-legacy")
        if not self.sprawdz("s-legacy", "cel:init_legacy"):
            return False
        ts_mm = self._next_ts()
        _wstaw_legacy_sql(
            self.db_path,
            "s-legacy",
            role="user",
            content=[
                {"type": "text", "text": f"{_MERGED_PRIOR_CONTEXT_HEADER}\nPytanie MM celowane"},
                {"type": "text", "text": f"{_MERGED_SUMMARY_DELIMITER}\n{SUMMARY_PREFIX}\nStreszczenie celowane"},
            ],
            timestamp=ts_mm,
            compressed_summary=0,
        )
        if not self.sprawdz("s-legacy", "cel:legacy_mm_nosnik_bez_flagi"):
            return False
        _wstaw_legacy_sql(
            self.db_path,
            "s-legacy",
            role="user",
            content=[{"type": "text", "text": "Pytanie MM celowane"}],
            timestamp=ts_mm,
            compressed_summary=0,
        )
        if not self.sprawdz("s-legacy", "cel:legacy_kopia_po_mm_bez_flagi"):
            return False
        # Multimodalny nośnik kompresji z obrazem PRZED tekstem (bez _compressed_summary) + rozpakowana kopia
        ts_mm_img = self._next_ts()
        _wstaw_legacy_sql(
            self.db_path,
            "s-legacy",
            role="user",
            content=[
                {"type": "image_url", "image_url": {"url": "https://example.invalid/przed.png"}},
                {"type": "text", "text": f"{SUMMARY_PREFIX}\nStreszczenie po obrazie\n{_SUMMARY_END_MARKER}\nZywe po obrazie"},
            ],
            timestamp=ts_mm_img,
            compressed_summary=0,
        )
        if not self.sprawdz("s-legacy", "cel:legacy_mm_obraz_przed_streszczeniem"):
            return False
        _wstaw_legacy_sql(
            self.db_path,
            "s-legacy",
            role="user",
            content=[{"type": "text", "text": "Zywe po obrazie"}],
            timestamp=ts_mm_img,
            compressed_summary=0,
        )
        if not self.sprawdz("s-legacy", "cel:legacy_kopia_po_mm_obraz_przed"):
            return False

        # 5. s-pusta: dopisanie, odczyt bez zmian, wyczyszczenie i ponowne dopisanie
        self.db.append_message("s-pusta", "user", "Pierwszy wpis w pustej", timestamp=self._next_ts())
        if not self.sprawdz("s-pusta", "cel:pusta_pierwszy"):
            return False
        if not self.sprawdz("s-pusta", "cel:pusta_bez_zmian"):
            return False
        self.db.clear_messages("s-pusta")
        if not self.sprawdz("s-pusta", "cel:pusta_clear"):
            return False
        self.db.append_message("s-pusta", "user", "Po wyczyszczeniu", timestamp=self._next_ts())
        return self.sprawdz("s-pusta", "cel:pusta_po_clear")

    def uruchom_losowe(self, docelowe_kroki: int) -> bool:
        sesje = ("s-glowna", "s-kompresje", "s-codex", "s-legacy", "s-pusta")
        while self.kroki_wykonane < docelowe_kroki:
            sid = self.rng.choice(sesje)
            if sid == "s-legacy":
                akcja = self.rng.choices(
                    ("legacy_spec", "user", "assistant", "narzedzia", "bez_zmian", "kompresja", "rewind", "meta"),
                    weights=(30, 18, 16, 10, 10, 6, 5, 5),
                )[0]
            elif sid == "s-codex":
                akcja = self.rng.choices(
                    ("codex", "user", "assistant", "narzedzia", "bez_zmian", "kompresja", "rewind", "meta"),
                    weights=(32, 18, 14, 10, 10, 6, 5, 5),
                )[0]
            elif sid == "s-kompresje":
                akcja = self.rng.choices(
                    ("kompresja", "user", "assistant", "narzedzia", "rewind", "bez_zmian", "meta", "wznowienie"),
                    weights=(24, 22, 18, 12, 8, 8, 5, 3),
                )[0]
            else:
                akcja = self.rng.choices(
                    ("user", "assistant", "narzedzia", "bez_zmian", "meta", "model_only", "codex", "kompresja", "rewind", "wznowienie"),
                    weights=(24, 22, 16, 10, 8, 5, 4, 4, 4, 3),
                )[0]

            if akcja == "bez_zmian":
                opis = "bez_zmian"
            elif akcja == "user":
                opis = self.akcja_user(sid)
            elif akcja == "assistant":
                opis = self.akcja_assistant(sid)
            elif akcja == "narzedzia":
                opis = self.akcja_narzedzia(sid)
            elif akcja == "codex":
                opis = self.akcja_codex(sid)
            elif akcja == "model_only":
                opis = self.akcja_model_only(sid)
            elif akcja == "meta":
                opis = self.akcja_reakcja_lub_edycja(sid)
            elif akcja == "kompresja":
                opis = self.akcja_kompresja(sid)
            elif akcja == "rewind":
                opis = self.akcja_rewind(sid)
            elif akcja == "wznowienie":
                opis = self.akcja_zamknij_i_wznow(sid)
            elif akcja == "legacy_spec":
                opis = self.akcja_legacy_specjalna(sid)
            else:
                opis = self.akcja_user(sid)

            if not self.sprawdz(sid, opis):
                return False
        return True


def uruchom_ab(ziarno: int, kroki: int) -> int:
    with tempfile.TemporaryDirectory(prefix="jarvo-hermes-ab-") as tmp:
        home = Path(tmp)
        _zapisz_config_home(home)
        db_path = home / "state.db"
        db = SessionDB(db_path)
        t0 = time.monotonic()
        try:
            gen = GeneratorHermesa(db, db_path, home, random.Random(ziarno))
            ok = gen.uruchom_scenariusze_celowane()
            if ok:
                ok = gen.uruchom_losowe(kroki)
            dt = time.monotonic() - t0
        finally:
            db.close()
            cz.zamknij_pule()

    print(f"AB ziarno={ziarno} kroki={gen.kroki_wykonane} czas={dt:.2f}s")
    print(
        f"odczyty: przyrost={gen.liczniki['przyrost']} "
        f"bez_zmian={gen.liczniki['bez_zmian']} "
        f"pelny={gen.liczniki['pelny']} "
        f"brak={gen.liczniki['brak']}"
    )
    if gen.pierwsza_roznica is None:
        print("roznice: 0 (ZGODNOSC PELNA)")
        return 0

    r = gen.pierwsza_roznica
    print(
        f"PIERWSZA ROZNICA: krok={r['krok']} sesja={r['sesja']} akcja={r['akcja']} "
        f"rodzaj={r['rodzaj']} (pelny={r['rodzaj_pelny']}) powod={r['powod']}"
    )
    if r["diff"]:
        print(r["diff"])
    return 1


def uruchom_pomiar(liczba_wierszy: int, proby: int) -> int:
    with tempfile.TemporaryDirectory(prefix="jarvo-hermes-pomiar-") as tmp:
        home = Path(tmp)
        _zapisz_config_home(home)
        db_path = home / "state.db"
        sid = "s-pomiar-3000"
        db = SessionDB(db_path)
        try:
            db.create_session(sid, source="api_server", display_name="Pomiar 3000", model="test-model")
            ts = 1_700_000_000.0
            wsad: list[dict[str, Any]] = []
            for i in range(liczba_wierszy):
                ts += 1.0
                mod = i % 5
                if mod == 0:
                    wsad.append({"role": "user", "content": f"Pytanie pomiarowe numer {i} z kontekstem roboczym.", "timestamp": ts})
                elif mod == 1:
                    wsad.append({
                        "role": "assistant",
                        "content": "",
                        "reasoning": f"Analizuje krok {i}",
                        "tool_calls": [{"id": f"c_{i}", "type": "function", "function": {"name": "terminal", "arguments": f'{{"command": "echo {i}"}}'}}],
                        "timestamp": ts,
                    })
                elif mod == 2:
                    wsad.append({"role": "tool", "content": f"wyjscie polecenia {i}\nlinia 2", "tool_call_id": f"c_{i - 1}", "tool_name": "terminal", "timestamp": ts})
                elif mod == 3:
                    wsad.append({"role": "assistant", "content": f"Odpowiedz koncowa dla tury {i}.", "timestamp": ts})
                else:
                    wsad.append({"role": "user", "content": f"Doprecyzowanie {i}", "display_kind": "steer", "timestamp": ts})
            db.append_messages_batch(sid, wsad, chunk_rows=500)

            # Rozgrzewka (2 odczyty)
            poz0, stan, r0 = cz.czytaj_przyrostowo(db_path, sid, None, hermes=True, home=home)
            assert r0 == "pelny" and poz0 is not None and len(poz0) == liczba_wierszy
            _, stan, _ = cz.czytaj_przyrostowo(db_path, sid, stan, hermes=True, home=home)

            czasy_pelny: list[float] = []
            czasy_bez_zmian: list[float] = []
            czasy_przyrost: list[float] = []

            for _ in range(proby):
                t0 = time.perf_counter()
                p_f, _, rf = cz.czytaj_przyrostowo(db_path, sid, None, hermes=True, home=home)
                czasy_pelny.append((time.perf_counter() - t0) * 1000.0)
                assert rf == "pelny" and p_f is not None

            for _ in range(proby):
                t0 = time.perf_counter()
                p_b, stan, rb = cz.czytaj_przyrostowo(db_path, sid, stan, hermes=True, home=home)
                czasy_bez_zmian.append((time.perf_counter() - t0) * 1000.0)
                assert rb == "bez_zmian" and p_b is not None

            for p in range(proby):
                nowe = []
                for j in range(5):
                    ts += 1.0
                    k = p * 5 + j
                    if j == 0:
                        nowe.append({"role": "user", "content": f"Dopisek pomiarowy {k}", "timestamp": ts})
                    elif j == 1:
                        nowe.append({
                            "role": "assistant",
                            "content": "",
                            "reasoning": f"Mysl dopisku {k}",
                            "tool_calls": [{"id": f"dc_{k}", "type": "function", "function": {"name": "terminal", "arguments": '{"command": "pwd"}'}}],
                            "timestamp": ts,
                        })
                    elif j == 2:
                        nowe.append({"role": "tool", "content": "/tmp", "tool_call_id": f"dc_{k - 1}", "tool_name": "terminal", "timestamp": ts})
                    elif j == 3:
                        nowe.append({"role": "assistant", "content": f"Wynik dopisku {k}", "timestamp": ts})
                    else:
                        nowe.append({"role": "user", "content": f"Potwierdzenie {k}", "timestamp": ts})
                db.append_messages_batch(sid, nowe)
                t0 = time.perf_counter()
                p_inc, stan, rinc = cz.czytaj_przyrostowo(db_path, sid, stan, hermes=True, home=home)
                czasy_przyrost.append((time.perf_counter() - t0) * 1000.0)
                assert rinc == "przyrost" and p_inc is not None

            # Weryfikacja końcowej zgodności po 20 seriach dopisków (+100 wierszy)
            p_koniec, _, _ = cz.czytaj_przyrostowo(db_path, sid, None, hermes=True, home=home)
            assert _kanoniczny_json(p_inc) == _kanoniczny_json(p_koniec)
        finally:
            db.close()
            cz.zamknij_pule()

    med_pelny = statistics.median(czasy_pelny)
    med_bez = statistics.median(czasy_bez_zmian)
    med_przyrost = statistics.median(czasy_przyrost)
    print(f"POMIAR wiersze={liczba_wierszy} proby={proby} (hermes=True, prawdziwy SessionDB)")
    print(f"  pelny:     mediana={med_pelny:.2f} ms (min={min(czasy_pelny):.2f} ms, max={max(czasy_pelny):.2f} ms)")
    print(f"  bez_zmian: mediana={med_bez:.2f} ms (min={min(czasy_bez_zmian):.2f} ms, max={max(czasy_bez_zmian):.2f} ms)")
    print(f"  przyrost (+5 wierszy): mediana={med_przyrost:.2f} ms (min={min(czasy_przyrost):.2f} ms, max={max(czasy_przyrost):.2f} ms)")
    print(f"  przyspieszenie: bez_zmian={med_pelny / med_bez:.1f}x, przyrost={med_pelny / med_przyrost:.1f}x")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description="Test A/B i pomiar czasu czytaj_przyrostowo(..., hermes=True)")
    ap.add_argument("--ziarno", type=int, default=1312, help="ziarno generatora losowego (domyslnie 1312)")
    ap.add_argument("--kroki", type=int, default=600, help="liczba krokow A/B (domyslnie 600)")
    ap.add_argument("--pomiar", action="store_true", help="uruchom pomiar czasu na sesji 3000 wierszy")
    ap.add_argument("--wiersze", type=int, default=3000, help="liczba wierszy dla --pomiar (domyslnie 3000)")
    ap.add_argument("--proby", type=int, default=20, help="liczba prob dla --pomiar (domyslnie 20)")
    args = ap.parse_args()
    if args.pomiar:
        return uruchom_pomiar(args.wiersze, args.proby)
    return uruchom_ab(args.ziarno, args.kroki)


if __name__ == "__main__":
    raise SystemExit(main())
