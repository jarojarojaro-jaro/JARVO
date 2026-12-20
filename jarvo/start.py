"""Launcher polecenia `jarvo` (docs/NATYWNIE.md, N01): `python -I -X utf8 <app>/jarvo/start.py <polecenie> ...`.

Tak wołają go `<root>\\bin\\jarvo.cmd` (Windows), `~/.local/bin/jarvo` (macOS, Linux), autostart nadzorcy i bootstrap.
Tryb izolowany (-I) pomija PYTHONPATH, PYTHONHOME i site-packages użytkownika, więc cudzy Python właściciela niczego
nie podmieni, ale nie dopisuje też katalogu skryptu do sys.path. Katalog kodu Jarva (rodzic katalogu jarvo/)
dopisujemy więc sami, na początek. -X utf8: wejście, wyjście i pliki w UTF-8 niezależnie od strony kodowej systemu.

Ścieżka kodu bez Path.resolve(): na Windows rozwinąłby krótką nazwę 8.3 (ASCII) do pełnej z polskimi znakami, a kod
Jarva w `<program>` ma ścieżkę ASCII (c1). Na Windows od pierwszej instrukcji NoDefaultCurrentDirectoryInExePath=1:
shutil.which i cmd.exe nie szukają programów w katalogu bieżącym (dziedziczą to procesy potomne).

Przed pierwszym importem pakietu moduł natywny jarvo_rdzen (rust/README.md): drzewo wersji z archiwum GitHuba go nie
ma, a jarvo.sciezki bez niego się nie importuje. Gdy pliku brak, `scripts/rdzen.py zapewnij` tego drzewa pobiera go
(albo buduje); tak przechodzi na wersję z Rustem także aktualizacja ze starej wersji, która uruchamia
`<nowa>/jarvo/start.py instaluj` bez wiedzy o module. Błąd = kod 1 przed importem, nic się nie przełącza.
"""
import os
import sys


def _rdzen(app: str) -> int:
    modul = "jarvo_rdzen.pyd" if os.name == "nt" else "jarvo_rdzen.abi3.so"
    if os.path.isfile(os.path.join(app, "jarvo", modul)):
        return 0
    import importlib.util
    spec = importlib.util.spec_from_file_location("jarvo_rdzen_dostawa", os.path.join(app, "scripts", "rdzen.py"))
    rdzen = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(rdzen)
    return rdzen.main(["zapewnij", "--app", app])


def _uruchom() -> int:
    if os.name == "nt":
        os.environ["NoDefaultCurrentDirectoryInExePath"] = "1"
    app = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    kod = _rdzen(app)
    if kod:
        return kod
    if app not in sys.path:
        sys.path.insert(0, app)
    from jarvo.cli import main
    return main(sys.argv[1:])


if __name__ == "__main__":
    sys.exit(_uruchom())
