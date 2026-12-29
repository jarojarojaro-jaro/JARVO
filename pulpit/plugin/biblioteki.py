"""Gdk, Wnck i AT-SPI prosto z bibliotek systemu (ctypes), bez pakietu Pythona `gi`.

Używa ich silnik pulpitu (silnik.py) i podgląd pulpitu na żywo (hq/plugin/podglad_zywo.py). Dzięki temu oba działają
w Pythonie Hermesa: `gi` nie jest potrzebne, a Pillow ma w nim własny koder JPEG, więc nie zależą od Pillow ani
`libjpeg` z systemu (Fedora ma inną wersję niż Ubuntu, a wiele systemów nie ma wcale).

Obiekty GObject trzymają jedną referencję i oddają ją przy sprzątaniu, a błąd GError wraca jako `BladBiblioteki`.
Moduł wczytuje biblioteki dopiero przy otwarciu ekranu, więc import działa na każdym systemie. Uruchomiony jako
program sprawdza, czy ten Python ma wszystko dla silnika: kod 0 albo 1 z nazwą tego, czego brak.
"""
from __future__ import annotations

import ctypes
import sys
from ctypes import byref, c_char_p, c_double, c_int, c_uint, c_ulong, c_void_p, string_at
from typing import Any, Dict, List, Optional, Tuple

P, S, I, U = c_void_p, c_char_p, c_int, c_uint
# {biblioteka: {funkcja: (wynik, argumenty)}}; napis do zwolnienia wraca jako P (`_napis`), a stały jako S
GDK = {
    "libglib-2.0.so.0": {
        "g_free": (None, P), "g_error_free": (None, P), "g_main_context_iteration": (I, P, I),
        "g_hash_table_get_keys_as_array": (P, P, P), "g_hash_table_lookup": (P, P, P), "g_hash_table_unref": (None, P),
        "g_variant_parse": (P, P, S, P, P, P), "g_variant_unref": (None, P)},
    "libgobject-2.0.so.0": {"g_object_ref": (P, P), "g_object_unref": (None, P)},
    "libgdk_pixbuf-2.0.so.0": {
        "gdk_pixbuf_get_width": (I, P), "gdk_pixbuf_get_height": (I, P), "gdk_pixbuf_get_pixels": (P, P),
        "gdk_pixbuf_get_rowstride": (I, P), "gdk_pixbuf_get_n_channels": (I, P)},
    "libgdk-3.so.0": {
        "gdk_set_allowed_backends": (None, S), "gdk_init_check": (I, P, P), "gdk_display_get_default": (P,),
        "gdk_get_default_root_window": (P,), "gdk_window_get_width": (I, P), "gdk_window_get_height": (I, P),
        "gdk_pixbuf_get_from_window": (P, P, I, I, I, I), "gdk_x11_get_server_time": (U, P)},
}
OKNA = {
    "libwnck-3.so.0": {
        "wnck_screen_get_default": (P,), "wnck_screen_force_update": (None, P), "wnck_screen_get_windows_stacked": (P, P),
        "wnck_screen_get_active_window": (P, P), "wnck_window_get_window_type": (I, P),
        "wnck_window_get_geometry": (None, P, P, P, P, P), "wnck_window_get_xid": (c_ulong, P),
        "wnck_window_get_name": (S, P), "wnck_window_get_class_group_name": (S, P),
        "wnck_window_get_class_instance_name": (S, P), "wnck_window_get_pid": (I, P), "wnck_window_is_active": (I, P),
        "wnck_window_is_minimized": (I, P), "wnck_window_activate": (None, P, U),
        "wnck_window_unminimize": (None, P, U), "wnck_window_close": (None, P, U)},
    "libatspi.so.0": {
        "atspi_get_desktop": (P, I), "atspi_accessible_get_child_count": (I, P, P),
        "atspi_accessible_get_child_at_index": (P, P, I, P), "atspi_accessible_get_process_id": (U, P, P),
        "atspi_accessible_get_state_set": (P, P), "atspi_state_set_contains": (I, P, I),
        "atspi_accessible_get_role_name": (P, P, P), "atspi_accessible_get_name": (P, P, P),
        "atspi_accessible_get_attributes": (P, P, P), "atspi_accessible_get_parent": (P, P, P),
        "atspi_component_get_extents": (P, P, I, P), "atspi_component_get_accessible_at_point": (P, P, I, I, I, P),
        "atspi_accessible_get_text_iface": (P, P), "atspi_text_get_character_count": (I, P, P),
        "atspi_text_get_text": (P, P, I, I, P), "atspi_accessible_get_value_iface": (P, P),
        "atspi_value_get_current_value": (c_double, P, P)},
}
GIO = {"libgio-2.0.so.0": {"g_bus_get_sync": (P, I, P, P),
                           "g_dbus_connection_call_sync": (P, P, S, S, S, S, P, P, I, I, P, P)}}
NORMALNE, DIALOG, NARZEDZIOWE = 0, 3, 6                                      # WnckWindowType
STANY = {"active": 1, "checked": 4, "defunct": 6, "enabled": 8, "expanded": 10, "focused": 12, "selected": 23,
         "sensitive": 24, "showing": 25}                                     # AtspiStateType
EKRANU = 0                                                                   # ATSPI_COORD_TYPE_SCREEN


class BladBiblioteki(RuntimeError):
    """Biblioteki brakuje w systemie albo jej funkcja zwróciła błąd."""


def otworz(nazwa: str) -> ctypes.CDLL:
    try:
        return ctypes.CDLL(nazwa)
    except OSError:
        raise BladBiblioteki(f"brak biblioteki systemowej {nazwa} (missing system library)") from None


class _Funkcje:
    """Funkcje C jako atrybuty; biblioteka wczytuje się raz."""

    def __init__(self) -> None:
        self._gotowe: set = set()

    def wczytaj(self, spis: Dict[str, Dict[str, tuple]]) -> None:
        for nazwa, funkcje in spis.items():
            if nazwa in self._gotowe:
                continue
            lib = otworz(nazwa)
            try:
                for f, (wynik, *argumenty) in funkcje.items():
                    fn = getattr(lib, f)
                    fn.restype, fn.argtypes = wynik, argumenty
                    setattr(self, f, fn)
            except AttributeError as e:
                raise BladBiblioteki(f"za stara biblioteka systemowa {nazwa} (system library is too old): {e}") from None
            self._gotowe.add(nazwa)


F: Any = _Funkcje()


class _GError(ctypes.Structure):
    _fields_ = [("domena", ctypes.c_uint32), ("kod", c_int), ("tekst", c_char_p)]


class _GList(ctypes.Structure):
    _fields_ = [("dane", c_void_p), ("nast", c_void_p), ("poprz", c_void_p)]


class _Prostokat(ctypes.Structure):
    _fields_ = [("x", c_int), ("y", c_int), ("width", c_int), ("height", c_int)]


def _z_bledem(funkcja, *argumenty):
    """Wynik funkcji, której ostatni argument to GError**."""
    e = c_void_p()
    wynik = funkcja(*argumenty, byref(e))
    if e:
        tekst = (_GError.from_address(e.value).tekst or b"").decode("utf-8", "replace")
        F.g_error_free(e)
        raise BladBiblioteki(tekst or "nieznany błąd biblioteki")
    return wynik


def _napis(p: Optional[int]) -> str:
    if not p:
        return ""
    try:
        return string_at(p).decode("utf-8", "replace")
    finally:
        F.g_free(p)


def _tekst(b: Optional[bytes]) -> str:
    return (b or b"").decode("utf-8", "replace")


class _Obiekt:
    __slots__ = ("p",)

    def __init__(self, p: int, dodaj: bool = False) -> None:
        self.p = F.g_object_ref(p) if dodaj else p

    def __del__(self) -> None:
        p, self.p = getattr(self, "p", None), None
        if p and F is not None:
            F.g_object_unref(p)

    def __eq__(self, inny: object) -> bool:
        return isinstance(inny, _Obiekt) and inny.p == self.p

    def __hash__(self) -> int:
        return hash(self.p)


class Ekran:
    """Ekran X11 przez Gdk: rozmiar, zrzut i czas serwera. Zawsze X11: w sesji Wayland Gdk wybrałby Wayland, a tam
    nie ma okna głównego do zrzutu ani XTEST."""

    def __init__(self, ekran: str) -> None:
        F.wczytaj(GDK)
        F.gdk_set_allowed_backends(b"x11")
        F.gdk_init_check(None, None)
        self._root = F.gdk_get_default_root_window() if F.gdk_display_get_default() else None
        if not self._root:
            raise BladBiblioteki(f"nie ma dostępu do ekranu {ekran} (no access to the X11 display)")

    def rozmiar(self) -> Tuple[int, int]:
        return F.gdk_window_get_width(self._root), F.gdk_window_get_height(self._root)

    def czas(self) -> int:
        return F.gdk_x11_get_server_time(self._root)

    def zrzut(self, x: int, y: int, w: int, h: int) -> Tuple[bytes, str, int, int, int]:
        """(piksele, tryb Pillow, szerokość, wysokość, bajtów w wierszu) fragmentu ekranu."""
        p = F.gdk_pixbuf_get_from_window(self._root, x, y, w, h)
        if not p:
            raise BladBiblioteki("ekran nie oddał zrzutu (the display returned no screenshot)")
        pb = _Obiekt(p)
        szer, wys = F.gdk_pixbuf_get_width(pb.p), F.gdk_pixbuf_get_height(pb.p)
        kanaly, wiersz = F.gdk_pixbuf_get_n_channels(pb.p), F.gdk_pixbuf_get_rowstride(pb.p)
        dane = string_at(F.gdk_pixbuf_get_pixels(pb.p), wiersz * (wys - 1) + szer * kanaly)
        return dane, "RGBA" if kanaly == 4 else "RGB", szer, wys, wiersz


class Okno(_Obiekt):
    """Okno z Wnck."""
    __slots__ = ()

    def get_window_type(self) -> int:
        return F.wnck_window_get_window_type(self.p)

    def get_geometry(self) -> Tuple[int, int, int, int]:
        g = [c_int() for _ in range(4)]
        F.wnck_window_get_geometry(self.p, *[byref(v) for v in g])
        return g[0].value, g[1].value, g[2].value, g[3].value

    def get_xid(self) -> int:
        return F.wnck_window_get_xid(self.p)

    def get_name(self) -> str:
        return _tekst(F.wnck_window_get_name(self.p))

    def get_class_group_name(self) -> str:
        return _tekst(F.wnck_window_get_class_group_name(self.p))

    def get_class_instance_name(self) -> str:
        return _tekst(F.wnck_window_get_class_instance_name(self.p))

    def get_pid(self) -> int:
        return F.wnck_window_get_pid(self.p)

    def is_active(self) -> bool:
        return bool(F.wnck_window_is_active(self.p))

    def is_minimized(self) -> bool:
        return bool(F.wnck_window_is_minimized(self.p))

    def activate(self, czas: int) -> None:
        F.wnck_window_activate(self.p, czas)

    def unminimize(self, czas: int) -> None:
        F.wnck_window_unminimize(self.p, czas)

    def close(self, czas: int) -> None:
        F.wnck_window_close(self.p, czas)


class Okna:
    """Okna ekranu, który otworzył `Ekran` (Wnck), i AT-SPI ich programów."""

    def __init__(self) -> None:
        F.wczytaj(OKNA)
        self._ekran = F.wnck_screen_get_default()
        if not self._ekran:
            raise BladBiblioteki("Wnck nie widzi ekranu (Wnck sees no screen)")

    def odswiez(self) -> None:
        """Zdarzenia X czekające w GLib (Wnck zna nowe okna, tytuły i fokus tylko z nich), potem pełny odczyt."""
        for _ in range(500):
            if not F.g_main_context_iteration(None, 0):
                break
        F.wnck_screen_force_update(self._ekran)

    def lista(self) -> List[Okno]:
        """Okna programów od najniżej położonego."""
        wynik, p = [], F.wnck_screen_get_windows_stacked(self._ekran)
        while p:
            wezel = _GList.from_address(p)
            w = Okno(wezel.dane, dodaj=True)
            if w.get_window_type() in (NORMALNE, DIALOG, NARZEDZIOWE):
                wynik.append(w)
            p = wezel.nast
        return wynik

    def aktywne(self) -> Optional[Okno]:
        p = F.wnck_screen_get_active_window(self._ekran)
        return Okno(p, dodaj=True) if p else None


class Element(_Obiekt):
    """Element drzewa dostępności (AtspiAccessible)."""
    __slots__ = ()

    def get_child_count(self) -> int:
        return _z_bledem(F.atspi_accessible_get_child_count, self.p)

    def get_child_at_index(self, i: int) -> Optional["Element"]:
        p = _z_bledem(F.atspi_accessible_get_child_at_index, self.p, i)
        return Element(p) if p else None

    def get_parent(self) -> Optional["Element"]:
        p = _z_bledem(F.atspi_accessible_get_parent, self.p)
        return Element(p) if p else None

    def get_process_id(self) -> int:
        return _z_bledem(F.atspi_accessible_get_process_id, self.p)

    def get_role_name(self) -> str:
        return _napis(_z_bledem(F.atspi_accessible_get_role_name, self.p))

    def get_name(self) -> str:
        return _napis(_z_bledem(F.atspi_accessible_get_name, self.p))

    def get_attributes(self) -> Dict[str, str]:
        tab = _z_bledem(F.atspi_accessible_get_attributes, self.p)
        if not tab:
            return {}
        ile = c_uint()
        klucze = F.g_hash_table_get_keys_as_array(tab, byref(ile))
        try:
            wynik = {}
            for k in (c_void_p * ile.value).from_address(klucze) if klucze else ():
                v = F.g_hash_table_lookup(tab, k)
                wynik[_tekst(string_at(k))] = _tekst(string_at(v)) if v else ""
            return wynik
        finally:
            F.g_free(klucze)
            F.g_hash_table_unref(tab)

    def stany(self) -> set:
        p = F.atspi_accessible_get_state_set(self.p)
        if not p:
            return {"defunct"}
        ss = _Obiekt(p)
        return {n for n, nr in STANY.items() if F.atspi_state_set_contains(ss.p, nr)}

    def ramka(self) -> Tuple[int, int, int, int]:
        """(x, y, szerokość, wysokość) na ekranie."""
        p = _z_bledem(F.atspi_component_get_extents, self.p, EKRANU)
        if not p:
            return 0, 0, 0, 0
        r = _Prostokat.from_address(p)
        wynik = r.x, r.y, r.width, r.height
        F.g_free(p)
        return wynik

    def w_punkcie(self, x: int, y: int) -> Optional["Element"]:
        p = _z_bledem(F.atspi_component_get_accessible_at_point, self.p, x, y, EKRANU)
        return Element(p) if p else None

    def tekst(self, n: int) -> str:
        """Najwyżej `n` pierwszych znaków treści; "" bez interfejsu tekstu."""
        p = F.atspi_accessible_get_text_iface(self.p)
        if not p:
            return ""
        t = _Obiekt(p)
        ile = _z_bledem(F.atspi_text_get_character_count, t.p)
        return _napis(_z_bledem(F.atspi_text_get_text, t.p, 0, min(ile, n))) if ile > 0 else ""

    def wartosc(self) -> Optional[float]:
        p = F.atspi_accessible_get_value_iface(self.p)
        if not p:
            return None
        v = _Obiekt(p)
        return _z_bledem(F.atspi_value_get_current_value, v.p)


def programy() -> Element:
    """Korzeń AT-SPI: jego dzieci to programy."""
    p = F.atspi_get_desktop(0)
    if not p:
        raise BladBiblioteki("AT-SPI nie działa (AT-SPI is not running)")
    return Element(p)


def sprawdz_zaleznosci() -> str:
    """Czego brakuje silnikowi w tym Pythonie i systemie ("" = niczego); ekranu nie otwiera."""
    try:
        import PIL.Image  # noqa: F401
        F.wczytaj(GDK)
        F.wczytaj(OKNA)
        otworz("libX11.so.6")
        otworz("libXtst.so.6")
    except (ImportError, BladBiblioteki) as e:
        return str(e)
    return ""


def wlacz_dostepnosc() -> None:
    """org.a11y.Status IsEnabled = true: Qt, Firefox i Chromium budują drzewo AT-SPI dopiero po tym sygnale (jak przy
    włączonym czytniku ekranu)."""
    F.wczytaj(GIO)
    sesja = _Obiekt(_z_bledem(F.g_bus_get_sync, 2, None))
    parametry = _z_bledem(F.g_variant_parse, None, b"('org.a11y.Status', 'IsEnabled', <true>)", None, None)
    try:
        odp = _z_bledem(F.g_dbus_connection_call_sync, sesja.p, b"org.a11y.Bus", b"/org/a11y/bus",
                        b"org.freedesktop.DBus.Properties", b"Set", parametry, None, 0, 2000, None)
        if odp:
            F.g_variant_unref(odp)
    finally:
        F.g_variant_unref(parametry)


if __name__ == "__main__":
    sys.exit(sprawdz_zaleznosci() or None)
