"""Przypadki zachowania skryptów internetowych: audit, brand_extract i szybki_audyt.

Każdy przypadek to `(nazwa, argv bez nazwy programu, pliki w bieżącym katalogu, stdin)`.
Bez zewnętrznych usług i bez sieci: tylko pliki lokalne, ścieżki względne i pomoc/złe argumenty
(z tests/test_przegladarki_natywnie.py i tests/test_szybki_audyt.py). Ścieżki do programu `dembrandt`
w `bin/` są lokalne; przypadki sukcesu z czasem skryptu pomijają porównanie bajtów czasu.
"""

from __future__ import annotations

HEAD = (
    '<html lang="pl"><head><meta name="viewport" content="width=device-width, initial-scale=1">'
    '<title>{title}</title>{desc}<link rel="canonical" href="https://example.com/{trasa}"></head>'
)
OPIS = (
    '<meta name="description" content="Opis strony testowej, który ma długość mieszczącą się '
    'w zalecanym zakresie.">'
)
STRONA_HTML = (
    HEAD.format(title="Strona główna przykładowej firmy z Krakowa", desc=OPIS, trasa="")
    + '<body><main><h1>Witaj</h1><h2>Oferta</h2><img src="img/logo.png" alt="Logo firmy">'
    '<a href="o-nas.html">O nas</a></main></body></html>'
)
O_NAS_HTML = (
    HEAD.format(title="O nas: przykładowa firma z Krakowa od 1999", desc="", trasa="o-nas")
    + '<body><main><h1>O nas</h1><h1>Zespół</h1><img src="img/zespol.png">'
    '<a href="cennik.html">Cennik</a><a href="/">Start</a></main></body></html>'
)
PNG = b"\x89PNG\r\n\x1a\n" + b"\0" * 2000
PNG_DUZY = b"\x89PNG\r\n\x1a\n" + b"\0" * (400 * 1024)
MINIMALNA = (
    '<html lang="pl"><head><title>Testowa strona firmy w Krakowie</title></head>'
    "<body><h1>x</h1></body></html>"
)


def _strona(extra: dict[str, bytes] | None = None) -> dict[str, bytes]:
    pliki = {
        "public_html/index.html": STRONA_HTML.encode("utf-8"),
        "public_html/o-nas.html": O_NAS_HTML.encode("utf-8"),
        "public_html/img/logo.png": PNG,
        "public_html/img/zespol.png": PNG_DUZY,
        "public_html/.strona.json": b'{"domena": "example.com"}',
        "out/audyt.json/x": b"x",
    }
    if extra:
        pliki.update(extra)
    return pliki


def _dembrandt() -> bytes:
    return b"#!/bin/sh\nexit 0\n"


def przypadki():
    # ------------------------------------------------------------ audit.py
    yield ("audit: help", ["--help"], {}, b"")
    yield ("audit: krotka_pomoc", ["-h"], {}, b"")
    yield ("audit: no_args", [], {}, b"")
    yield ("audit: help_z_argumentem", ["--help", "https://x.pl"], {}, b"")

    # ------------------------------------------------------------ brand_extract.py
    yield ("brand_extract: help", ["--help"], {}, b"")
    yield ("brand_extract: krotka_pomoc", ["-h"], {}, b"")
    yield ("brand_extract: no_args", [], {}, b"")
    yield ("brand_extract: jeden_arg", ["https://x.pl"], {}, b"")
    yield ("brand_extract: zla_opcja", ["https://x.pl", "s", "--zly"], {}, b"")
    yield ("brand_extract: pages_bez_wartosci", ["https://x.pl", "s", "--pages"], {}, b"")
    yield ("brand_extract: kit_bez_wartosci", ["https://x.pl", "s", "--kit"], {}, b"")
    yield (
        "brand_extract: nadmiarowy_arg",
        ["https://x.pl", "s", "--pages", "2", "extra"],
        {},
        b"",
    )
    for i, kit in enumerate(["/abs/sciezka", "../poza", "brands/../../x", r"brands\x", "C:/x", ""]):
        yield (
            f"brand_extract: kit_poza_skarbcem_{i}",
            ["https://x.pl", "s", "--kit", kit],
            {},
            b"",
        )
    yield ("brand_extract: brak_dembrandt", ["https://x.pl", "marka"], {}, b"")
    yield (
        "brand_extract: brak_jarvo_knowledge_dir",
        ["https://x.pl", "marka"],
        {"bin/dembrandt": _dembrandt()},
        b"",
    )
    yield (
        "brand_extract: brak_jarvo_knowledge_dir_pages",
        ["https://x.pl", "marka", "--pages", "2"],
        {"bin/dembrandt": _dembrandt()},
        b"",
    )
    yield (
        "brand_extract: kit_poprawny_brak_env",
        ["https://x.pl", "s", "--kit", "inspiracje/strony/x.pl"],
        {"bin/dembrandt": _dembrandt()},
        b"",
    )

    # ------------------------------------------------------------ szybki_audyt.py
    yield ("szybki_audyt: help", ["--help"], {}, b"")
    yield ("szybki_audyt: krotka_pomoc", ["-h"], {}, b"")
    yield ("szybki_audyt: no_args", [], {}, b"")
    yield ("szybki_audyt: zla_opcja", ["--zly"], {}, b"")
    yield ("szybki_audyt: zla_opcja_po_katalogu", ["strona", "--zly"], {}, b"")
    yield ("szybki_audyt: out_bez_wartosci", ["strona", "--out"], {}, b"")
    yield ("szybki_audyt: domena_bez_wartosci", ["strona", "--domena"], {}, b"")
    yield ("szybki_audyt: brak_katalogu_arg", ["--out", "out"], {}, b"")
    yield ("szybki_audyt: nadmiarowy_arg", ["strona", "extra"], {}, b"")
    yield ("szybki_audyt: brak_katalogu", ["nie-ma", "--out", "out"], {}, b"")
    yield ("szybki_audyt: katalog_to_plik", ["plik", "--out", "out"], {"plik": b"x"}, b"")
    yield (
        "szybki_audyt: unicode_punkt16",
        ["strona", "--out", "out"],
        _strona(
            {
                "public_html/index.html": (
                    '<html lang="pl"><head><meta http-equiv="refresh" content="0;\u00a0url=/⚠️/m²">'
                    "<title>Strona\u00a0⚠️</title></head><body><h1>m² 3½ e\u0301</h1></body></html>"
                ).encode("utf-8"),
            }
        ),
        b"",
    )
    yield (
        "szybki_audyt: out_to_plik",
        ["strona", "--out", "out", "--bez-zrzutow"],
        {"strona/index.html": MINIMALNA.encode("utf-8"), "out": b"x"},
        b"",
    )
    yield (
        "szybki_audyt: fixture_audyt_json_katalog",
        ["public_html", "--out", "out", "--bez-zrzutow"],
        _strona(),
        b"",
    )
    yield (
        "szybki_audyt: fixture_json",
        ["public_html", "--out", "out", "--bez-zrzutow", "--json"],
        _strona(),
        b"",
    )
    yield (
        "szybki_audyt: fixture_domena",
        ["public_html", "--out", "out", "--bez-zrzutow", "--domena", "Example.COM"],
        _strona(),
        b"",
    )
    yield (
        "szybki_audyt: fixture_brak_node",
        ["public_html", "--out", "out"],
        _strona(),
        b"",
    )
    yield (
        "szybki_audyt: fixture_node_brak_chrome",
        ["public_html", "--out", "out"],
        _strona({"bin/node": b"#!/bin/sh\nexit 0\n"}),
        b"",
    )
