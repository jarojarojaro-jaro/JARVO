"""Przypadki porównania skryptów tekstowych: prosty, lekcje, swiezosc, raport_strona.

Każdy przypadek to (nazwa, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin).
Bez zewnętrznych usług: tylko pliki lokalne i ścieżki względne.
"""

from __future__ import annotations

import json


def _json_bytes(wartosc) -> bytes:
    return (json.dumps(wartosc, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


URZEDOWE = (
    "W związku z powyższym dokonano weryfikacji wdrożenia, które zostało zrealizowane w ramach misji M-12, "
    "w celu zapewnienia poprawności działania formularza kontaktowego na stronie."
)


# ---------------------------------------------------------------- prosty.py

def _prosty_cases():
    yield ("prosty: help", ["--help"], {}, b"")
    yield ("prosty: krotka_pomoc", ["-h"], {}, b"")
    yield ("prosty: urzedowe", ["--tekst", URZEDOWE], {}, b"")
    yield ("prosty: proste", ["--tekst", "Sprawdziłem wdrożenie z misji M-12. Formularz kontaktowy działa."], {}, b"")
    yield ("prosty: dlugie_zdanie_ok", ["--tekst", " ".join(["słowo"] * 40) + "."], {}, b"")
    yield (
        "prosty: dlugi_akapit",
        ["--tekst", " ".join(f"Zdanie numer {i}." for i in range(7))],
        {},
        b"",
    )
    yield (
        "prosty: skroty_kod_tabela",
        [
            "--tekst",
            "Strona ma np. 3 sekcje, tj. ofertę. Skill `w celu-test` zostaje.\n\n"
            "| w celu | x |\n\n```\nw celu\n```",
        ],
        {},
        b"",
    )
    yield (
        "prosty: lista_punktow",
        ["--tekst", "\n".join(f"- punkt {i}. Krótki." for i in range(8))],
        {},
        b"",
    )
    yield (
        "prosty: celem_i_badz",
        ["--tekst", "Celem misji jest strona. Bądź spokojny, działa."],
        {},
        b"",
    )
    yield ("prosty: plik", ["plik.md"], {"plik.md": URZEDOWE.encode("utf-8")}, b"")
    yield (
        "prosty: dwa_pliki",
        ["a.md", "b.md"],
        {
            "a.md": "Pierwsze zdanie.".encode("utf-8"),
            "b.md": "Drugie zdanie.".encode("utf-8"),
        },
        b"",
    )
    yield ("prosty: stdin", [], {}, "Działa.".encode("utf-8"))
    yield ("prosty: kreska_stdin", ["-"], {}, "Działa.".encode("utf-8"))
    yield ("prosty: puste_stdin", [], {}, b"")
    yield ("prosty: zly_arg", ["--zle"], {}, b"")
    yield ("prosty: brak_wartosci", ["--tekst"], {}, b"")
    yield ("prosty: nadmiarowy_arg", ["plik.md", "--tekst", "x", "inny"], {}, b"")
    yield ("prosty: brak_pliku", ["brak.md"], {}, b"")


# --------------------------------------------------------------- lekcje.py

KSIEGA_LEKCJI = """# Księga lekcji floty

- [jarvo-web] Dołącz zrzut mobile 390 px do każdej karty strony · potwierdzenia: 3 · karty: t_1, t_2, t_3 · od: 2026-10-01 · ostatnio: 9999-12-31
- [jarvo-web] Sprawdź kontrast przycisków · potwierdzenia: 3 · karty: t_4, t_4, t_4 · od: 2026-10-01 · ostatnio: 9999-12-31
- [jarvo-ads] Nie podawaj budżetu bez zgody · potwierdzenia: 1 · karty: t_5 · od: 2026-10-11 · ostatnio: 9999-12-31 · waga: pieniądze
- [jarvo-sherlock] Stara obserwacja · potwierdzenia: 2 · karty: t_6, t_7 · od: 2000-01-01 · ostatnio: 2000-02-01
- [jarvo-studio] Paleta z marki klienta · potwierdzenia: 4 · karty: t_8 · od: 2026-06-01 · wdrożone: 2026-10-05 a1b2c3d
- [jarvo-wideo] Napisy w strefie bezpiecznej · potwierdzenia: 3 · karty: t_9 · od: 2026-06-01 · wdrożone: 2026-10-05 b2c3d4e · powroty: t_11
- [jarvo-mobile] Bez pomiaru · potwierdzenia: 3 · karty: t_10 · od: 2026-06-01 · wdrożone: 2026-10-12 c3d4e5f
- [ zepsuty wpis
"""


def _historia_lekcji() -> bytes:
    wpisy = [
        ("jarvo-studio", "2026-10-01T10:00", 0.70, False),
        ("jarvo-studio", "2026-10-03T10:00", 0.20, True),
        ("jarvo-studio", "2026-10-06T10:00", 0.80, False),
        ("jarvo-wideo", "2026-10-01T10:00", 0.80, False),
        ("jarvo-wideo", "2026-10-07T10:00", 0.70, False),
    ]
    linie = [
        json.dumps(
            {
                "agent": agent,
                "data": data,
                "czesciowy": czesciowy,
                "podsumowanie": {"razem": {"score": score}},
            },
            ensure_ascii=False,
        )
        for agent, data, score, czesciowy in wpisy
    ]
    return ("\n".join(linie) + "\nzle\n").encode("utf-8")


def _lekcje_cases():
    pliki = {
        "lekcje.md": KSIEGA_LEKCJI.encode("utf-8"),
        "historia.jsonl": _historia_lekcji(),
    }
    yield ("lekcje: help", ["--help"], {}, b"")
    yield ("lekcje: krotka_pomoc", ["-h"], {}, b"")
    yield (
        "lekcje: plik_i_evals",
        ["--plik", "lekcje.md", "--evals", "historia.jsonl"],
        pliki,
        b"",
    )
    yield (
        "lekcje: plik_i_evals_json",
        ["--plik", "lekcje.md", "--evals", "historia.jsonl", "--json"],
        pliki,
        b"",
    )
    yield (
        "lekcje: rowne_opcje",
        ["--plik=lekcje.md", "--evals=historia.jsonl", "--json"],
        pliki,
        b"",
    )
    yield (
        "lekcje: brak_ksiegi",
        ["--plik", "brak.md", "--evals", "brak.jsonl"],
        {},
        b"",
    )
    yield (
        "lekcje: bez_evals",
        ["--plik", "lekcje.md"],
        {"lekcje.md": KSIEGA_LEKCJI.encode("utf-8")},
        b"",
    )
    yield ("lekcje: zly_arg", ["--zle"], {}, b"")
    yield ("lekcje: brak_wartosci", ["--plik"], {}, b"")
    yield ("lekcje: zly_json_opcji", ["--json=x"], {}, b"")
    yield ("lekcje: zle_h", ["-h=x"], {}, b"")
    yield ("lekcje: nieznane_dwa", ["--plik", "x", "dodatek"], {}, b"")


# ------------------------------------------------------------- swiezosc.py

def _skill_bytes(agent: str, name: str, reviewed: str, *, jarvo: bool = True, crlf: bool = False) -> bytes:
    if jarvo:
        meta = f"  jarvo:\n    agent: {agent}\n    reviewed: \"{reviewed}\"\n"
    else:
        meta = f"  hermes:\n    reviewed: \"{reviewed}\"\n"
    tekst = f"---\nname: {name}\nmetadata:\n{meta}---\n\n# {name}\n"
    if crlf:
        tekst = tekst.replace("\n", "\r\n")
    return tekst.encode("utf-8")


def _swiezosc_files() -> dict[str, bytes]:
    return {
        "build/profiles/jarvo-web/skills/kat/audyt/SKILL.md": _skill_bytes("jarvo-web", "audyt", "2026-01-10"),
        "build/profiles/jarvo-web/skills/kat/swiezy/SKILL.md": _skill_bytes("jarvo-web", "swiezy", "2026-09-01"),
        "build/profiles/jarvo-wideo/skills/kat/obcy/SKILL.md": _skill_bytes(
            "jarvo-wideo", "obcy", "2025-01-01", jarvo=False
        ),
        "build/profiles/jarvo-web/skills/kat/gleboki/SKILL.md": _skill_bytes(
            "jarvo-web", "gleboki", "2025-12-29", crlf=True
        ),
        "build/profiles/jarvo-web/skills/bez/SKILL.md": b"---\nname: x\nmetadata:\n  jarvo:\n    agent: x\n---\n",
        "build/profiles/jarvo-web/skills/kat/nie-json.md": b"x\n",
        "skarbiec/pojecia/cennik.md": (
            "---\nstatus: aktualna\nwazne_do: 2026-09-30\n---\n# Cennik\n"
        ).encode("utf-8"),
        "skarbiec/pojecia/rynek.md": "---\nstatus: do-sprawdzenia\n---\n# Rynek\n".encode("utf-8"),
        "skarbiec/pojecia/ok.md": (
            "---\nstatus: aktualna\nwazne_do: 2027-01-01\n---\n# Ok\n"
        ).encode("utf-8"),
        "skarbiec/.ukryta/tajne.md": "---\nstatus: do-sprawdzenia\n---\n".encode("utf-8"),
        "skarbiec/pojecia/opis.txt": b"nie notatka\n",
    }


def _swiezosc_cases():
    pliki = _swiezosc_files()
    yield ("swiezosc: help", ["--help"], {}, b"")
    yield ("swiezosc: krotka_pomoc", ["-h"], {}, b"")
    yield (
        "swiezosc: przeglad",
        ["--build", "build", "--skarbiec", "skarbiec", "--dzis", "2026-10-02"],
        pliki,
        b"",
    )
    yield (
        "swiezosc: cisza",
        ["--build", "build", "--skarbiec", "skarbiec", "--dzis", "2026-03-01"],
        pliki,
        b"",
    )
    yield (
        "swiezosc: brak_skarbca",
        ["--build", "build", "--skarbiec", "brak", "--dzis", "2026-10-02"],
        pliki,
        b"",
    )
    yield (
        "swiezosc: brak_buildu",
        ["--build", "brak", "--skarbiec", "skarbiec", "--dzis", "2026-10-02"],
        pliki,
        b"",
    )
    yield (
        "swiezosc: rowne_opcje",
        ["--build=build", "--skarbiec=skarbiec", "--dzis=2026-10-02"],
        pliki,
        b"",
    )
    yield ("swiezosc: zly_arg", ["--zle"], {}, b"")
    yield ("swiezosc: brak_wartosci", ["--build"], {}, b"")
    yield (
        "swiezosc: zla_data",
        ["--build", "build", "--skarbiec", "skarbiec", "--dzis", "zly"],
        pliki,
        b"",
    )


# -------------------------------------------------------- raport_strona.py

DANE_STRONY = {
    "finished": [{"id": "t_1", "title": "Strona <b>Nova</b>", "assignee": "jarvo-web"}],
    "blocked": [{"id": "t_2", "title": "Kampania", "assignee": "jarvo-studio", "reason": None}],
    "in_flight": [],
    "quality": {"jarvo-web": {"done": 4, "first_pass": 3, "changes_requested": 1}},
    "liczby": {
        "za_1_razem": {"przyjete": 3, "zrobione": 4, "procent": 75},
        "eskalacje": {"needs_input": 1, "capability": 0},
        "awarie": {"crashed": 1},
        "cisza": {"bez_sygnalu": ["t_9"], "blokady_bez_powodu": []},
        "tokeny": {
            "jarvo-web": {"sesje": 3, "wejscie": 1_200_000, "wyjscie": 30_000},
            "jarvo": {"sesje": 9, "wejscie": 400_000, "wyjscie": 8_000},
        },
    },
    "prosty_polski": {"wiadomosci": 20, "w_normie": 18, "najczestsze": ["za długie zdanie ×2"]},
}


def _raport_strona_cases():
    pliki = {"dane.json": _json_bytes(DANE_STRONY)}
    yield ("raport_strona: help", ["--help"], {}, b"")
    yield ("raport_strona: krotka_pomoc", ["-h"], {}, b"")
    yield ("raport_strona: brak_fixture", [], {}, b"")
    yield ("raport_strona: brak_wartosci", ["--fixture"], {}, b"")
    yield (
        "raport_strona: strona_do_pliku",
        ["--fixture", "dane.json", "--out", "strona.html"],
        pliki,
        b"",
    )
    yield (
        "raport_strona: rowne_opcje",
        ["--fixture=dane.json", "--out=strona.html"],
        pliki,
        b"",
    )
    yield (
        "raport_strona: puste_dane",
        ["--fixture", "puste.json", "--out", "strona.html"],
        {"puste.json": b"{}\n"},
        b"",
    )
    yield (
        "raport_strona: nadpisz_plik",
        ["--fixture", "dane.json", "--out", "strona.html"],
        {**pliki, "strona.html": b"stara tresc\n"},
        b"",
    )
    yield (
        "raport_strona: brak_katalogu",
        ["--fixture", "dane.json", "--out", "brak/strona.html"],
        pliki,
        b"",
    )
    yield (
        "raport_strona: brak_pliku",
        ["--fixture", "brak.json", "--out", "strona.html"],
        {},
        b"",
    )
    yield (
        "raport_strona: zly_json",
        ["--fixture", "zly.json", "--out", "strona.html"],
        {"zly.json": b"{"},
        b"",
    )
    yield (
        "raport_strona: nieznana_opcja",
        ["--fixture", "dane.json", "--zle"],
        pliki,
        b"",
    )
    yield ("raport_strona: zle_h", ["-h=x"], {}, b"")


def przypadki():
    yield from _prosty_cases()
    yield from _lekcje_cases()
    yield from _swiezosc_cases()
    yield from _raport_strona_cases()
