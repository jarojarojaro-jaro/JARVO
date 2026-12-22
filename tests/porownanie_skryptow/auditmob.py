"""Przypadki zachowania skryptów mobilnych: audyt_mobilny, paczki i ze_strony.

Każdy przypadek to (nazwa, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Bez zewnętrznych usług i bez sieci: tylko pomoc, złe argumenty i paczki z `--bez-sieci`
(przypadki z tests/test_mobile.py, tests/test_mobile_utrzymanie.py i tests/test_mobile_sklep.py).
"""

from __future__ import annotations

import json


def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False).encode("utf-8")


def _app(deps=None, dev=None, bundled=None) -> dict[str, bytes]:
    pkg = {}
    if deps is not None:
        pkg["dependencies"] = deps
    if dev is not None:
        pkg["devDependencies"] = dev
    pliki = {"app/package.json": _json(pkg)}
    if bundled is not None:
        pliki["app/node_modules/expo/bundledNativeModules.json"] = _json(bundled)
    return pliki


def przypadki():
    # ------------------------------------------------------------ audyt_mobilny.py
    yield ("audyt_mobilny: help", ["--help"], {}, b"")
    yield ("audyt_mobilny: no_args", [], {}, b"")
    yield ("audyt_mobilny: audyt_only", ["audyt"], {}, b"")
    yield ("audyt_mobilny: invalid_cmd", ["inny"], {}, b"")
    yield ("audyt_mobilny: audyt_help", ["audyt", "--help"], {}, b"")
    yield ("audyt_mobilny: ios_help", ["ios", "--help"], {}, b"")
    yield ("audyt_mobilny: android_help", ["android", "--help"], {}, b"")
    yield ("audyt_mobilny: linki_help", ["linki", "--help"], {}, b"")
    yield ("audyt_mobilny: opinie_help", ["opinie", "--help"], {}, b"")
    yield ("audyt_mobilny: sprawdz_help", ["sprawdz", "--help"], {}, b"")
    yield ("audyt_mobilny: audyt_missing_url", ["audyt"], {}, b"")
    yield ("audyt_mobilny: ios_missing_key", ["ios"], {}, b"")
    yield ("audyt_mobilny: android_missing_key", ["android"], {}, b"")
    yield ("audyt_mobilny: linki_missing_key", ["linki"], {}, b"")
    yield ("audyt_mobilny: opinie_missing_key", ["opinie"], {}, b"")
    yield ("audyt_mobilny: audyt_ios_missing_value", ["audyt", "https://x.pl", "--ios"], {}, b"")
    yield ("audyt_mobilny: audyt_android_missing_value", ["audyt", "https://x.pl", "--android"], {}, b"")
    yield ("audyt_mobilny: audyt_nazwa_missing_value", ["audyt", "https://x.pl", "--nazwa"], {}, b"")
    yield ("audyt_mobilny: audyt_out_missing_value", ["audyt", "https://x.pl", "--out"], {}, b"")
    yield ("audyt_mobilny: audyt_unknown_option", ["audyt", "https://x.pl", "--zly"], {}, b"")
    yield ("audyt_mobilny: sprawdz_extra", ["sprawdz", "extra"], {}, b"")
    yield ("audyt_mobilny: top_unknown_option", ["--zly"], {}, b"")

    # ------------------------------------------------------------ paczki.py
    yield ("paczki: help", ["--help"], {}, b"")
    yield ("paczki: no_args", [], {}, b"")
    yield ("paczki: invalid_cmd", ["inny"], {}, b"")
    yield ("paczki: sprawdz_help", ["sprawdz", "--help"], {}, b"")
    yield ("paczki: zaleznosci_help", ["zaleznosci", "--help"], {}, b"")
    yield ("paczki: sprawdz_missing_paczki", ["sprawdz", "app"], {}, b"")
    yield ("paczki: sprawdz_missing_app", ["sprawdz", "--bez-sieci"], {}, b"")
    yield ("paczki: zaleznosci_missing_app", ["zaleznosci"], {}, b"")
    yield ("paczki: unknown_option", ["sprawdz", "app", "zustand", "--zly"], {}, b"")
    yield (
        "paczki: brak_package_json",
        ["sprawdz", "app", "zustand", "--bez-sieci"],
        {"app/opis.txt": b"to nie katalog aplikacji\n"},
        b"",
    )
    yield ("paczki: brak_katalogu", ["zaleznosci", "brak", "--bez-sieci"], {}, b"")

    # test_paczki_literowki_i_podszycia_bez_sieci (tests/test_mobile_utrzymanie.py)
    for nazwa in (
        "expo-notifcations",
        "react-native-reanimatd",
        "react-native-async-storage",
        "@expo/vector-icon",
        "raect",
        "stripe",
    ):
        yield (
            f"paczki: literowka_{nazwa}",
            ["sprawdz", "app", nazwa, "--bez-sieci"],
            _app(),
            b"",
        )

    # test_paczki_zaufane_i_bez_sieci
    yield (
        "paczki: zaufane_expo_camera",
        ["sprawdz", "app", "expo-camera@~17.0.0", "--bez-sieci"],
        _app(),
        b"",
    )
    yield (
        "paczki: zaufane_vector_icons",
        ["sprawdz", "app", "@expo/vector-icons", "--bez-sieci"],
        _app(),
        b"",
    )
    yield (
        "paczki: popularna_bez_sieci",
        ["sprawdz", "app", "zustand", "--bez-sieci"],
        _app(),
        b"",
    )
    yield (
        "paczki: nieznana_bez_sieci",
        ["sprawdz", "app", "rn-super-utils", "--bez-sieci"],
        _app(),
        b"",
    )
    yield (
        "paczki: zla_nazwa",
        ["sprawdz", "app", "Zła Nazwa!", "--bez-sieci"],
        _app(),
        b"",
    )
    yield (
        "paczki: expo_maps_z_node_modules",
        ["sprawdz", "app", "expo-maps", "--bez-sieci"],
        _app(bundled={"expo-maps": "~0.12.0"}),
        b"",
    )
    yield (
        "paczki: sprawdz_bez_sieci_przed_argumentami",
        ["sprawdz", "--bez-sieci", "app", "zustand"],
        _app(),
        b"",
    )

    # test_paczki_main_i_zasady_jarvo
    yield (
        "paczki: main_dobre",
        ["sprawdz", "app", "zustand", "expo-camera", "--bez-sieci"],
        _app(),
        b"",
    )
    yield (
        "paczki: main_zle",
        ["sprawdz", "app", "zustand", "expo-notifcations", "--bez-sieci"],
        _app(),
        b"",
    )
    yield (
        "paczki: zaleznosci_mieszane",
        ["zaleznosci", "app", "--bez-sieci"],
        _app(
            deps={
                "expo": "~57.0.26",
                "expo-camera": "~57.0.0",
                "zustand": "^5.0.0",
                "expo-notifcations": "1.0.0",
            },
            dev={
                "react-native-reanimated": "4.5.1",
                "raect": "18.3.1",
            },
        ),
        b"",
    )
    yield (
        "paczki: zaleznosci_zly_json",
        ["zaleznosci", "app", "--bez-sieci"],
        {"app/package.json": b"{zly json"},
        b"",
    )
    yield (
        "paczki: zaleznosci_brak_katalogu",
        ["zaleznosci", "app/brak", "--bez-sieci"],
        _app(),
        b"",
    )

    # ------------------------------------------------------------ ze_strony.py
    yield ("ze_strony: help", ["--help"], {}, b"")
    yield ("ze_strony: no_args", [], {}, b"")
    yield ("ze_strony: invalid_cmd", ["inny"], {}, b"")
    yield ("ze_strony: analizuj_help", ["analizuj", "--help"], {}, b"")
    yield ("ze_strony: analizuj_missing_url", ["analizuj"], {}, b"")
    yield ("ze_strony: analizuj_bad_strony", ["analizuj", "https://x.pl", "--strony", "abc"], {}, b"")
    yield ("ze_strony: analizuj_strony_missing_value", ["analizuj", "https://x.pl", "--strony"], {}, b"")
    yield ("ze_strony: analizuj_out_missing_value", ["analizuj", "https://x.pl", "--out"], {}, b"")
    yield ("ze_strony: analizuj_unknown_option", ["analizuj", "https://x.pl", "--zly"], {}, b"")
    yield ("ze_strony: analizuj_extra", ["analizuj", "https://x.pl", "extra"], {}, b"")
    yield ("ze_strony: top_unknown_option", ["--zly"], {}, b"")
