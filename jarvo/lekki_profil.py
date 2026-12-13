"""Lekki profil Jarva (`profiles/jarvo-lekki`) dla małych modeli lokalnych (odpowiedź w sekundach).

Jedna brama Hermesa (`gateway.multiplex_profiles: true`) obsługuje każdy profil w `<dane>/profiles/<nazwa>` pod
prefiksem `/p/<nazwa>/…` (w tym `jarvo-lekki`), o ile ma `config.yaml` i własny `API_SERVER_KEY` w `.env`.
Profil lekki nie jest agentem floty (nie ma go w `fleet.yaml` ani na tablicy zadań):
- krótki `SOUL.md` (ok. 120 tokenów);
- zero zestawów narzędzi (`platform_toolsets.api_server: []`);
- wyłączona pamięć, profil użytkownika, sonda środowiska, protokół bota i wytyczne narzędziowe;
- brak `memory.provider`; z wtyczek tylko `jarvo-styl` (dowiązana w `plugins/`): styl odpowiedzi (bez myślników),
  bez pamięci, przypomnień i zgód;
- `terminal.cwd` w katalogu profilu (brak `AGENTS.md`);
- `providers.local-ai.extra_body` ogranicza długość odpowiedzi (`max_tokens: 1024`) i wyłącza myślenie
  (`chat_template_kwargs.enable_thinking: false`, `reasoning_budget: 0`), obok `agent.reasoning_effort: none`.

Sama biblioteka standardowa (Python Jarva). Testy: tests/test_lekki_profil.py.
"""
from __future__ import annotations

import json
import os
import re
import secrets
from pathlib import Path
from typing import Any

from . import local_ai, przenosne
from .sciezki import Uklad

PROFIL = "jarvo-lekki"
WTYCZKA_STYLU = "jarvo-styl"
# Hermes daje wtyczce 10 s na import i register(), a spóźnioną pomija do restartu bramy; 120 s mieści start pod obciążeniem
CZAS_LADOWANIA_WTYCZKI_S = 120
WERSJA_SESJI = "v1"
MAKS_TOKENOW_ODPOWIEDZI = 1024
EXTRA_BODY: dict[str, Any] = {
    "max_tokens": MAKS_TOKENOW_ODPOWIEDZI,
    "chat_template_kwargs": {"enable_thinking": False},
    "reasoning_budget": 0,
}

SOUL = """\
# Jarvo (tryb lekki)

Jesteś Jarvo, osobistym asystentem właściciela w aplikacji Jarvo.
Odpowiadasz po polsku (albo w języku wiadomości właściciela), krótko, rzeczowo i naturalnie.
Działasz w trybie lekkim na lokalnym modelu: odpowiadasz bezpośrednio na pytania, pomagasz myśleć,
redagować i planować, bez uruchamiania narzędzi i bez delegowania zadań do innych agentów floty.
Gdy właściciel prosi o pracę floty, operacje na plikach, terminalu, ekranie lub w internecie,
napisz wprost jednym zdaniem, że wymaga to przełączenia na tryb pełny (`/tryb pelny`) albo modelu w chmurze.
"""

WSKAZOWKA_PLATFORMY = "Rozmawiasz z właścicielem w aplikacji Jarvo (Markdown działa)."
_KLUCZ_API_RE = re.compile(r"^API_SERVER_KEY=.{16,}", re.M)
_LOCAL_KEY_RE = re.compile(r"^LOCAL_AI_API_KEY=(.+)$", re.M)
_PROSTY_KLUCZ = re.compile(r"^[A-Za-z0-9_.-]+$")


def katalog(u: Uklad) -> Path:
    return u.dane / "profiles" / PROFIL


def wpis_local_ai(d: dict, lista: dict[str, dict] | None = None) -> dict[str, Any]:
    """Wpis `providers.local-ai` dla profilu lekkiego: jak `local_ai.wpis`, z `extra_body` ograniczającym
    odpowiedź i wyłączającym myślenie."""
    baza = local_ai.wpis(d, lista) if d else {
        "name": local_ai.NAZWA,
        "base_url": local_ai.ADRES,
        "api_mode": "chat_completions",
        "discover_models": True,
        "enabled": False,
    }
    baza["extra_body"] = {
        "max_tokens": MAKS_TOKENOW_ODPOWIEDZI,
        "chat_template_kwargs": {"enable_thinking": False},
        "reasoning_budget": 0,
    }
    return baza


def konfig_dict(u: Uklad, *, d_local_ai: dict | None = None,
                lista: dict[str, dict] | None = None) -> dict[str, Any]:
    """Pełna struktura `config.yaml` profilu `jarvo-lekki`."""
    d = local_ai.ustawienie(u) if d_local_ai is None else dict(d_local_ai)
    # nie odpytujemy sieci z `local_ai.wpis`, gdy lista nie została podana i local-ai jest wyłączone
    lista_ = lista if lista is not None else ({} if not d.get("wlaczony") else None)
    model = local_ai.model_zapasowy(u, d, lista_ if isinstance(lista_, dict) else None) or "local-model"
    kat = katalog(u).as_posix()
    return {
        "model": {
            "provider": local_ai.KLUCZ,
            "default": model,
        },
        "providers": {
            local_ai.KLUCZ: wpis_local_ai(d, lista_ if isinstance(lista_, dict) else {}),
        },
        "agent": {
            "reasoning_effort": "none",
            "max_turns": 4,
            "execution_guidance": False,
            "task_completion_guidance": False,
            "parallel_tool_call_guidance": False,
            "tool_use_enforcement": False,
            "environment_probe": False,
            "bot_mode_protocol": False,
            "stall_guards": False,
        },
        "memory": {
            "memory_enabled": False,
            "user_profile_enabled": False,
        },
        "skills": {
            "creation_nudge_interval": 0,
        },
        "platform_toolsets": {
            "api_server": [],
        },
        "platform_hints": {
            "api_server": {
                "replace": WSKAZOWKA_PLATFORMY,
            },
        },
        "terminal": {
            "backend": "local",
            "cwd": kat,
        },
        "security": {
            "protected_instruction_files": False,
        },
        "updates": {
            "check": False,
        },
        "plugins": {
            "enabled": [WTYCZKA_STYLU],
            "load_timeout_seconds": CZAS_LADOWANIA_WTYCZKI_S,
        },
    }


def _yaml_skalar(v: Any) -> str:
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    return json.dumps(str(v), ensure_ascii=False)


def _yaml_klucz(k: str) -> str:
    return k if _PROSTY_KLUCZ.fullmatch(k) else json.dumps(k, ensure_ascii=False)


def _yaml_linie(val: Any, wciecie: int = 0) -> list[str]:
    pref = "  " * wciecie
    if isinstance(val, dict):
        if not val:
            return [f"{pref}{{}}"]
        out: list[str] = []
        for k, v in val.items():
            kk = _yaml_klucz(str(k))
            if isinstance(v, dict) and v:
                out.append(f"{pref}{kk}:")
                out.extend(_yaml_linie(v, wciecie + 1))
            elif isinstance(v, list) and v:
                out.append(f"{pref}{kk}:")
                out.extend(_yaml_linie(v, wciecie + 1))
            elif isinstance(v, dict):
                out.append(f"{pref}{kk}: {{}}")
            elif isinstance(v, list):
                out.append(f"{pref}{kk}: []")
            else:
                out.append(f"{pref}{kk}: {_yaml_skalar(v)}")
        return out
    if isinstance(val, list):
        if not val:
            return [f"{pref}[]"]
        out = []
        for item in val:
            if isinstance(item, (dict, list)) and item:
                out.append(f"{pref}-")
                out.extend(_yaml_linie(item, wciecie + 1))
            else:
                out.append(f"{pref}- {_yaml_skalar(item)}")
        return out
    return [f"{pref}{_yaml_skalar(val)}"]


def konfig_yaml(u: Uklad, *, d_local_ai: dict | None = None,
                lista: dict[str, dict] | None = None) -> str:
    naglowek = (
        "# Profil pomocniczy trybu lekkiego (jarvo/lekki_profil.py): nie jest agentem floty.\n"
        "# Krótka instrukcja, zero narzędzi, bez pamięci i skilli, wyłączone myślenie i limit max_tokens.\n"
    )
    return naglowek + "\n".join(_yaml_linie(konfig_dict(u, d_local_ai=d_local_ai, lista=lista))) + "\n"


def _zapisz_jesli_inny(plik: Path, tresc: str, *, tryb: int | None = None) -> bool:
    try:
        if plik.is_file() and plik.read_text(encoding="utf-8") == tresc:
            return False
    except OSError:
        pass
    plik.parent.mkdir(parents=True, exist_ok=True)
    przenosne.zapisz_atomowo(plik, tresc)
    if tryb is not None:
        try:
            if tryb == 0o600:
                przenosne.chron(plik, katalog=False)
            elif os.name != "nt":
                os.chmod(plik, tryb)
        except OSError:
            pass
    return True


def _zapewnij_env(u: Uklad, kat: Path, d: dict) -> bool:
    """Pilnuje własnego `API_SERVER_KEY` w `profiles/jarvo-lekki/.env` i (gdy serwer lokalny wymaga klucza)
    synchronizuje `LOCAL_AI_API_KEY` z `<dane>/.env`."""
    plik = kat / ".env"
    try:
        tekst = plik.read_text(encoding="utf-8") if plik.is_file() else ""
    except OSError:
        tekst = ""
    nowy = tekst
    if not _KLUCZ_API_RE.search(nowy):
        if nowy and not nowy.endswith("\n"):
            nowy += "\n"
        nowy += f"API_SERVER_KEY={secrets.token_hex(32)}\n"
    if d.get("z_kluczem"):
        glowny = u.dane / ".env"
        try:
            g_tekst = glowny.read_text(encoding="utf-8") if glowny.is_file() else ""
        except OSError:
            g_tekst = ""
        m = _LOCAL_KEY_RE.search(g_tekst)
        if m:
            linia = f"LOCAL_AI_API_KEY={m.group(1)}"
            if _LOCAL_KEY_RE.search(nowy):
                nowy = _LOCAL_KEY_RE.sub(lambda _x: linia, nowy, count=1)
            else:
                if nowy and not nowy.endswith("\n"):
                    nowy += "\n"
                nowy += linia + "\n"
    if nowy == tekst:
        return False
    return _zapisz_jesli_inny(plik, nowy, tryb=0o600)


def zapewnij(u: Uklad, *, d_local_ai: dict | None = None,
             lista: dict[str, dict] | None = None) -> dict[str, Any]:
    """Tworzy albo aktualizuje `<dane>/profiles/jarvo-lekki` (SOUL.md, config.yaml, .env z API_SERVER_KEY).
    Idempotentne: bez zmian na dysku, gdy treść się nie zmieniła."""
    kat = katalog(u)
    utworzony = not (kat / "config.yaml").is_file()
    kat.mkdir(parents=True, exist_ok=True)
    d = local_ai.ustawienie(u) if d_local_ai is None else dict(d_local_ai)
    zm = False
    zm |= _zapisz_jesli_inny(kat / "SOUL.md", SOUL)
    zm |= _zapisz_jesli_inny(kat / "config.yaml", konfig_yaml(u, d_local_ai=d, lista=lista))
    zm |= _zapewnij_env(u, kat, d)
    wtyczka = u.dane / "plugins" / WTYCZKA_STYLU
    if wtyczka.is_dir():
        try:
            zm |= przenosne.ustaw_dowiazanie(kat / "plugins" / WTYCZKA_STYLU, wtyczka)
        except OSError:
            pass          # system plików bez dowiązań: tryb lekki działa, tylko bez straży stylu
    wtyczki = kat / "plugins"
    if wtyczki.is_dir():
        for p in wtyczki.iterdir():          # dowiązania wtyczek spoza profilu lekkiego (np. jarvo-wiedza z 223)
            if p.name != WTYCZKA_STYLU and przenosne.jest_dowiazaniem(p):
                try:
                    przenosne._usun_dowiazanie(p)
                    zm = True
                except OSError:
                    pass
    return {"profil": PROFIL, "katalog": str(kat), "utworzony": utworzony, "zmieniony": zm}
