"""Przypadki zachowania skryptów Sherlocka: sources, extract, search_fanout.

Każdy przypadek to (nazwa skryptu, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin).
Bez zewnętrznych usług: rejestr źródeł, pliki lokalne i adresy `file:` w bieżącym katalogu.
"""

from __future__ import annotations

import json


def _json(wartosc) -> bytes:
    return (json.dumps(wartosc, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def _tekst(tekst: str) -> bytes:
    return tekst.encode("utf-8")


def _ledger(*sources) -> bytes:
    return _json({"version": 1, "sources": list(sources)})


def _src(id_: int, url: str, **kw) -> dict:
    d = {"id": id_, "url": url, "title": kw.pop("title", ""), "accessed": kw.pop("accessed", "2026-03-01")}
    d.update(kw)
    return d


STRONA = "Stopa bezrobocia w marcu 2026 wyniosła **5,1 procent**, podał [GUS](https://stat.gov.pl). Inne zdanie."
STRONA_PLIK = _tekst(STRONA)

HTML_STRONA = (
    "<!doctype html><html><head><title> Tytuł &amp; Test </title>"
    '<script type="application/ld+json">{"x": "<b>"}</script></head>'
    "<body><style>p { color: red; }</style><h1>Hej</h1>"
    "<p>Świat &amp;   ludzie</p><noscript>bez js</noscript></body></html>"
)
HTML_STRONA_PLIK = _tekst(HTML_STRONA)

LEDGER_QUOTE = _ledger(
    _src(1, "https://stat.gov.pl/r", title="GUS", tier="A", type="dane", tekst="strony/1.txt"),
    _src(2, "https://blog.example/w", accessed="2026-03-01"),
)
PLIKI_QUOTE = {"out/zrodla.json": LEDGER_QUOTE, "out/strony/1.txt": STRONA_PLIK}

LEDGER_VERIFY = _ledger(
    _src(1, "https://stat.gov.pl/r", title="GUS", tier="A", type="dane", tekst="strony/1.txt"),
    _src(2, "https://blog.example/w"),
)
PLIKI_VERIFY = {
    "out/zrodla.json": LEDGER_VERIFY,
    "out/strony/1.txt": STRONA_PLIK,
    "out/RAPORT.md": _tekst(
        "# Raport\n\nBezrobocie w marcu 2026 wyniosło 5,1 procent [1]. Blog twierdzi co innego "
        "[niezweryfikowane]. Prognoza na koniec roku jest niepewna.\n\n"
        "## Źródła\n\n- [1] https://stat.gov.pl/r — GUS (wiarygodność A, dane; dostęp 2026-03-01)\n"
    ),
}


def przypadki():
    # ---------------------------------------------------------------- sources: pomoc i argparse

    for polecenie in ("add", "ingest", "quote", "list", "render", "cite", "verify", "reset"):
        yield (f"sources: help_{polecenie}", [polecenie, "--help"], {}, b"")

    yield ("sources: add_bad_tier", ["add", "https://x.example", "--tier", "Z"], {}, b"")
    yield ("sources: add_bad_type", ["add", "https://x.example", "--type", "zle"], {}, b"")
    yield ("sources: add_missing_urls", ["add"], {}, b"")
    yield ("sources: add_missing_date_value", ["add", "https://x.pl", "--date"], {}, b"")
    yield ("sources: quote_missing_text_option", ["quote", "1"], {}, b"")
    yield ("sources: quote_missing_id", ["quote", "--text", "x"], {}, b"")
    yield ("sources: quote_bad_id", ["quote", "abc", "--text", "x"], {}, b"")
    yield ("sources: verify_missing_draft", ["verify"], {}, b"")
    yield ("sources: verify_bad_float", ["verify", "x", "--min-coverage", "abc"], {}, b"")
    yield ("sources: list_bad_tier", ["list", "--min-tier", "Z"], {}, b"")
    yield ("sources: render_bad_style", ["render", "--styl", "zle"], {}, b"")
    yield ("sources: no_subcommand_with_rejestr", ["--rejestr", "r.json"], {}, b"")
    yield ("sources: unknown_subcommand", ["nie-ma"], {}, b"")
    yield ("sources: unknown_option", ["list", "--zly"], {}, b"")
    yield ("sources: rejestr_missing_value", ["--rejestr"], {}, b"")

    # ---------------------------------------------------------------- sources: add / list / render

    yield (
        "sources: add_nowe_z_ocena",
        ["add", "https://stat.gov.pl/raport", "--tier", "A", "--type", "dane", "--date", "2026-03-01",
         "--title", "GUS: raport"],
        {},
        b"",
    )
    yield ("sources: add_dwa_adresy", ["add", "https://blog.example/wpis", "https://inny.example/a"], {}, b"")
    yield (
        "sources: add_ten_sam_numer_z_fragmentem",
        ["add", "https://stat.gov.pl/raport/#tabela", "--tier", "A", "--type", "pierwotne"],
        {
            "out/zrodla.json": _ledger(
                _src(1, "https://stat.gov.pl/raport", title="GUS: raport", tier="A", type="dane", date="2026-03-01")
            )
        },
        b"",
    )
    yield (
        "sources: add_wiele_z_tytulem",
        ["add", "https://a.pl/", "https://b.pl", "--title", "Tytul"],
        {},
        b"",
    )
    yield (
        "sources: add_duplikat_w_jednym_wywolaniu",
        ["add", "https://a.pl", "https://a.pl/"],
        {},
        b"",
    )
    yield (
        "sources: add_aktualizuje_meta",
        ["add", "https://a.pl", "--title", "Nowy", "--tier", "B", "--type", "dane", "--date", "2026-01-02",
         "--note", "uwaga"],
        {"out/zrodla.json": _ledger(_src(1, "https://a.pl", title="Stary", tier="A", type="pierwotne"))},
        b"",
    )
    yield (
        "sources: add_tekst_z_pliku",
        ["add", "https://stat.gov.pl/r", "--tekst", "s.txt"],
        {"s.txt": STRONA_PLIK},
        b"",
    )
    yield (
        "sources: add_tekst_stdin",
        ["add", "https://stat.gov.pl/r", "--tekst", "-"],
        {},
        STRONA_PLIK,
    )
    yield (
        "sources: add_tekst_i_meta",
        ["add", "https://stat.gov.pl/r", "--tekst", "s.txt", "--tier", "A", "--type", "dane", "--json"],
        {"s.txt": STRONA_PLIK},
        b"",
    )
    yield (
        "sources: add_rejestr_po_poleceniu",
        ["add", "https://c.example", "--rejestr", "watek/zrodla.json"],
        {},
        b"",
    )
    yield (
        "sources: add_rejestr_z_rownasem_przed",
        ["--rejestr=misja/zrodla.json", "add", "https://d.example"],
        {},
        b"",
    )
    yield (
        "sources: add_archive_file",
        ["add", "file:s.html", "--archive", "--json"],
        {"s.html": HTML_STRONA_PLIK},
        b"",
    )
    yield (
        "sources: add_archive_brak_pliku",
        ["add", "file:brak.html", "--archive"],
        {},
        b"",
    )
    yield ("sources: list_min_tier", ["list", "--min-tier", "B"], {
        "out/zrodla.json": _ledger(
            _src(1, "https://stat.gov.pl/r", title="GUS", tier="A", type="dane", tekst="strony/1.txt",
                 quotes=[{"text": "Stopa bezrobocia w marcu 2026", "added": "2026-03-02"}]),
            _src(2, "https://blog.example/w"),
            _src(3, "https://b.example/x", title="B", tier="B", date="2026-02-01"),
        ),
    }, b"")
    yield ("sources: list_json", ["list", "--json"], {
        "out/zrodla.json": _ledger(
            _src(1, "https://stat.gov.pl/r", title="GUS", tier="A", type="dane", tekst="strony/1.txt",
                 quotes=[{"text": "Stopa bezrobocia w marcu 2026", "added": "2026-03-02"}]),
            _src(2, "https://blog.example/w"),
        ),
    }, b"")
    yield ("sources: list_empty", ["list"], {}, b"")
    yield ("sources: cite_render", ["cite"], {
        "out/zrodla.json": _ledger(_src(1, "https://stat.gov.pl/r", title="GUS", tier="A", type="dane")),
    }, b"")
    yield ("sources: render_dowody", ["render", "--styl", "dowody"], {
        "out/zrodla.json": _ledger(
            _src(1, "https://a.pl/r", tier="A", tekst="strony/1.txt", quotes=[
                {"text": "jest 5,1 procent - dane", "added": "2026-03-02"},
                {"text": "Stopa bezrobocia w marcu 2026 była równa 5,1 procent według GUS", "added": "2026-03-02"},
            ])
        ),
    }, b"")
    yield ("sources: render_only", ["render", "--only", "1,3-4"], {
        "out/zrodla.json": _ledger(
            _src(1, "https://a.pl/1"), _src(2, "https://a.pl/2"), _src(3, "https://a.pl/3")
        ),
    }, b"")
    yield ("sources: render_cited_in", ["render", "--cited-in", "out/RAPORT.md"], {
        "out/zrodla.json": _ledger(_src(1, "https://a.pl/1"), _src(2, "https://a.pl/2", title="Dwa")),
        "out/RAPORT.md": _tekst("# Raport\n\nZdanie z drugim źródłem [2].\n"),
    }, b"")
    yield ("sources: render_replace_in", ["render", "--replace-in", "out/RAPORT.md"], {
        "out/zrodla.json": _ledger(_src(1, "https://stat.gov.pl/r", tier="A", type="dane")),
        "out/RAPORT.md": _tekst(
            "# Raport\n\nBezrobocie w marcu 2026 wyniosło 5,1 procent [1]. "
            "Blog twierdzi co innego [niezweryfikowane].\n"
        ),
    }, b"")
    yield ("sources: render_replace_in_dowody_bez_dubla", ["render", "--replace-in", "out/RAPORT.md", "--styl", "dowody"], {
        "out/zrodla.json": _ledger(
            _src(1, "https://stat.gov.pl/r", tier="A", type="dane",
                 quotes=[{"text": "Stopa bezrobocia w marcu 2026", "added": "2026-03-02"}])
        ),
        "out/RAPORT.md": _tekst(
            "# Raport\n\nBezrobocie w marcu 2026 wyniosło 5,1 procent [1].\n\n"
            "## Źródła\n\n- [1] https://stat.gov.pl/r (wiarygodność A, dane; dostęp 2026-03-01)\n"
        ),
    }, b"")
    yield ("sources: render_brak_zrodel", ["render"], {}, b"")

    # ---------------------------------------------------------------- sources: reset i błędy rejestru

    yield ("sources: reset", ["reset"], {
        "out/zrodla.json": _ledger(_src(1, "https://a.pl/1")),
        "out/strony/1.txt": b"x",
        "out/archiwum/a.txt": b"y",
    }, b"")
    yield ("sources: zly_json_rejestru", ["list"], {"out/zrodla.json": b"{"}, b"")
    yield ("sources: zly_ksztalt_rejestru_lista", ["list"], {"out/zrodla.json": b"[]\n"}, b"")
    yield ("sources: zly_ksztalt_rejestru_sources", ["list"],
           {"out/zrodla.json": b'{"version": 1, "sources": {}}\n'}, b"")
    yield ("sources: stary_dziennik_migracja", ["add", "https://nowe.example"], {
        "out/zrodla.jsonl": _tekst(
            json.dumps({"n": 1, "url": "https://stat.gov.pl/r", "tier": "A", "type": "dane",
                        "checked_at": "2026-09-01"}, ensure_ascii=False) + "\n"
        ),
    }, b"")

    # ---------------------------------------------------------------- sources: ingest

    yield ("sources: ingest_wyniki", ["ingest", "w.json"], {
        "w.json": _json({"results": [
            {"url": "https://a.example/x", "title": "A"},
            {"link": "https://b.example", "name": "B"},
            {"url": "https://a.example/x/"},
        ]})
    }, b"")
    yield ("sources: ingest_stdin", ["ingest", "-"], {}, _json({"results": [{"url": "https://a.example/x", "title": "A"}]}))
    yield ("sources: ingest_nie_nadpisuje_tytulu", ["ingest", "w.json"], {
        "out/zrodla.json": _ledger(_src(1, "https://a.example/x", title="Strona A")),
        "w.json": _json({"results": [{"url": "https://a.example/x", "title": "A"}, {"url": "https://b.example", "title": "B"}]}),
    }, b"")
    yield ("sources: ingest_brak_adresow", ["ingest", "w.json"], {"w.json": _json({"results": []})}, b"")
    yield ("sources: ingest_zly_json", ["ingest", "w.json"], {"w.json": b"{"}, b"")

    # ---------------------------------------------------------------- sources: cytaty i verify

    yield ("sources: quote_ok", ["quote", "1", "--text", "wyniosła 5,1 procent, podał GUS"], PLIKI_QUOTE, b"")
    yield ("sources: quote_nie_doslowny", ["quote", "1", "--text", "wyniosła 6 procent, podał GUS"], PLIKI_QUOTE, b"")
    yield ("sources: quote_za_krotki", ["quote", "1", "--text", "5,1 procent"], PLIKI_QUOTE, b"")
    yield ("sources: quote_brak_tekstu_zrodla", ["quote", "2", "--text", "cokolwiek tu jest"], PLIKI_QUOTE, b"")
    yield ("sources: quote_bez_dubla", ["quote", "1", "--text", "WYNIOSŁA 5,1   procent, podał GUS"], {
        "out/zrodla.json": _ledger(
            _src(1, "https://stat.gov.pl/r", title="GUS", tier="A", type="dane", tekst="strony/1.txt",
                 quotes=[{"text": "wyniosła 5,1 procent, podał GUS", "added": "2026-03-02"}])
        ),
        "out/strony/1.txt": STRONA_PLIK,
    }, b"")
    yield ("sources: quote_z_pliku_dowodu", [
        "quote", "1", "--text", "Stopa bezrobocia w marcu 2026 wyniosła 5,1 procent", "--from", "dowod.txt"
    ], {
        "out/zrodla.json": _ledger(_src(1, "https://stat.gov.pl/r", tier="A")),
        "dowod.txt": STRONA_PLIK,
    }, b"")
    yield ("sources: quote_ze_stdin", [
        "quote", "1", "--text", "Stopa bezrobocia w marcu 2026 wyniosła 5,1 procent", "--from", "-"
    ], {
        "out/zrodla.json": _ledger(_src(1, "https://stat.gov.pl/r", tier="A")),
    }, STRONA_PLIK)
    yield ("sources: quote_nie_ma_id", ["quote", "5", "--text", "ala ma kota i psa"], {
        "out/zrodla.json": _ledger(_src(1, "https://stat.gov.pl/r", tier="A")),
    }, b"")

    yield ("sources: verify_bledy", ["verify", "out/RAPORT.md"], {
        "out/zrodla.json": _ledger(
            _src(1, "https://stat.gov.pl/r", title="GUS", tier="A", type="dane", tekst="strony/1.txt"),
            _src(2, "https://blog.example/w"),
        ),
        "out/strony/1.txt": STRONA_PLIK,
        "out/RAPORT.md": _tekst(
            "# Raport\n\nBezrobocie w marcu 2026 wyniosło 5,1 procent [1]. Blog twierdzi zupełnie "
            "co innego w tej sprawie [2]. To zdanie podaje liczbę [7].\n"
        ),
    }, b"")
    yield ("sources: verify_min_coverage_09", ["verify", "out/RAPORT.md", "--min-coverage", "0.9"], PLIKI_VERIFY, b"")
    yield ("sources: verify_min_coverage_06", ["verify", "out/RAPORT.md", "--min-coverage", "0.6"], PLIKI_VERIFY, b"")
    yield ("sources: verify_dowody_fail", ["verify", "out/RAPORT.md", "--dowody"], PLIKI_VERIFY, b"")
    yield ("sources: verify_dowody_ok", ["verify", "out/RAPORT.md", "--dowody"], {
        "out/zrodla.json": _ledger(
            _src(1, "https://stat.gov.pl/r", title="GUS", tier="A", type="dane", tekst="strony/1.txt",
                 quotes=[{"text": "Stopa bezrobocia w marcu 2026", "added": "2026-03-02"}])
        ),
        "out/strony/1.txt": STRONA_PLIK,
        "out/RAPORT.md": _tekst(
            "# Raport\n\nBezrobocie w marcu 2026 wyniosło 5,1 procent [1].\n\n"
            "## Źródła\n\n- [1] https://stat.gov.pl/r — GUS (wiarygodność A, dane; dostęp 2026-03-01)\n"
        ),
    }, b"")
    yield ("sources: verify_strict_warning", ["verify", "out/RAPORT.md", "--strict"], {
        "out/zrodla.json": _ledger(
            _src(1, "https://stat.gov.pl/r", title="GUS", tier="A", type="dane", tekst="strony/1.txt"),
            _src(2, "https://blog.example/w"),
        ),
        "out/strony/1.txt": STRONA_PLIK,
        "out/RAPORT.md": _tekst(
            "# Raport\n\nBezrobocie w marcu 2026 wyniosło 5,1 procent [1].\n\n"
            "## Źródła\n\n- [1] https://stat.gov.pl/r — GUS (wiarygodność A, dane; dostęp 2026-03-01)\n"
        ),
    }, b"")
    yield ("sources: verify_zly_adres_w_bloku", ["verify", "out/RAPORT.md"], {
        "out/zrodla.json": _ledger(_src(1, "https://stat.gov.pl/r", title="GUS", tier="A", tekst="strony/1.txt")),
        "out/strony/1.txt": STRONA_PLIK,
        "out/RAPORT.md": _tekst(
            "# Raport\n\nBezrobocie w marcu 2026 wyniosło 5,1 procent [1].\n\n"
            "## Źródła\n\n- [1] https://stat.gov.pl/inny — GUS (wiarygodność A, dostęp 2026-03-01)\n"
        ),
    }, b"")
    yield ("sources: verify_url_w_nawiasach", ["verify", "out/RAPORT.md"], {
        "out/zrodla.json": _ledger(
            _src(3, "https://en.wikipedia.org/wiki/Python_(programming_language)", tier="A", tekst="strony/3.txt")
        ),
        "out/strony/3.txt": _tekst("Python (programming language) jest językiem programowania."),
        "out/RAPORT.md": _tekst(
            "# Raport\n\nJęzyk ten opisano na stronie Wikipedii [3].\n\n"
            "## Źródła\n\n- [3] https://en.wikipedia.org/wiki/Python_(programming_language) — W\n"
        ),
    }, b"")
    yield ("sources: verify_link_markdown_w_bloku", ["verify", "out/RAPORT.md"], {
        "out/zrodla.json": _ledger(_src(1, "https://a.pl/r", tier="A", tekst="strony/1.txt")),
        "out/strony/1.txt": _tekst("Treść źródła pierwszego jest tutaj."),
        "out/RAPORT.md": _tekst(
            "# Raport\n\nTo zdanie ma numer pierwszego źródła [1].\n\n## Źródła\n\n- [1] [x](https://a.pl/r).\n"
        ),
    }, b"")
    yield ("sources: verify_angielski", ["verify", "out/RAPORT.md", "--min-coverage", "1"], {
        "out/zrodla.json": _ledger(_src(1, "https://stat.gov.pl/r", tier="A", tekst="strony/1.txt")),
        "out/strony/1.txt": _tekst("Unemployment reached five point one percent."),
        "out/RAPORT.md": _tekst(
            "Unemployment reached five point one percent [1].\nGrowth may slow down later [unverified].\n\n"
            "Sources:\n[1] https://stat.gov.pl/r\n"
        ),
    }, b"")
    yield ("sources: verify_brak_pliku", ["verify", "brak.md"], {}, b"")
    yield ("sources: verify_unicode_punkt16", ["verify", "out/RAPORT.md"], {
        "out/zrodla.json": _ledger(_src(1, "https://a.pl/r", tier="A", tekst="strony/1.txt")),
        "out/strony/1.txt": _tekst("Treść źródła pierwszego jest tutaj."),
        "out/RAPORT.md": _tekst(
            "# Raport\n\nTo zdanie ma numer pierwszego źródła [1].\n\n"
            "## Źródła\u00a0\n\n- [1] https://a.pl/r\u00a0— ⚠️ m² 3½ e\u0301\n"
        ),
    }, b"")

    # ---------------------------------------------------------------- extract

    yield ("extract: no_args", [], {}, b"")
    yield ("extract: bad_max_chars", ["u", "--max-chars", "abc"], {}, b"")
    yield ("extract: bad_tier", ["u", "--tier", "Z"], {}, b"")
    yield ("extract: bad_type", ["u", "--type", "zle"], {}, b"")
    yield ("extract: extra_arg", ["file:s.html", "extra"], {"s.html": HTML_STRONA_PLIK}, b"")
    yield ("extract: missing_rejestr_value", ["file:s.html", "--rejestr"], {"s.html": HTML_STRONA_PLIK}, b"")
    yield ("extract: unknown_url_type", ["notaurl", "--bez-rejestru"], {}, b"")
    yield ("extract: unsupported_scheme", ["foo://bar", "--bez-rejestru"], {}, b"")
    yield ("extract: file_missing", ["file:brak.html", "--bez-rejestru"], {}, b"")
    yield ("extract: file_directory", ["file:katalog", "--bez-rejestru"], {"katalog/plik": b"x"}, b"")
    yield ("extract: file_sukces", ["file:s.html"], {"s.html": HTML_STRONA_PLIK}, b"")
    yield ("extract: file_json_max_chars", ["file:s.html", "--json", "--max-chars", "10"],
           {"s.html": HTML_STRONA_PLIK}, b"")
    yield ("extract: file_bez_rejestru_json", ["file:s.html", "--bez-rejestru", "--json", "--max-chars", "10"],
           {"s.html": HTML_STRONA_PLIK}, b"")
    yield ("extract: file_tier_type_rejestr",
           ["file:s.html", "--tier", "A", "--type", "dane", "--rejestr", "misja/zrodla.json"],
           {"s.html": HTML_STRONA_PLIK}, b"")
    yield ("extract: file_pusta_tresc", ["file:s.html"], {"s.html": b"<p>   </p>"}, b"")
    yield ("extract: file_skrypty", ["file:s.html", "--bez-rejestru", "--json"], {
        "s.html": _tekst(
            "<TITLE> Tytuł &amp; Encje </TITLE>"
            '<SCRIPT type="x">var a = "<b>";</SCRIPT>'
            "<style>p{color:red}</style><noscript>bez js</noscript>"
            "<p>Tekst &amp;   więcej</p>\n<SCRIPT>2</SCRIPT>koniec"
        )
    }, b"")
    yield ("extract: file_max_chars_zero", ["file:s.html", "--bez-rejestru", "--json", "--max-chars", "0"],
           {"s.html": HTML_STRONA_PLIK}, b"")
    yield ("extract: file_max_chars_negative", ["file:s.html", "--bez-rejestru", "--json", "--max-chars", "-5"],
           {"s.html": HTML_STRONA_PLIK}, b"")
    yield ("extract: file_url_percent", ["file:a%20b.html", "--bez-rejestru"],
           {"a b.html": _tekst("<title>Spacja</title><p>Treść</p>")}, b"")
    yield ("extract: file_rejestr_bez_katalogu", ["file:s.html", "--rejestr", "zrodla.json"],
           {"s.html": _tekst("<title>X</title><p>abc</p>")}, b"")
    yield ("extract: file_istniejacy_rejestr", ["file:s.html", "--rejestr", "out/zrodla.json"], {
        "s.html": _tekst("<title>Drugi</title><p>Nowa treść</p>"),
        "out/zrodla.json": _ledger(_src(1, "https://stary.example", title="Stary", tier="B")),
    }, b"")

    # ---------------------------------------------------------------- search_fanout

    yield ("search_fanout: fraza", ["fraza"], {}, b"")
    yield ("search_fanout: opcje", [
        "fraza", "--lang", "pl", "--lang", "en", "--category", "general", "--category", "news",
        "--time", "month", "--limit", "5",
    ], {}, b"")
    yield ("search_fanout: polskie_znaki", ['żółć 😀 "cyt" \\'], {}, b"")
    yield ("search_fanout: lang_missing_value", ["--lang"], {}, b"")
    yield ("search_fanout: lang_value_is_option", ["--lang", "--category", "x", "q"], {}, b"")
    yield ("search_fanout: bad_time", ["q", "--time", "zle"], {}, b"")
    yield ("search_fanout: bad_limit", ["q", "--limit", "abc"], {}, b"")
    yield ("search_fanout: missing_query", [], {}, b"")
    yield ("search_fanout: negative_query", ["-5"], {}, b"")
    yield ("search_fanout: abbrev_lang", ["q", "--la", "pl"], {}, b"")
    yield ("search_fanout: duplicate_lang_equals", ["q", "--lang=pl", "--lang=en"], {}, b"")
    yield ("search_fanout: unknown_option", ["q", "--nieznane"], {}, b"")
