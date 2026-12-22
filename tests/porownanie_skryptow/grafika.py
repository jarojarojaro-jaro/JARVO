"""Przypadki porownania skryptow graficznych: iso, melt, graf_kodu.

Kazdy przypadek to (etykieta, argv bez nazwy skryptu, pliki w biezacym katalogu, stdin).
Bez zewnetrznych uslug i sieci; wszystkie sciezki sa wzgledne w biezacym katalogu.
"""

from __future__ import annotations

import json


def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False).encode("utf-8")


# ---------------------------------------------------------------- iso.py

FIG_DOBRA = """/* Fig 1 — ekspres */
FIGS.push({
  id: 'ekspres',
  name: 'Ekspres do kawy',
  aria: 'Ekspres do kawy',
  demo() {},
  mount(stage, api) {
    const x = 1;
    return { demo() {} };
  },
});
""".encode("utf-8")

FIG_DRUGA = """FIGS.push({ id: 'tower', name: 'Office tower', aria: 'Wieża', demo() {}, mount(stage, api) {} });
""".encode("utf-8")

FIG_OSTRZEZENIA = """FIGS.push({ id: 'bez', name: 'Bez aria', mount(stage, api) {} });
""".encode("utf-8")

FIG_ZLA = """FIGS.push({ id: 'x', name: 'X', aria: 'a',
  mount(stage, api) {
    // komentarz z #ff0000 i https://example.com nie jest błędem
    stage.innerHTML = `<rect fill="#ff7a1a"/><image href="https://cdn.example.com/a.png"/>`;
    fetch('/dane.json'); setTimeout(() => {}, 10); const r = Math.random();
    return { demo() {} };
  } });
""".encode("utf-8")

FIG_CAFE = """FIGS.push({id:'cafe', aria:'', demo(){}, mount(s){ s.querySelector('#cafe-glass'); }});
""".encode("utf-8")

FIG_SKRYPT = """FIGS.push({ id: 'z', x: '</script>' });
""".encode("utf-8")

FIG_BRAK = b"const a = 1;\n"

FIG_UNICODE = """FIGS.push({ id:\u00a0'u', name: 'U', aria: 'a', demo() {},
  mount(stage, api) {
    ⚠️eval(1); m²fetch('/x'); 3½setTimeout(() => {}, 1); e\u0301localStorage.setItem('a', 'b');
  } });
""".encode("utf-8")

FIG_ZLY_KOLOR = """FIGS.push({ id: 'a', name: 'A', aria: 'a', demo() {}, mount(s) { s.style.fill = 'rgb(1,2,3)'; } });
""".encode("utf-8")

PAGE_MIN = """<!doctype html>
<!-- FIGURES: komentarz z <script> nie jest kodem figur -->
<script>
FIGS.push({ id: 'ekspres', name: 'Ekspres do kawy', aria: 'a', demo() {}, mount() {} });
</script>
<script>
FIGS.push({ id: 'tower', name: 'Office tower', aria: 'b', demo() {}, mount() {} });
</script>
<!-- CORE: -->
""".encode("utf-8")

PAGE_BEZ_MARKERA = b"<html></html>\n"

FLEET_YAML = """agents:
  - name: jarvo
    kind: orchestrator
    title: "Jarvo: szef floty"
    hq_short: Jarvo
  - name: jarvo-sherlock
    kind: specialist
    title: "Researcher-detektyw"
    hq_short: Sherlock
  - name: jarvo-web
    kind: specialist
    title: "Web Senior Dev"
    hq_short: Web
  - name: jarvo-studio
    kind: specialist
    title: "Marketing i kreacja"
    hq_short: Studio
""".encode("utf-8")

FLEET_JSON_LIST = [
    {"name": "jarvo", "kind": "orchestrator", "title": "Jarvo: szef floty", "short": "Jarvo"},
    {"name": "jarvo-sherlock", "kind": "specialist", "title": "Bardzo długi tytuł agenta floty Jarvo", "short": "Sherlock"},
    {"name": "jarvo-web", "kind": "specialist", "title": "Web Senior Dev", "short": "Web"},
    {"name": "jarvo-studio", "kind": "specialist", "title": "Marketing i kreacja", "short": "Studio"},
]

FIXTURE_PRZEGLADARKA = {
    "bledy": ["blad JS 1"],
    "figury": [
        {
            "id": "ekspres",
            "bledy": ["e1"],
            "start": {"elementow": 4},
            "po_demo": {
                "poza": ["tekst", "żółć"],
                "najmniejszy_tekst_px": 7,
                "swieci": 0,
                "elementow": 12,
                "odczyt": "120",
            },
        }
    ],
}


def _fake_node(odpowiedz: str = '{"bledy": []}') -> bytes:
    kod = f"""#!/bin/sh
katalog=$(pwd)
i=0
while [ -e "$katalog/zadanie-$i.json" ]; do i=$((i+1)); done
while IFS= read -r linia || [ -n "$linia" ]; do
  printf '%s\\n' "$linia"
done < "$2" > "$katalog/zadanie-$i.json"
printf '%s\\n' '{odpowiedz}'
"""
    return kod.encode("utf-8")


def _fake_node_blad() -> bytes:
    kod = """#!/bin/sh
katalog=$(pwd)
i=0
while [ -e "$katalog/zadanie-$i.json" ]; do i=$((i+1)); done
while IFS= read -r linia || [ -n "$linia" ]; do
  printf '%s\\n' "$linia"
done < "$2" > "$katalog/zadanie-$i.json"
i=0
while [ $i -lt 900 ]; do
  printf 'x'
  i=$((i+1))
done
printf 'koniec\\n' >&2
exit 3
"""
    return kod.encode("utf-8")


def _fake_node_dlugi_blad() -> bytes:
    kod = """#!/bin/sh
i=0
while [ $i -lt 900 ]; do
  printf 'x' >&2
  i=$((i+1))
done
printf 'koniec\\n' >&2
exit 3
"""
    return kod.encode("utf-8")


def _iso_figury(extra: dict[str, bytes] | None = None) -> dict[str, bytes]:
    pliki = {"figs/a.js": FIG_DOBRA}
    if extra:
        pliki.update(extra)
    return pliki


def _iso_cases():
    # pomoc i bledy parsera
    yield ("iso: help", ["--help"], {}, b"")
    yield ("iso: krotka_pomoc", ["-h"], {}, b"")
    yield ("iso: brak_polecenia", [], {}, b"")
    yield ("iso: zle_polecenie", ["nie-ma"], {}, b"")
    for pod in ("zbuduj", "flota", "sprawdz", "figury", "png", "wideo"):
        yield (f"iso: {pod}_help", [pod, "--help"], {}, b"")
    yield ("iso: zbuduj_brak_argumentow", ["zbuduj"], {}, b"")
    yield ("iso: zbuduj_brak_wyjscia", ["zbuduj", "figs/a.js"], {"figs/a.js": FIG_DOBRA}, b"")
    yield ("iso: zbuduj_nieznana_opcja", ["zbuduj", "figs/a.js", "-o", "out/x.html", "--zle"], {"figs/a.js": FIG_DOBRA}, b"")
    yield ("iso: zbuduj_akcent_brak_wartosci", ["zbuduj", "figs/a.js", "-o", "out/x.html", "--akcent"], {"figs/a.js": FIG_DOBRA}, b"")
    yield (
        "iso: zbuduj_akcent_drugi_brak_wartosci",
        ["zbuduj", "figs/a.js", "-o", "out/x.html", "--akcent", "#E4572E", "--akcent"],
        {"figs/a.js": FIG_DOBRA},
        b"",
    )
    yield ("iso: zbuduj_akcent_skrot", ["zbuduj", "figs/a.js", "-o", "out/x.html", "--kroj", "systemowy", "--ak", "#1E3A8A"], {"figs/a.js": FIG_DOBRA}, b"")

    # budowa strony (test_zbuduj_*)
    yield ("iso: zbuduj_prosty", ["zbuduj", "figs/a.js", "-o", "out/x.html", "--kroj", "systemowy", "--bez-stopki"], {"figs/a.js": FIG_DOBRA}, b"")
    yield ("iso: zbuduj_osadz", ["zbuduj", "figs/a.js", "-o", "out/x.html"], {"figs/a.js": FIG_DOBRA}, b"")
    yield (
        "iso: zbuduj_kadr_demo_tytul",
        [
            "zbuduj", "figs/a.js", "-o", "out/x.html", "--kadr", "--podpis", "--demo",
            "--motyw", "jasny", "--paleta", "city", "--tytul", 'Figury <Jarva> & "cytat"',
            "--akcent", "Marka=#1E3A8A", "--kroj", "systemowy",
        ],
        {"figs/a.js": FIG_DOBRA},
        b"",
    )
    yield (
        "iso: zbuduj_wiele_figur_akcentow",
        [
            "zbuduj", "figs/a.js", "figs/b.js", "-o", "out/x.html", "--kroj", "systemowy",
            "--akcent", "#E4572E", "--akcent", "Pomarańcz=#ff7a1a,#ffb070",
        ],
        {"figs/a.js": FIG_DOBRA, "figs/b.js": FIG_DRUGA},
        b"",
    )
    for nazwa, spec in (
        ("czerwony", "czerwony"),
        ("krotki", "#12"),
        ("trzy_kolory", "A=#ff0000,#00ff00,#0000ff"),
        ("zla_nazwa", "<b>=#ff0000"),
    ):
        yield (
            f"iso: zbuduj_akcent_zly_{nazwa}",
            ["zbuduj", "figs/a.js", "-o", "out/x.html", "--kroj", "systemowy", "--akcent", spec],
            {"figs/a.js": FIG_DOBRA},
            b"",
        )
    yield ("iso: zbuduj_ostrzezenia", ["zbuduj", "figs/w.js", "-o", "out/w.html", "--kroj", "systemowy"], {"figs/w.js": FIG_OSTRZEZENIA}, b"")
    yield ("iso: zbuduj_unicode_punkt16", ["zbuduj", "figs/u.js", "-o", "out/u.html", "--kroj", "systemowy"], {"figs/u.js": FIG_UNICODE}, b"")
    yield ("iso: zbuduj_bledy_kolor", ["zbuduj", "figs/z.js", "-o", "out/z.html", "--kroj", "systemowy"], {"figs/z.js": FIG_ZLY_KOLOR}, b"")
    yield ("iso: zbuduj_duplikat_id", ["zbuduj", "figs/a.js", "figs/a2.js", "-o", "out/x.html", "--kroj", "systemowy"], {"figs/a.js": FIG_DOBRA, "figs/a2.js": FIG_DOBRA}, b"")
    yield ("iso: zbuduj_brak_pliku", ["zbuduj", "brak.js", "-o", "out/x.html"], {}, b"")
    yield ("iso: zbuduj_skrypt_w_napisie", ["zbuduj", "figs/s.js", "-o", "out/s.html", "--kroj", "systemowy"], {"figs/s.js": FIG_SKRYPT}, b"")

    # kontrola figur (test_kontrola_figur, test_zbuduj_odrzuca_bledy_i_podwojne_id)
    yield ("iso: sprawdz_dobra", ["sprawdz", "figs/a.js"], {"figs/a.js": FIG_DOBRA}, b"")
    yield ("iso: sprawdz_dobra_json", ["sprawdz", "figs/a.js", "--json"], {"figs/a.js": FIG_DOBRA}, b"")
    yield ("iso: sprawdz_ostrzezenia", ["sprawdz", "figs/w.js"], {"figs/w.js": FIG_OSTRZEZENIA}, b"")
    yield ("iso: sprawdz_ostrzezenia_json", ["sprawdz", "figs/w.js", "--json"], {"figs/w.js": FIG_OSTRZEZENIA}, b"")
    yield ("iso: sprawdz_zla", ["sprawdz", "figs/z.js"], {"figs/z.js": FIG_ZLA}, b"")
    yield ("iso: sprawdz_zla_json", ["sprawdz", "figs/z.js", "--json"], {"figs/z.js": FIG_ZLA}, b"")
    yield ("iso: sprawdz_brak_figury", ["sprawdz", "figs/brak.js"], {"figs/brak.js": FIG_BRAK}, b"")
    yield ("iso: sprawdz_brak_figury_json", ["sprawdz", "figs/brak.js", "--json"], {"figs/brak.js": FIG_BRAK}, b"")
    yield ("iso: sprawdz_cafe", ["sprawdz", "figs/cafe.js", "--json"], {"figs/cafe.js": FIG_CAFE}, b"")
    yield ("iso: sprawdz_skrypt", ["sprawdz", "figs/s.js", "--json"], {"figs/s.js": FIG_SKRYPT}, b"")

    # strona zbudowana i figury (test_figury_ze_zbudowanej_strony)
    yield ("iso: sprawdz_strona", ["sprawdz", "page.html"], {"page.html": PAGE_MIN}, b"")
    yield ("iso: sprawdz_strona_json", ["sprawdz", "page.html", "--json"], {"page.html": PAGE_MIN}, b"")
    yield ("iso: sprawdz_strona_htm", ["sprawdz", "page.HTM"], {"page.HTM": PAGE_MIN}, b"")
    yield ("iso: sprawdz_strona_bez_markera", ["sprawdz", "page.html"], {"page.html": PAGE_BEZ_MARKERA}, b"")
    yield ("iso: figury_strona", ["figury", "page.html"], {"page.html": PAGE_MIN}, b"")
    yield ("iso: sprawdz_przegladarka_na_js", ["sprawdz", "figs/a.js", "--przegladarka"], {"figs/a.js": FIG_DOBRA}, b"")
    pliki_prz = {"page.html": PAGE_MIN, "bin/node": _fake_node(json.dumps(FIXTURE_PRZEGLADARKA, ensure_ascii=False))}
    yield ("iso: sprawdz_przegladarka", ["sprawdz", "page.html", "--przegladarka"], pliki_prz, b"")
    yield ("iso: sprawdz_przegladarka_json", ["sprawdz", "page.html", "--przegladarka", "--json", "--czas", "2.5"], pliki_prz, b"")

    # png (test_png_i_film_polecenia)
    page = {"page.html": PAGE_MIN}
    yield ("iso: png_prosty", ["png", "page.html", "-o", "out/fig.png"], {**page, "bin/node": _fake_node()}, b"")
    yield (
        "iso: png_figury_wiele",
        ["png", "page.html", "-o", "out/fig.png", "--figura", "a", "--figura", "b"],
        {**page, "bin/node": _fake_node()},
        b"",
    )
    yield ("iso: png_wszystkie", ["png", "page.html", "-o", "out/fig.png", "--wszystkie"], {**page, "bin/node": _fake_node()}, b"")
    yield (
        "iso: png_opcje",
        [
            "png", "page.html", "-o", "out/fig.png", "--figura", "żółć x",
            "--przezroczyste", "--podpis", "--motyw", "jasny", "--akcent", "cyan",
            "--czas", "1.5", "--skala", "2", "--rozmiar", "1080x1350",
        ],
        {**page, "bin/node": _fake_node()},
        b"",
    )
    yield ("iso: png_zly_rozmiar", ["png", "page.html", "-o", "out/fig.png", "--rozmiar", "zly"], page, b"")
    yield ("iso: png_brak_strony", ["png", "brak.html", "-o", "out/fig.png"], {}, b"")
    yield ("iso: png_bledy_node", ["png", "page.html", "-o", "out/fig.png"], {**page, "bin/node": _fake_node('{"bledy": ["cos"]}')}, b"")
    yield ("iso: png_blad_node", ["png", "page.html", "-o", "out/fig.png"], {**page, "bin/node": _fake_node_blad()}, b"")
    yield ("iso: png_dlugi_blad_node", ["png", "page.html", "-o", "out/fig.png"], {**page, "bin/node": _fake_node_dlugi_blad()}, b"")
    yield ("iso: png_brak_node", ["png", "page.html", "-o", "out/fig.png"], page, b"")
    yield (
        "iso: png_konflikt_figura_wszystkie",
        ["png", "page.html", "-o", "out/fig.png", "--figura", "a", "--wszystkie"],
        page,
        b"",
    )

    # flota (test_flota_z_rejestru_floty, test_cli_flota)
    yield ("iso: flota_yaml_js", ["flota", "-o", "f.js", "--fleet", "fleet.yaml"], {"fleet.yaml": FLEET_YAML}, b"")
    yield ("iso: flota_yaml_przyklad", ["flota", "-o", "f.js", "--fleet", "fleet.yaml", "--przyklad", "sherlock,studio"], {"fleet.yaml": FLEET_YAML}, b"")
    yield (
        "iso: flota_json_lista",
        ["flota", "-o", "f.js", "--fleet", "fleet.json", "--przyklad", "studio,jarvo-web"],
        {"fleet.json": _json(FLEET_JSON_LIST)},
        b"",
    )
    yield (
        "iso: flota_json_agents",
        ["flota", "-o", "f.js", "--fleet", "fleet.json"],
        {"fleet.json": _json({"agents": FLEET_JSON_LIST})},
        b"",
    )
    yield (
        "iso: flota_html",
        [
            "flota", "-o", "out/f.html", "--fleet", "fleet.yaml", "--kadr", "--bez-stopki",
            "--akcent", "#D4213D", "--tytul", "Flota", "--kroj", "systemowy",
        ],
        {"fleet.yaml": FLEET_YAML},
        b"",
    )
    yield ("iso: flota_brak_agenta", ["flota", "-o", "f.js", "--fleet", "fleet.yaml", "--przyklad", "nikt"], {"fleet.yaml": FLEET_YAML}, b"")
    yield ("iso: flota_brak_pliku", ["flota", "-o", "f.js", "--fleet", "brak.yaml"], {}, b"")
    yield ("iso: flota_pusta", ["flota", "-o", "f.js", "--fleet", "fleet.yaml"], {"fleet.yaml": b"{}\n"}, b"")
    yield ("iso: flota_domyslna", ["flota", "-o", "f.js"], {}, b"")

    # wideo
    yield ("iso: wideo_zly_rozmiar", ["wideo", "s.html", "-o", "f.mp4", "--rozmiar", "zly"], {}, b"")
    yield ("iso: wideo_zly_rownolegle", ["wideo", "s.html", "-o", "f.mp4", "--rownolegle", "x"], {}, b"")


# ---------------------------------------------------------------- melt.py

def _kdenlive_program() -> bytes:
    return b"#!/bin/sh\nprintf 'fake kdenlive\\n'\n"


def _kdenlive_mount(tekst: str) -> bytes:
    return f"#!/bin/sh\nprintf '%s\\n' '{tekst}'\n".encode("utf-8")


def _melt_mount(extra: dict[str, bytes] | None = None) -> dict[str, bytes]:
    pliki = {
        "bin/kdenlive": b"#!/bin/sh\nprintf '%s/mount\\n' \"$(pwd)\"\n",
        "bin/bash": b'#!/bin/sh\nexec /bin/bash "$@"\n',
        "mount/usr/bin/melt": b"""#!/bin/sh
printf 'melt\\n'
for a in "$@"; do printf 'arg:%s\\n' "$a"; done
printf 'qt:%s\\n' "$QT_QPA_PLATFORM"
printf 'hook:%s\\n' "$HOOK"
exit 7
""",
        "mount/apprun-hooks/hook.sh": b"export HOOK=z_hook\n",
    }
    if extra:
        pliki.update(extra)
    return pliki


def _melt_fallback(rozpakuj: bool = False) -> dict[str, bytes]:
    if rozpakuj:
        kdenlive = b"""#!/bin/sh
case "$1" in
  --appimage-extract)
    /bin/mkdir -p squashfs-root/usr/bin
    printf '#!/bin/sh\\nprintf "rozpakowany:%%s\\\\n" "$*"\\nexit 4\\n' > squashfs-root/usr/bin/melt
    /bin/chmod 755 squashfs-root/usr/bin/melt
    exit 0
    ;;
  *) exit 0 ;;
esac
"""
        pliki = {
            "bin/kdenlive": kdenlive,
            "bin/bash": b'#!/bin/sh\nexec /bin/bash "$@"\n',
            "bin/rozpakowany/squashfs-root/apprun-hooks/hook.sh": b"export HOOK=z_hook\n",
        }
        return pliki
    return {
        "bin/kdenlive": b"#!/bin/sh\nexit 0\n",
        "bin/bash": b'#!/bin/sh\nexec /bin/bash "$@"\n',
        "bin/rozpakowany/squashfs-root/usr/bin/melt": b"""#!/bin/sh
printf 'fallback:%s\\n' "$*"
exit 3
""",
        "bin/rozpakowany/squashfs-root/apprun-hooks/hook.sh": b"export HOOK=z_hook\n",
    }


def _melt_cases():
    yield ("melt: help_bez_kdenlive", ["--help"], {}, b"")
    yield ("melt: brak_argumentow_bez_kdenlive", [], {}, b"")
    yield ("melt: program_bez_kdenlive", ["--program"], {}, b"")
    yield ("melt: current_json_zly", ["--program"], {"root/program/current.json": b"{zly"}, b"")
    yield ("melt: current_json_bez_app", ["--program"], {"root/program/current.json": b"{}"}, b"")
    program = {"bin/kdenlive": _kdenlive_program()}
    yield ("melt: program_z_path", ["--program"], program, b"")
    yield ("melt: program_z_dodatkiem", ["--program", "cokolwiek"], program, b"")
    yield ("melt: brak_argumentow_z_kdenlive", [], program, b"")
    yield (
        "melt: appimage_mount",
        ["projekt.kdenlive", "-consumer", "avformat:film.mp4"],
        _melt_mount(),
        b"",
    )
    yield ("melt: fallback_istniejacy", ["projekt.kdenlive"], _melt_fallback(False), b"")
    yield (
        "melt: fallback_rozpakuj",
        ["film.mp4", "-profile", "vertical_hd_30"],
        _melt_fallback(True),
        b"",
    )


# ---------------------------------------------------------------- graf_kodu.py

def _fake_engine() -> bytes:
    kod = r"""#!/bin/sh
if [ "$1" = "cli" ]; then
  shift
  pod="$1"
  case "$pod" in
    list_projects)
      printf 'proj1 %s/repo\n' "$(pwd)"
      ;;
    --quiet)
      printf 'indeks ok\n'
      ;;
    trace_path)
      shift
      fn=""
      while [ $# -gt 0 ]; do
        case "$1" in
          --function-name) fn="$2"; shift 2 ;;
          *) shift ;;
        esac
      done
      case "$fn" in
        normalize) printf '%s\n' '{"status": "ambiguous", "suggestions": [{"qualified_name": "proj.a.normalize"}, {"qualified_name": "proj.b.normalize"}]}' ;;
        nieMa) printf '%s\n' '{"error": "function not found"}' >&2; exit 1 ;;
        *) printf 'sciezka %s\n' "$fn" ;;
      esac
      ;;
    search_graph) printf 'szukaj:%s\n' "$*" ;;
    get_architecture) printf 'arch:%s\n' "$*" ;;
    detect_changes) printf 'zmiany:%s\n' "$*" ;;
    *) printf 'inny:%s\n' "$*" ;;
  esac
else
  printf 'raw:%s\n' "$*"
fi
"""
    return kod.encode("utf-8")


def _graf_pliki(extra: dict[str, bytes] | None = None) -> dict[str, bytes]:
    pliki = {
        "home/.cache/jarvo-narzedzia/graf-kodu/0.11.0/codebase-memory-mcp": _fake_engine(),
        "repo/plik.txt": b"x\n",
    }
    if extra:
        pliki.update(extra)
    return pliki


def _graf_cases():
    yield ("graf_kodu: help", ["--help"], {}, b"")
    yield ("graf_kodu: krotka_pomoc", ["-h"], {}, b"")
    yield ("graf_kodu: brak_polecenia", [], {}, b"")
    for pod in ("indeks", "kto-wola", "co-wola", "szukaj", "architektura", "wplyw", "surowo"):
        yield (f"graf_kodu: {pod}_help", [pod, "--help"], {}, b"")
    yield ("graf_kodu: indeks_brak_repo", ["indeks"], {}, b"")
    yield ("graf_kodu: kto_wola_brak_funkcji", ["kto-wola", "repo"], {}, b"")
    yield ("graf_kodu: kto_wola_zly_glebokosc", ["kto-wola", "repo", "f", "--glebokosc", "6"], {}, b"")
    yield ("graf_kodu: surowo_brak_narzedzia", ["surowo"], {}, b"")
    yield ("graf_kodu: indeks_brak_katalogu", ["indeks", "brak"], {}, b"")
    yield ("graf_kodu: szukaj_brak_katalogu", ["szukaj", "brak", "x"], {}, b"")

    pliki = _graf_pliki()
    yield ("graf_kodu: indeks", ["indeks", "repo"], pliki, b"")
    yield ("graf_kodu: kto_wola", ["kto-wola", "repo", "f"], pliki, b"")
    yield ("graf_kodu: kto_wola_normalize", ["kto-wola", "repo", "normalize", "--glebokosc", "3"], pliki, b"")
    yield ("graf_kodu: kto_wola_nie_ma", ["kto-wola", "repo", "nieMa"], pliki, b"")
    yield ("graf_kodu: co_wola", ["co-wola", "repo", "f", "--glebokosc=5"], pliki, b"")
    yield ("graf_kodu: szukaj", ["szukaj", "repo", ".*Handler.*", "--rodzaj", "Function"], pliki, b"")
    yield ("graf_kodu: architektura", ["architektura", "repo"], pliki, b"")
    yield ("graf_kodu: wplyw", ["wplyw", "repo"], pliki, b"")
    yield ("graf_kodu: surowo", ["surowo", "query_graph", "--limit", "3"], pliki, b"")


def przypadki():
    yield from _iso_cases()
    yield from _melt_cases()
    yield from _graf_cases()
