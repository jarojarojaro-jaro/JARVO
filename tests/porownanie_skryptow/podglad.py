"""Przypadki porównania skryptu jarvo_link.py: linki podglądu plików floty.

Każdy przypadek to `(nazwa, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin)`.
HERMES_HOME w próbie to cwd/dane, więc dane floty leżą w `dane/jarvo`, a katalogi kanbana
w `dane/kanban`. Linki podglądu są z góry znane: `preview-links.json` ma ważne tokeny
dla korzeni stron policzonych z katalogu próby (tego samego w obu biegach).
Bez zewnętrznych usług i bez sieci.
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path

EXP = 4_000_000_000

OUT = "dane/jarvo/missions/M-1/zlozenie/out"
KNOW = "dane/jarvo/knowledge"
INBOX = "dane/jarvo/inbox"
WIDEO_OUT = "dane/jarvo/workspaces/jarvo-wideo/karta/out"
WIDEO_DEEP = f"{WIDEO_OUT}/a/b/c/d"
DIST = f"{WIDEO_OUT}/dist"
SSH = "dane/jarvo/workspaces/jarvo-wideo/.ssh"
KANBAN = "dane/kanban/attachments/karta"
KANBAN_OUT = "dane/kanban/workspaces/t1/out"

# token znanego linku -> katalog strony (względem katalogu próby)
KORZENIE = {
    "znany-token-out": OUT,
    "znany-token-knowledge": KNOW,
    "znany-token-inbox": INBOX,
    "znany-token-wideo-out": WIDEO_OUT,
    "znany-token-deep": WIDEO_DEEP,
    "znany-token-dist": DIST,
    "znany-token-ssh": SSH,
    "znany-token-kanban": KANBAN,
    "znany-token-kanban-out": KANBAN_OUT,
}


def _katalog_proby() -> Path:
    """Katalog próby `kat` z porownaj.py: tam HERMES_HOME=<kat>/dane i tam trafiają pliki przypadku."""
    frame = sys._getframe(1)
    while frame is not None:
        kat = frame.f_locals.get("kat")
        if isinstance(kat, Path) and kat.name == "proba":
            return kat
        frame = frame.f_back
    hermes = os.environ.get("HERMES_HOME")
    if hermes:
        p = Path(hermes)
        if p.name == "dane":
            return p.parent
    return Path.cwd()


def _root(kat: Path, rel: str) -> str:
    return (kat / rel).resolve().as_posix()


def _znane_linki(kat: Path) -> dict:
    return {
        token: {"root": _root(kat, rel), "exp": EXP}
        for token, rel in KORZENIE.items()
    }


def _json_linki(dane: dict) -> bytes:
    return json.dumps(dane, ensure_ascii=False).encode("utf-8")


def _tajne_pliki() -> dict[str, bytes]:
    pliki: dict[str, bytes] = {}
    nazwy = [
        "secret.env", ".env", ".env.local", ".envrc", "auth.json", "api.token", "body_token",
        "adbkey", "state.db", "state.db-wal", "state.db-shm", "cert.keystore", "cert.jks",
        "cert.p12", "cert.pfx", "plik.sekret", "plik.klucz", "foo-token", "id_rsa",
        "id_ed25519", "id_ecdsa", "id_dsa", "cert.pem", "key.key", "credentials",
        "credentials.json", "my-credentials.txt", ".netrc", ".git-credentials", ".pypirc",
        "Cookies", "Login Data", "Login Data For Account", "Web Data", "Local State",
    ]
    for nazwa in nazwy:
        pliki[f"{OUT}/tajne/{nazwa}"] = b"tajne"
    for rel in (
        ".secrets/x.txt",
        ".config/gh/hosts.yml",
        "deploy3/x.txt",
        ".vnc/passwd",
        ".agy-konta/token.json",
        ".local/share/keyrings/login.keyring",
        ".gnupg/secring.gpg",
        "proc/123/environ",
    ):
        pliki[f"{OUT}/tajne/{rel}"] = b"tajne"
    pliki[f"{SSH}/id_rsa"] = b"klucz"
    pliki[f"{SSH}/known_hosts"] = b"host"
    return pliki


def _pliki(
    kat: Path,
    *,
    preview: bytes | None = None,
    linki: bytes | None = None,
    extra: dict[str, bytes] | None = None,
) -> dict[str, bytes]:
    pliki = {
        f"{OUT}/pakiet/landing/index.html": b"<h1>Ziarno</h1>",
        f"{OUT}/pakiet/landing/style.css": b"body{}\n",
        f"{OUT}/zażółć gęślą jaźń.html": "<p>ż</p>".encode("utf-8"),
        f"{KNOW}/notatka.md": b"# Notatka\n",
        f"{INBOX}/plik.txt": b"tekst\n",
        f"{WIDEO_OUT}/demo.mp4": b"\0",
        f"{WIDEO_OUT}/a/b/c/plik.html": b"<p>c</p>",
        f"{WIDEO_DEEP}/plik.html": b"<p>d</p>",
        f"{DIST}/strona.html": b"<p>dist</p>",
        f"{SSH}/config": b"Host x\n",
        f"{SSH}/id_rsa.pub": b"ssh-ed25519 AAAA\n",
        f"{SSH}/config.txt": b"x\n",
        f"{KANBAN}/raport.pdf": b"%PDF-1.4\n",
        f"{KANBAN_OUT}/film.mp4": b"\0",
        "dane/secret.env": b"K=1",
        "dane/jarvo/README.md": b"# x\n",
        "home/plik.txt": b"x\n",
        "dane/jarvo/state/preview-links.json": (
            linki if linki is not None else _json_linki(_znane_linki(kat))
        ),
    }
    if preview is not None:
        pliki["dane/jarvo/state/preview.json"] = preview
    if extra:
        pliki.update(extra)
    return pliki


def przypadki():
    kat = _katalog_proby()
    abs_landing = (kat / OUT / "pakiet" / "landing").resolve().as_posix()
    abs_plik = (kat / OUT / "pakiet" / "landing" / "index.html").resolve().as_posix()
    abs_sekret = (kat / "dane" / "secret.env").resolve().as_posix()

    # --- pomoc i brak argumentów
    yield ("jarvo_link: krotka_pomoc", ["-h"], {}, b"")
    yield ("jarvo_link: brak_argumentow", [], {}, b"")
    yield ("jarvo_link: pomoc_z_argumentem", ["--help", "cokolwiek"], {}, b"")
    yield ("jarvo_link: krotka_pomoc_z_argumentem", ["-h", "x"], {}, b"")

    # --- test_link_for_page_and_refusal: strona w out/, odmowa katalogu bez index.html i sekretu
    pliki = _pliki(kat, preview=b'{"url": "http://100.64.0.7:9120"}')
    yield ("jarvo_link: strona_z_preview_json", [abs_landing], pliki, b"")
    yield ("jarvo_link: katalog_out_bez_index", [str((kat / OUT).resolve())], pliki, b"")
    yield ("jarvo_link: katalog_landing", [str((kat / OUT / "pakiet" / "landing").resolve())], pliki, b"")
    yield ("jarvo_link: plik_index", [str((kat / OUT / "pakiet" / "landing" / "index.html").resolve())], pliki, b"")
    yield ("jarvo_link: sekret_poza", ["dane/secret.env"], pliki, b"")
    yield ("jarvo_link: sekret_absolutny", [abs_sekret], pliki, b"")
    yield ("jarvo_link: mieszane_dobre_i_zle", [str((kat / OUT).resolve()), abs_landing, "dane/secret.env", abs_plik], pliki, b"")
    yield ("jarvo_link: samo_zle", ["dane/secret.env"], pliki, b"")

    # --- test_link_works_from_agent_profile_home: plik w workspaces profilu (HERMES_HOME = cwd/dane)
    pliki = _pliki(kat)
    yield ("jarvo_link: film_wideo", [str((kat / WIDEO_OUT / "demo.mp4").resolve())], pliki, b"")
    yield ("jarvo_link: film_wideo_wzgledny", [f"{WIDEO_OUT}/demo.mp4"], pliki, b"")
    yield ("jarvo_link: strona_domyslny_url", [f"{OUT}/pakiet/landing"], pliki, b"")
    yield ("jarvo_link: strona_plik_wzgledny", [f"{OUT}/pakiet/landing/index.html"], pliki, b"")
    yield ("jarvo_link: katalog_ze_slashem", [f"{OUT}/pakiet/landing/"], pliki, b"")
    yield ("jarvo_link: polska_nazwa", [f"{OUT}/zażółć gęślą jaźń.html"], pliki, b"")
    yield ("jarvo_link: polska_nazwa_absolutna", [str((kat / OUT / "zażółć gęślą jaźń.html").resolve())], pliki, b"")
    yield ("jarvo_link: wiedza", [f"{KNOW}/notatka.md"], pliki, b"")
    yield ("jarvo_link: inbox", [f"{INBOX}/plik.txt"], pliki, b"")
    yield ("jarvo_link: kanban_zalacznik", [f"{KANBAN}/raport.pdf"], pliki, b"")
    yield ("jarvo_link: kanban_out", [f"{KANBAN_OUT}/film.mp4"], pliki, b"")
    yield ("jarvo_link: dist_najblizszy", [f"{DIST}/strona.html"], pliki, b"")
    yield ("jarvo_link: out_cztery_poziomy", [f"{WIDEO_OUT}/a/b/c/plik.html"], pliki, b"")
    yield ("jarvo_link: piec_poziomow_katalog_pliku", [f"{WIDEO_DEEP}/plik.html"], pliki, b"")

    # --- alias /opt/data, .., ~, pusty argument, katalogi i pliki spoza dozwolonych
    yield ("jarvo_link: alias_opt_data", ["/opt/data/jarvo/missions/M-1/zlozenie/out/pakiet/landing/index.html"], pliki, b"")
    yield ("jarvo_link: sciezka_z_dwukropkiem", [f"{OUT}/pakiet/../pakiet/landing/index.html"], pliki, b"")
    yield ("jarvo_link: ucieczka_dwukropkiem", ["dane/jarvo/missions/../state/preview-links.json"], pliki, b"")
    yield ("jarvo_link: tylda_poza", ["~/plik.txt"], pliki, b"")
    yield ("jarvo_link: pusty_argument", [""], pliki, b"")
    yield ("jarvo_link: katalog_out_wzgledny", [OUT], pliki, b"")
    yield ("jarvo_link: brak_pliku", [f"{OUT}/brak.html"], pliki, b"")
    yield ("jarvo_link: plik_poza_missions", ["dane/jarvo/README.md"], pliki, b"")
    yield ("jarvo_link: stan_poza", ["dane/jarvo/state/preview-links.json"], pliki, b"")
    yield ("jarvo_link: katalog_domowy_absolutny", [str((kat / "home" / "plik.txt").resolve())], pliki, b"")
    yield ("jarvo_link: zle_pliki_i_dobre", [f"{OUT}/brak.html", f"{OUT}/pakiet/landing/index.html", "dane/jarvo/README.md"], pliki, b"")

    # --- strażnik plików z poświadczeniami: każda kategoria osobno
    tajne = _tajne_pliki()
    pliki_tajne = _pliki(kat, extra=tajne)
    nazwy_alt1 = [
        "secret.env", ".env", ".env.local", ".envrc", "auth.json", "api.token", "body_token",
        "adbkey", "state.db", "state.db-wal", "state.db-shm", "cert.keystore", "cert.jks",
        "cert.p12", "cert.pfx", "plik.sekret", "plik.klucz", "foo-token", "id_rsa",
        "id_ed25519", "id_ecdsa", "id_dsa",
    ]
    nazwy_alt2 = [
        "cert.pem", "key.key", "credentials", "credentials.json", "my-credentials.txt",
        ".netrc", ".git-credentials", ".pypirc", "Cookies", "Login Data",
        "Login Data For Account", "Web Data", "Local State",
    ]
    katalogi_alt3 = [
        ".secrets/x.txt",
        ".config/gh/hosts.yml",
        "deploy3/x.txt",
        ".vnc/passwd",
        ".agy-konta/token.json",
        ".local/share/keyrings/login.keyring",
        ".gnupg/secring.gpg",
        "proc/123/environ",
    ]
    yield (
        "jarvo_link: tajne_alt1",
        [f"{OUT}/tajne/{n}" for n in nazwy_alt1],
        pliki_tajne,
        b"",
    )
    yield (
        "jarvo_link: tajne_alt2",
        [f"{OUT}/tajne/{n}" for n in nazwy_alt2],
        pliki_tajne,
        b"",
    )
    yield (
        "jarvo_link: tajne_katalogi",
        [f"{OUT}/tajne/{n}" for n in katalogi_alt3],
        pliki_tajne,
        b"",
    )
    yield ("jarvo_link: tajne_ssh_odmowa", [f"{SSH}/id_rsa", f"{SSH}/known_hosts"], pliki_tajne, b"")
    yield (
        "jarvo_link: ssh_dozwolone",
        [f"{SSH}/config", f"{SSH}/id_rsa.pub", f"{SSH}/config.txt"],
        pliki_tajne,
        b"",
    )
    yield (
        "jarvo_link: tajne_i_dobre",
        [f"{OUT}/tajne/secret.env", f"{OUT}/pakiet/landing/index.html", f"{OUT}/tajne/auth.json"],
        pliki_tajne,
        b"",
    )

    # --- adres podglądu z preview.json (fallback na domyślny przy braku/złym pliku)
    for etykieta, preview in (
        ("preview_siec", b'{"url": "http://127.0.0.1:9120/", "url_siec": "http://10.0.0.2:9120/"}'),
        ("preview_url", b'{"url": "http://100.64.0.7:9120///"}'),
        ("preview_siec_puste", b'{"url_siec": "", "url": "http://127.0.0.1:9999/"}'),
        ("preview_siec_null", b'{"url": "http://a:1/", "url_siec": null}'),
        ("preview_siec_zero", b'{"url_siec": 0, "url": "http://a:2/"}'),
        ("preview_pusty_url", b'{"url": ""}'),
        ("preview_null_url", b'{"url": null}'),
        ("preview_zly_json", b"{zly"),
        ("preview_zly_utf8", b"\xff\xfe"),
        ("preview_lista", b"[]"),
        ("preview_null", b"null"),
        ("preview_bom", b'\xef\xbb\xbf{"url": "http://x:1/"}'),
    ):
        yield (
            f"jarvo_link: {etykieta}",
            [f"{OUT}/pakiet/landing/index.html"],
            _pliki(kat, preview=preview),
            b"",
        )

    # --- znany istniejący link: wpisy wygasłe, złe i z exp jako tekst
    mieszane = {
        "stary-out": {"root": _root(kat, OUT), "exp": 1},
        "zly-wpis": "to nie slownik",
        "brak-exp": {"root": _root(kat, KNOW)},
        "bool-exp": {"root": _root(kat, INBOX), "exp": True},
        **_znane_linki(kat),
    }
    yield (
        "jarvo_link: linki_mieszane",
        [f"{OUT}/pakiet/landing/index.html"],
        _pliki(kat, linki=_json_linki(mieszane)),
        b"",
    )
    yield (
        "jarvo_link: link_exp_tekst",
        [f"{OUT}/pakiet/landing/index.html"],
        _pliki(
            kat,
            linki=_json_linki({"token-tekst": {"root": _root(kat, OUT), "exp": str(EXP)}}),
        ),
        b"",
    )
    yield (
        "jarvo_link: link_zly_exp",
        [f"{OUT}/pakiet/landing/index.html"],
        _pliki(
            kat,
            linki=_json_linki(
                {
                    "token-zly": {"root": _root(kat, OUT), "exp": "x"},
                    "token-out": {"root": _root(kat, OUT), "exp": EXP},
                }
            ),
        ),
        b"",
    )
    yield (
        "jarvo_link: link_inf",
        [f"{OUT}/pakiet/landing/index.html"],
        _pliki(
            kat,
            linki=_json_linki({"token-inf": {"root": _root(kat, OUT), "exp": "inf"}}),
        ),
        b"",
    )
    yield (
        "jarvo_link: link_brak_root",
        [f"{OUT}/pakiet/landing/index.html"],
        _pliki(
            kat,
            linki=_json_linki(
                {
                    "bez-root": {"exp": EXP},
                    "root-nie-tekst": {"root": 5, "exp": EXP},
                    **_znane_linki(kat),
                }
            ),
        ),
        b"",
    )
    yield (
        "jarvo_link: link_duzo_wygaslych",
        [f"{OUT}/pakiet/landing/index.html"],
        _pliki(
            kat,
            linki=_json_linki(
                {
                    **{f"stary-{i}": {"root": _root(kat, OUT), "exp": i} for i in range(10)},
                    **_znane_linki(kat),
                }
            ),
        ),
        b"",
    )
