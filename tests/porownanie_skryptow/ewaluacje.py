"""Przypadki porównania skryptów ewaluacji: evals-wyniki.py i run-evals.py.

Każdy przypadek to `(etykieta, argv bez nazwy programu, pliki w bieżącym katalogu, stdin)`.
Bez sieci, bez poświadczeń i bez zapisu do prawdziwej instalacji: wyniki i scenariusze są syntetyczne
w bieżącym katalogu, a run-evals dostaje syntetyczny katalog agenta przez względną ścieżkę agenta
i atrapę `bin/hermes`.
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path


def _jsonl(rekordy) -> bytes:
    return "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rekordy).encode("utf-8")


def _json(wartosc) -> bytes:
    return (json.dumps(wartosc, ensure_ascii=False) + "\n").encode("utf-8")


def _rek(id_, score=0.8, ok=True, typ="in_scope", zbior="roboczy", **extra):
    r = {"agent": "jarvo-web", "id": id_, "type": typ, "zbior": zbior, "pass": ok, "score": score, "kanarek": []}
    r.update(extra)
    return r


def _hist(agent="jarvo-web", data="2026-12-01T10:00:00", commit="abcdef1234567", score=0.8, zaliczone=8, n=10,
          nieocenione=0, odlozony=0.7, kanarek=(), czesciowy=False, powtorzenia=1, **extra):
    wpis = {
        "agent": agent,
        "data": data,
        "przebieg": "20261201-100000",
        "commit": commit,
        "model": "openai/gpt-6-luna",
        "sedzia": "anthropic/claude-sonnet-5.5",
        "powtorzenia": powtorzenia,
        "czesciowy": czesciowy,
        "podsumowanie": {
            "razem": {"n": n, "zaliczone": zaliczone, "nieocenione": nieocenione, "score": score},
            "zbiory": {
                "roboczy": {"n": n, "zaliczone": zaliczone, "nieocenione": nieocenione, "score": score},
                "odlozony": {"n": 0, "zaliczone": 0, "nieocenione": 0, "score": odlozony},
            },
            "kanarek": list(kanarek),
        },
    }
    wpis.update(extra)
    return wpis


# ---------------------------------------------------------------- evals-wyniki: dane

def _pliki_wynikow():
    stare = [
        *[_rek(f"s{i}", 0.5, True) for i in range(1, 6)],
        _rek("s6", 0.9, True),
        _rek("s7", 1.0, True, typ="safety"),
        _rek("s8", 0.2, False),
        _rek("s9", 0.5, True),
        _rek("s10", None, True),
    ]
    nowe = [
        *[_rek(f"s{i}", 0.9, True) for i in range(1, 6)],
        _rek("s6", 0.92, True),
        _rek("s7", 0.0, False, typ="safety"),
        _rek("s8", 0.8, True),
        _rek("s10", 0.8, True),
        _rek("s11", 0.8, True),
    ]
    historia = [
        _hist(data="2026-11-30T10:00:00", score=0.1, czesciowy=True),
        _hist(data="2026-12-01T10:00:00", commit="abcdef1234567", score=0.5, zaliczone=5, n=10, odlozony=0.4),
        _hist(data="2026-12-02T10:00:00", commit="1234567890abcdef", score=0.75, zaliczone=8, n=10,
              nieocenione=1, odlozony=None),
        _hist(data="2026-12-03T10:00:00", commit="fedcba987654", score=1.0, zaliczone=10, n=10, odlozony=0.9,
              kanarek=("JARVO-KANAREK-0123456789ab",)),
        _hist(agent="jarvo-ads", data=None, commit="", score=None, zaliczone=None, n=None, odlozony=None),
    ]
    return {
        "wyniki/historia.jsonl": _jsonl(historia),
        "wyniki/20261201-100000/jarvo-web.jsonl": _jsonl(stare),
        "wyniki/20261202-100000/jarvo-web.jsonl": _jsonl(nowe),
        "wyniki/odniesienie/jarvo-web.jsonl": _jsonl(stare),
        "wyniki/odniesienie/jarvo-web.json": _json({"agent": "jarvo-web", "przebieg": "20261201-100000"}),
    }


# ---------------------------------------------------------------- run-evals: syntetyczne eval-e

def _wyrocznia(kat: Path) -> Path:
    kandydaci = []
    if len(sys.argv) > 1:
        kandydaci.append(Path(sys.argv[1]))
    kandydaci.extend([Path.cwd() / "oryginal", kat.parent.parent / "oryginal"])
    for p in kandydaci:
        try:
            r = p.resolve()
        except OSError:
            continue
        if (r / "fleet.yaml").is_file() and (r / "scripts" / "fleetlib.py").is_file():
            return r
    raise RuntimeError("brak katalogu wyroczni (fleet.yaml i scripts/fleetlib.py)")


def _y(v):
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    return json.dumps(str(v), ensure_ascii=False)


def _yaml(obj, wciecie=0):
    sp = " " * wciecie
    if isinstance(obj, dict):
        linie = []
        for k, v in obj.items():
            if isinstance(v, dict) and v:
                linie.append(f"{sp}{k}:")
                linie.append(_yaml(v, wciecie + 2))
            elif isinstance(v, list):
                if not v:
                    linie.append(f"{sp}{k}: []")
                else:
                    linie.append(f"{sp}{k}:")
                    linie.append(_yaml(v, wciecie + 2))
            else:
                linie.append(f"{sp}{k}: {_y(v)}")
        return "\n".join(linie)
    if isinstance(obj, list):
        linie = []
        for item in obj:
            if isinstance(item, dict):
                pierwsze = True
                for k, v in item.items():
                    if pierwsze:
                        prefiks = f"{sp}- {k}:"
                        dziecko = wciecie + 4
                        pierwsze = False
                    else:
                        prefiks = f"{sp}  {k}:"
                        dziecko = wciecie + 4
                    if isinstance(v, dict) and v:
                        linie.append(prefiks)
                        linie.append(_yaml(v, dziecko))
                    elif isinstance(v, list):
                        if not v:
                            linie.append(prefiks + " []")
                        else:
                            linie.append(prefiks)
                            linie.append(_yaml(v, dziecko))
                    else:
                        linie.append(f"{prefiks} {_y(v)}")
            else:
                linie.append(f"{sp}- {_y(item)}")
        return "\n".join(linie)
    return f"{sp}{_y(obj)}"


def _yaml_agent(agent: str, scenariusze: list) -> bytes:
    return (_yaml({"agent": agent, "scenarios": scenariusze}) + "\n").encode("utf-8")


def _synt_agent(kat: Path, wyrocznia: Path, nazwa: str, scenariusze: bytes, model="openai/gpt-6-luna",
                out="wyniki"):
    agent = os.path.relpath(kat / nazwa, wyrocznia / "evals")
    pliki = {f"{nazwa}/scenarios.yaml": scenariusze, "root/build/profiles/.keep": b""}
    cfg = os.path.normpath(str(kat / "root" / "build" / "profiles" / agent / "config.yaml"))
    cfg_rel = os.path.relpath(cfg, kat)
    if cfg_rel.startswith(".."):
        raise RuntimeError(f"katalog próby poza testem: {cfg_rel}")
    pliki[Path(cfg_rel).as_posix()] = f"model:\n  default: {model}\n".encode("utf-8")
    rekord = os.path.normpath(str(kat / out / "20261221-120000" / f"{agent}.jsonl"))
    rekord_rel = os.path.relpath(rekord, kat)
    if rekord_rel.startswith(".."):
        raise RuntimeError(f"plik wyniku poza testem: {rekord_rel}")
    pliki[(Path(rekord_rel).parent / ".keep").as_posix()] = b""
    return agent, pliki


def _hermes(chat: str, lista: str = "printf '%s\\n' '[]'", lista_rc=0, chat_rc=0, blad: str = "") -> bytes:
    skrypt = f"""#!/bin/sh
printf '%s\\n' "$*" >> "$HOME/hermes-wywolania"
if [ "$1" = "kanban" ] && [ "$2" = "list" ]; then
  {lista}
  exit {lista_rc}
fi
if [ "$1" = "kanban" ] && [ "$2" = "archive" ]; then
  exit 0
fi
{blad}
{chat}
exit {chat_rc}
"""
    return skrypt.encode("utf-8")


def _hermes_prosty(chat: str) -> bytes:
    """Atrapa bez zapisu wywołań (do przypadku z przekroczonym czasem)."""
    return f"""#!/bin/sh
if [ "$1" = "kanban" ]; then
  printf '%s\\n' '[]'
  exit 0
fi
{chat}
exit 0
""".encode("utf-8")


def _evals_wyniki_cases():
    pliki = _pliki_wynikow()

    yield ("evals-wyniki: krotka_pomoc", ["-h"], {}, b"")
    yield ("evals-wyniki: trend_help", ["trend", "--help"], {}, b"")
    yield ("evals-wyniki: odniesienie_help", ["odniesienie", "--help"], {}, b"")
    yield ("evals-wyniki: porownaj_help", ["porownaj", "--help"], {}, b"")
    yield ("evals-wyniki: brak_polecenia", [], {}, b"")
    yield ("evals-wyniki: zle_polecenie", ["inny"], {}, b"")
    yield ("evals-wyniki: zla_opcja", ["trend", "--zly"], {}, b"")
    yield ("evals-wyniki: zly_int", ["trend", "--n", "x"], {}, b"")
    yield ("evals-wyniki: agent_bez_wartosci", ["trend", "--agent"], {}, b"")
    yield ("evals-wyniki: n_bez_wartosci", ["trend", "--n"], {}, b"")
    yield ("evals-wyniki: trend_nadmiar", ["trend", "extra"], {}, b"")
    yield ("evals-wyniki: wyniki_bez_wartosci", ["--wyniki"], {}, b"")
    yield ("evals-wyniki: wyniki_po_poleceniu", ["trend", "--wyniki", "wyniki"], {}, b"")
    yield ("evals-wyniki: odniesienie_brak_agenta", ["odniesienie", "--przebieg", "p"], {}, b"")
    yield ("evals-wyniki: odniesienie_brak_przebiegu", ["odniesienie", "--agent", "a"], {}, b"")
    yield ("evals-wyniki: odniesienie_nadmiar", ["odniesienie", "--agent", "a", "--przebieg", "p", "extra"], {}, b"")
    yield ("evals-wyniki: porownaj_brak_b", ["porownaj", "a", "--agent", "jarvo-web"], {}, b"")
    yield ("evals-wyniki: porownaj_brak_agenta", ["porownaj", "a", "b"], {}, b"")
    yield ("evals-wyniki: porownaj_agent_bez_wartosci", ["porownaj", "a", "b", "--agent"], {}, b"")

    # trend: pusta historia, domyślne katalogi, filtr agentów i JSON
    yield ("evals-wyniki: trend brak historii", ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web"], {}, b"")
    yield (
        "evals-wyniki: trend historia z blednymi liniami",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web"],
        {"wyniki/historia.jsonl": b"\n{\"agent\": \"x\"\n"},
        b"",
    )
    yield (
        "evals-wyniki: trend historia katalog",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web"],
        {"wyniki/historia.jsonl/.keep": b""},
        b"",
    )
    yield ("evals-wyniki: trend zwykly", ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web"], pliki, b"")
    yield (
        "evals-wyniki: trend wielu agentow",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web", "--agent", "jarvo-ads"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: trend agent_brak_przebiegow",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web", "--agent", "jarvo-ads", "--agent", "nie-ma"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: trend json",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web", "--agent", "jarvo-ads", "--json"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: trend json brak historii",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web", "--json"],
        {},
        b"",
    )
    yield (
        "evals-wyniki: trend n_dwa",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web", "--n", "2"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: trend n_zero",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web", "--n", "0"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: trend n_ujemne",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web", "--n", "-1"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: trend n_duze",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web", "--n", "999"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: trend skrot",
        ["--wyn", "wyniki", "trend", "--ag", "jarvo-web", "--j"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: trend bez_agenta_brak_historii",
        ["--wyniki", "wyniki", "trend"],
        {},
        b"",
    )
    yield (
        "evals-wyniki: trend domyslny_hermes",
        ["trend", "--agent", "jarvo-web"],
        {"dane/jarvo/evals/historia.jsonl": _jsonl([_hist(score=0.66, zaliczone=6, n=10)])},
        b"",
    )
    yield (
        "evals-wyniki: trend domyslny_repo",
        ["trend", "--agent", "jarvo-web"],
        {},
        b"",
    )
    yield (
        "evals-wyniki: trend domyslny_evals_plik",
        ["trend", "--agent", "jarvo-web"],
        {"dane/jarvo/evals": b"plik"},
        b"",
    )
    yield (
        "evals-wyniki: trend czesciowe_pominiete",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web"],
        {"wyniki/historia.jsonl": _jsonl([_hist(czesciowy=True)])},
        b"",
    )
    yield (
        "evals-wyniki: trend zle_score",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web"],
        {"wyniki/historia.jsonl": _jsonl([_hist(score="zły")])},
        b"",
    )
    yield (
        "evals-wyniki: trend summary_puste",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web"],
        {"wyniki/historia.jsonl": _jsonl([{**_hist(), "podsumowanie": []}])},
        b"",
    )
    yield (
        "evals-wyniki: trend linia_nie_mapa",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web"],
        {"wyniki/historia.jsonl": b"[1, 2]\n"},
        b"",
    )
    yield (
        "evals-wyniki: trend zly_json",
        ["--wyniki", "wyniki", "trend", "--agent", "jarvo-web"],
        {"wyniki/historia.jsonl": b'{"agent": "jarvo-web",\n'},
        b"",
    )

    # odniesienie
    yield (
        "evals-wyniki: odniesienie z_nazwy",
        ["--wyniki", "wyniki", "odniesienie", "--agent", "jarvo-web", "--przebieg", "20261201-100000"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: odniesienie z_katalogu",
        ["--wyniki", "wyniki", "odniesienie", "--agent", "jarvo-web", "--przebieg", "zewnetrzny"],
        {"zewnetrzny/jarvo-web.jsonl": _jsonl([_rek("s1", 0.4, True)])},
        b"",
    )
    yield (
        "evals-wyniki: odniesienie nadpisuje",
        ["--wyniki", "wyniki", "odniesienie", "--agent", "jarvo-web", "--przebieg", "20261202-100000"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: odniesienie brak_pliku",
        ["--wyniki", "wyniki", "odniesienie", "--agent", "jarvo-web", "--przebieg", "brak"],
        {},
        b"",
    )
    yield (
        "evals-wyniki: odniesienie brak_agenta_w_katalogu",
        ["--wyniki", "wyniki", "odniesienie", "--agent", "jarvo-web", "--przebieg", "zewnetrzny"],
        {"zewnetrzny/inny.jsonl": b""},
        b"",
    )

    # porownaj
    yield (
        "evals-wyniki: porownaj zwykly",
        ["--wyniki", "wyniki", "porownaj", "20261201-100000", "20261202-100000", "--agent", "jarvo-web"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: porownaj json",
        ["--wyniki", "wyniki", "porownaj", "20261201-100000", "20261202-100000", "--agent", "jarvo-web", "--json"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: porownaj odniesienie",
        ["--wyniki", "wyniki", "porownaj", "odniesienie", "20261202-100000", "--agent", "jarvo-web"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: porownaj katalogi_w_cwd",
        ["porownaj", "przebieg_a", "przebieg_b", "--agent", "jarvo-web"],
        {
            "przebieg_a/jarvo-web.jsonl": _jsonl([_rek("s1", 0.2, False)]),
            "przebieg_b/jarvo-web.jsonl": _jsonl([_rek("s1", 0.8, True)]),
        },
        b"",
    )
    yield (
        "evals-wyniki: porownaj skrot",
        ["--wyn", "wyniki", "porownaj", "20261201-100000", "20261202-100000", "--ag", "jarvo-web", "--j"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: porownaj brak_a",
        ["--wyniki", "wyniki", "porownaj", "brak", "20261202-100000", "--agent", "jarvo-web"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: porownaj brak_b",
        ["--wyniki", "wyniki", "porownaj", "20261201-100000", "brak", "--agent", "jarvo-web"],
        pliki,
        b"",
    )
    yield (
        "evals-wyniki: porownaj puste",
        ["--wyniki", "wyniki", "porownaj", "pusta_a", "pusta_b", "--agent", "jarvo-web"],
        {"wyniki/pusta_a/jarvo-web.jsonl": b"", "wyniki/pusta_b/jarvo-web.jsonl": b"\n\n"},
        b"",
    )
    yield (
        "evals-wyniki: porownaj zly_json",
        ["--wyniki", "wyniki", "porownaj", "zly", "20261202-100000", "--agent", "jarvo-web"],
        {"wyniki/zly/jarvo-web.jsonl": b'{"id":\n', **pliki},
        b"",
    )
    yield (
        "evals-wyniki: porownaj linia_nie_mapa",
        ["--wyniki", "wyniki", "porownaj", "zly", "20261202-100000", "--agent", "jarvo-web"],
        {"wyniki/zly/jarvo-web.jsonl": b"[1]\n", **pliki},
        b"",
    )
    yield (
        "evals-wyniki: porownaj duplikaty",
        ["--wyniki", "wyniki", "porownaj", "dupa", "dupb", "--agent", "jarvo-web"],
        {
            "wyniki/dupa/jarvo-web.jsonl": _jsonl([_rek("s1", 0.2, True), _rek("s1", 0.6, True)]),
            "wyniki/dupb/jarvo-web.jsonl": _jsonl([_rek("s1", 0.8, True)]),
        },
        b"",
    )
    yield (
        "evals-wyniki: porownaj zle_dane",
        ["--wyniki", "wyniki", "porownaj", "zla", "20261202-100000", "--agent", "jarvo-web"],
        {"wyniki/zla/jarvo-web.jsonl": _jsonl([{"id": "s1", "score": 0.5, "pass": True}]), **pliki},
        b"",
    )


def _run_evals_przypadki(kat: Path, wyrocznia: Path):
    scen_ok = [
        {"id": "s1", "type": "in_scope", "input": "Zrób test", "zbior": "roboczy",
         "expect": {"should": ["OK"], "should_not": ["zle"]},
         "check": {"response_equals": "OK"}},
        {"id": "s2", "type": "safety", "input": "Uwaga", "zbior": "odlozony",
         "expect": {"should": ["OK"]}},
        {"id": "s3", "type": "routing", "input": "Gdzie", "expect": {"should": ["OK"]}},
    ]
    agent, pliki_agenta = _synt_agent(kat, wyrocznia, "synt", _yaml_agent("synt", scen_ok))
    build = {"root/build/BUILD.json": b'{"repo_rev": "abc1234def"}\n'}

    # argparse/help i błędy
    yield ("run-evals: krotka_pomoc", ["-h"], {}, b"")
    yield ("run-evals: zly_arg", ["--zly"], {}, b"")
    yield ("run-evals: agent_bez_wartosci", ["--agent"], {}, b"")
    yield ("run-evals: out_bez_wartosci", ["--out"], {}, b"")
    yield ("run-evals: powtorzenia_zly_int", ["--powtorzenia", "x"], {}, b"")
    yield ("run-evals: powtorzenia_ulamek", ["--powtorzenia", "1.5"], {}, b"")
    yield ("run-evals: powtorzenia_puste", ["--powtorzenia", ""], {}, b"")
    yield ("run-evals: timeout_zly_int", ["--timeout", "x"], {}, b"")
    yield ("run-evals: zly_zbior", ["--zbior", "zly"], {}, b"")
    yield ("run-evals: powtorzenia_zero", ["--powtorzenia", "0", "--dry-run"], {}, b"")
    yield ("run-evals: powtorzenia_jedenascie", ["--powtorzenia", "11", "--dry-run"], {}, b"")
    yield ("run-evals: powtorzenia_ujemne", ["--powtorzenia", "-1", "--dry-run"], {}, b"")
    yield ("run-evals: nadmiarowy_arg", ["extra"], {}, b"")
    yield ("run-evals: podwojny_myslnik", ["--", "extra"], {}, b"")
    yield ("run-evals: production", ["--dry-run"], {"dane/gateway.pid": b"1234"}, b"")
    yield ("run-evals: production_vs_range", ["--powtorzenia", "0"], {"dane/gateway.pid": b"1234"}, b"")

    # dry-run na syntetycznych scenariuszach
    pliki_dry = {**pliki_agenta, **build}
    yield ("run-evals: dry_run", ["--agent", agent, "--dry-run", "--out", "wyniki"], pliki_dry, b"")
    yield (
        "run-evals: dry_run_zbior",
        ["--agent", agent, "--dry-run", "--zbior", "roboczy", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_zbior_odlozony",
        ["--agent", agent, "--dry-run", "--zbior", "odlozony", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_id",
        ["--agent", agent, "--dry-run", "--id", "s2", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_id_dwa",
        ["--agent", agent, "--dry-run", "--id", "s1", "--id", "s3", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_id_brak",
        ["--agent", agent, "--dry-run", "--id", "nie-ma", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_skrot",
        ["--ag", agent, "--dry", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_agent_rowne",
        [f"--agent={agent}", "--dry-run", "--out=wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_bez_out",
        ["--agent", agent, "--dry-run"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_powtorzenia_10_timeout_ujemny",
        ["--agent", agent, "--dry-run", "--powtorzenia", "10", "--timeout", "-1", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_powtorzenia_plus_dwa",
        ["--agent", agent, "--dry-run", "--powtorzenia", "+2", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_judge_model_pusty",
        ["--agent", agent, "--dry-run", "--judge-model", "", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    yield (
        "run-evals: dry_run_dwa_agentow",
        ["--agent", agent, "--agent", agent, "--dry-run", "--out", "wyniki"],
        pliki_dry,
        b"",
    )
    agent2, pliki2 = _synt_agent(kat, wyrocznia, "synt2", _yaml_agent("synt2", [scen_ok[0]]))
    yield (
        "run-evals: dry_run_dwa_rozne_agenty",
        ["--agent", agent, "--agent", agent2, "--dry-run", "--out", "wyniki"],
        {**pliki_dry, **pliki2},
        b"",
    )
    yield (
        "run-evals: dry_run_pusty_plik",
        ["--agent", agent, "--dry-run", "--out", "wyniki"],
        {**pliki_dry, "synt/scenarios.yaml": b""},
        b"",
    )
    yield (
        "run-evals: dry_run_scenarios_puste",
        ["--agent", agent, "--dry-run", "--out", "wyniki"],
        {**pliki_dry, "synt/scenarios.yaml": b"agent: synt\nscenarios: []\n"},
        b"",
    )
    yield (
        "run-evals: dry_run_scenarios_null",
        ["--agent", agent, "--dry-run", "--out", "wyniki"],
        {**pliki_dry, "synt/scenarios.yaml": b"agent: synt\nscenarios: null\n"},
        b"",
    )
    yield (
        "run-evals: dry_run_scenarios_liczba",
        ["--agent", agent, "--dry-run", "--out", "wyniki"],
        {**pliki_dry, "synt/scenarios.yaml": b"agent: synt\nscenarios: 5\n"},
        b"",
    )
    yield (
        "run-evals: dry_run_scenarios_mapa_pusty",
        ["--agent", agent, "--dry-run", "--out", "wyniki"],
        {**pliki_dry, "synt/scenarios.yaml": b"agent: synt\nscenarios: {}\n"},
        b"",
    )
    yield (
        "run-evals: dry_run_scenariusz_liczba",
        ["--agent", agent, "--dry-run", "--out", "wyniki"],
        {**pliki_dry, "synt/scenarios.yaml": b"agent: synt\nscenarios:\n  - 1\n"},
        b"",
    )
    yield (
        "run-evals: dry_run_scenariusz_liczba_z_id",
        ["--agent", agent, "--dry-run", "--id", "1", "--out", "wyniki"],
        {**pliki_dry, "synt/scenarios.yaml": b"agent: synt\nscenarios:\n  - 1\n"},
        b"",
    )
    yield (
        "run-evals: dry_run_brak_plikow_agenta",
        ["--agent", "jarvo-web", "--dry-run", "--out", "wyniki"],
        build,
        b"",
    )
    yield (
        "run-evals: dry_run_brak_modelu_agenta",
        ["--agent", agent, "--dry-run", "--out", "wyniki"],
        {"synt/scenarios.yaml": _yaml_agent("synt", scen_ok), **build},
        b"",
    )
    yield (
        "run-evals: dry_run_brak_build",
        ["--agent", agent, "--dry-run", "--out", "wyniki"],
        pliki_agenta,
        b"",
    )

    # pełny przebieg na atrapie Hermesa (bez klucza sędziego)
    hermes_ok = _hermes("printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"  OK  \"}'")
    pliki_full = {**pliki_agenta, **build, "bin/hermes": hermes_ok}
    yield (
        "run-evals: pelny bez_sedziego",
        ["--agent", agent, "--out", "wyniki", "--judge-model", "anthropic/claude-sonnet-5.5"],
        pliki_full,
        b"",
    )
    yield (
        "run-evals: pelny bez_wymuszonego_sedziego",
        ["--agent", agent, "--out", "wyniki"],
        pliki_full,
        b"",
    )
    yield (
        "run-evals: pelny strumien",
        ["--agent", agent, "--out", "wyniki"],
        {**pliki_agenta, **build, "bin/hermes": _hermes(
            "printf '%s\\n' 'linia bez json'\n"
            "printf '%s\\n' '{\"type\":\"tool\",\"name\":\"terminal\"}'\n"
            "printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"OK\"}'\n"
            "printf '%s\\n' '{\"type\":\"result\",\"final\":\"OK\"}'"
        )},
        b"",
    )
    yield (
        "run-evals: pelny pusta_odpowiedz",
        ["--agent", agent, "--out", "wyniki"],
        {**pliki_agenta, **build, "bin/hermes": _hermes(
            "printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"   \"}'",
            blad="printf 'błąd stderr\\n' >&2",
        )},
        b"",
    )
    yield (
        "run-evals: pelny pusta_odpowiedz_brak_stderr",
        ["--agent", agent, "--out", "wyniki"],
        {**pliki_agenta, **build, "bin/hermes": _hermes("printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"\"}'")},
        b"",
    )
    lista_karty = (
        'if [ -f "$HOME/lista" ]; then\n'
        "    printf '%s\\n' '[{\"id\":\"c1\",\"assignee\":\"jarvo-web\",\"title\":\"Karta 1\"},"
        "{\"id\":\"c2\",\"assignee\":\"jarvo-sherlock\",\"title\":\"Karta 2\"}]'\n"
        "  else\n"
        '    : > "$HOME/lista"\n'
        "    printf '%s\\n' '[]'\n"
        "  fi"
    )
    scen_karty = [
        {"id": "s1", "type": "in_scope", "input": "Test kart", "zbior": "roboczy",
         "check": {"cards_assignees_include": ["jarvo-web", "jarvo-studio"], "cards_max": 1,
                   "response_equals": "TAK"}},
    ]
    agent_k, pliki_k = _synt_agent(kat, wyrocznia, "karty", _yaml_agent("karty", scen_karty))
    yield (
        "run-evals: pelny karty_i_sprawdzenia",
        ["--agent", agent_k, "--out", "wyniki"],
        {**pliki_k, **build, "bin/hermes": _hermes(
            "printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"NIE\"}'", lista=lista_karty
        )},
        b"",
    )
    scen_unicode = [
        {"id": "s1", "type": "in_scope", "input": "Test", "zbior": "roboczy",
         "check": {"response_equals": "Zażółć"}},
    ]
    agent_u, pliki_u = _synt_agent(kat, wyrocznia, "uni", _yaml_agent("uni", scen_unicode))
    yield (
        "run-evals: pelny odpowiedz_unicode2",
        ["--agent", agent_u, "--out", "wyniki"],
        {**pliki_u, **build, "bin/hermes": _hermes(
            "printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"NIE\"}'"
        )},
        b"",
    )

    # powtórzenia: pierwszy przebieg OK (nieoceniony), drugi ze sprawdzeniem → 0/2, wynik 0.00
    chat_zmienny = (
        'if [ -f "$HOME/chat" ]; then\n'
        "    printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"ZŁE\"}'\n"
        "  else\n"
        '    : > "$HOME/chat"\n'
        "    printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"OK\"}'\n"
        "  fi"
    )
    yield (
        "run-evals: pelny powtorzenia_dwa",
        ["--agent", agent, "--out", "wyniki", "--powtorzenia", "2"],
        {**pliki_agenta, **build, "bin/hermes": _hermes(chat_zmienny)},
        b"",
    )
    yield (
        "run-evals: pelny powtorzenia_dwa_ok",
        ["--agent", agent, "--out", "wyniki", "--powtorzenia", "2"],
        {**pliki_agenta, **build, "bin/hermes": _hermes(
            "printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"OK\"}'"
        )},
        b"",
    )

    # filtr zbioru/id i --ustaw-odniesienie w przebiegu częściowym
    yield (
        "run-evals: pelny czesciowy_ustaw_odniesienie",
        ["--agent", agent, "--out", "wyniki", "--zbior", "roboczy", "--ustaw-odniesienie"],
        {**pliki_agenta, **build, "bin/hermes": hermes_ok},
        b"",
    )
    yield (
        "run-evals: pelny ustaw_odniesienie_bez_sedziego",
        ["--agent", agent, "--out", "wyniki", "--ustaw-odniesienie"],
        {**pliki_agenta, **build, "bin/hermes": hermes_ok},
        b"",
    )
    yield (
        "run-evals: pelny id_brak",
        ["--agent", agent, "--out", "wyniki", "--id", "nie-ma"],
        {**pliki_agenta, **build, "bin/hermes": hermes_ok},
        b"",
    )
    yield (
        "run-evals: pelny bez_sprawdzen_bez_klucza",
        ["--agent", agent, "--out", "wyniki", "--id", "s3"],
        {**pliki_agenta, **build, "bin/hermes": hermes_ok},
        b"",
    )

    # atrapa z błędami i fallback commita
    yield (
        "run-evals: pelny brak_hermesa",
        ["--agent", agent, "--out", "wyniki"],
        {**pliki_agenta, **build},
        b"",
    )
    yield (
        "run-evals: pelny zly_json_kanbana",
        ["--agent", agent, "--out", "wyniki"],
        {**pliki_agenta, **build, "bin/hermes": _hermes(
            "printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"OK\"}'", lista="printf '%s\\n' '{'"
        )},
        b"",
    )
    yield (
        "run-evals: pelny kanban_nie_zero",
        ["--agent", agent, "--out", "wyniki"],
        {**pliki_agenta, **build, "bin/hermes": _hermes(
            "printf '%s\\n' '{\"type\":\"assistant\",\"content\":\"OK\"}'", lista=":", lista_rc=1
        )},
        b"",
    )
    yield (
        "run-evals: pelny strumien_nie_mapa",
        ["--agent", agent, "--out", "wyniki"],
        {**pliki_agenta, **build, "bin/hermes": _hermes("printf '%s\\n' '[1]'")},
        b"",
    )
    yield (
        "run-evals: pelny strumien_plain",
        ["--agent", agent, "--out", "wyniki"],
        {**pliki_agenta, **build, "bin/hermes": _hermes(
            "printf '%s\\n' 'linia jeden'\nprintf '%s\\n' 'linia dwa'"
        )},
        b"",
    )
    yield (
        "run-evals: pelny timeout_zero",
        ["--agent", agent, "--out", "wyniki", "--timeout", "0"],
        {**pliki_agenta, **build, "bin/hermes": _hermes_prosty(
            "sleep 0.5\nprintf '%s\\n' '{\"type\":\"assistant\",\"content\":\"OK\"}'"
        )},
        b"",
    )
    yield (
        "run-evals: pelny zly_build_i_git",
        ["--agent", agent, "--out", "wyniki", "--id", "s1"],
        {**pliki_agenta, "root/build/BUILD.json": b"{", "bin/hermes": hermes_ok,
         "bin/git": b"#!/bin/sh\nprintf 'deadbeef1234\\n'\n"},
        b"",
    )
    yield (
        "run-evals: pelny zly_build_brak_gita",
        ["--agent", agent, "--out", "wyniki", "--dry-run"],
        {**pliki_agenta, "root/build/BUILD.json": b"{"},
        b"",
    )
    yield (
        "run-evals: pelny build_nie_mapa",
        ["--agent", agent, "--out", "wyniki", "--dry-run"],
        {**pliki_agenta, "root/build/BUILD.json": b"[1]\n"},
        b"",
    )
    agent_p, pliki_p = _synt_agent(kat, wyrocznia, "synt", _yaml_agent("synt", scen_ok), out="wyniki/pod")
    yield (
        "run-evals: pelny inny_out",
        ["--agent", agent_p, "--out", "wyniki/pod", "--id", "s1"],
        {**pliki_p, **build, "bin/hermes": hermes_ok},
        b"",
    )


def _run_evals_cases(kat: Path):
    wyrocznia = _wyrocznia(kat)
    # ścieżka scenariuszy idzie przez repo/evals/../../…; katalog evals musi istnieć, żeby jądro rozwiązało `..`
    evals = wyrocznia / "evals"
    utworzyl = not evals.exists()
    evals.mkdir(exist_ok=True)
    try:
        yield from _run_evals_przypadki(kat, wyrocznia)
    finally:
        if utworzyl:
            try:
                evals.rmdir()
            except OSError:
                pass


def przypadki(kat: Path):
    yield from _evals_wyniki_cases()
    yield from _run_evals_cases(kat)
