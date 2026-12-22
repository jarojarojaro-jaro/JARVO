"""Launcher polecenia `jarvo` (docs/NATYWNIE.md, N01): `python -I -X utf8 <app>/jarvo/start.py <polecenie> ...`.

Tak wołają go `<root>\\bin\\jarvo.cmd` (Windows), `~/.local/bin/jarvo` (macOS, Linux), autostart nadzorcy i bootstrap.
Tryb izolowany (-I) pomija PYTHONPATH, PYTHONHOME i site-packages użytkownika, więc cudzy Python właściciela niczego
nie podmieni, ale nie dopisuje też katalogu skryptu do sys.path. Katalog kodu Jarva (rodzic katalogu jarvo/)
dopisujemy więc sami, na początek. -X utf8: wejście, wyjście i pliki w UTF-8 niezależnie od strony kodowej systemu.

Ścieżka kodu bez Path.resolve(): na Windows rozwinąłby krótką nazwę 8.3 (ASCII) do pełnej z polskimi znakami, a kod
Jarva w `<program>` ma ścieżkę ASCII (c1). Na Windows od pierwszej instrukcji NoDefaultCurrentDirectoryInExePath=1:
shutil.which i cmd.exe nie szukają programów w katalogu bieżącym (dziedziczą to procesy potomne).

W archiwum wydania (.jarvo-wersja) ten plik jest wejściem dla starszego `jarvo update`: sprawdza sumy binarki
i modułu wtyczek Hermesa, a instalację i diagnozę wykonuje binarka. W drzewie deweloperskim bez znacznika wersji
przed importem pakietu przygotowujemy moduł natywny jarvo_rdzen (rust/README.md).
"""
import os
import sys


def _dostawa(app: str):
    import importlib.util
    spec = importlib.util.spec_from_file_location("jarvo_rdzen_dostawa", os.path.join(app, "scripts", "rdzen.py"))
    rdzen = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(rdzen)
    return rdzen


def _uruchom() -> int:
    if os.name == "nt":
        os.environ["NoDefaultCurrentDirectoryInExePath"] = "1"
    app = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    if os.path.isfile(os.path.join(app, ".jarvo-wersja")):
        from pathlib import Path
        rdzen = _dostawa(app)
        try:
            exe = str(rdzen.program(Path(app)))
            if os.name == "nt":
                import subprocess
                return subprocess.call([exe, *sys.argv[1:]])
            os.execv(exe, [exe, *sys.argv[1:]])
        except (OSError, rdzen.BladRdzenia) as e:
            print(f"BŁĄD: {e}", file=sys.stderr)
            return 1
    modul = "jarvo_rdzen.pyd" if os.name == "nt" else "jarvo_rdzen.abi3.so"
    if not os.path.isfile(os.path.join(app, "jarvo", modul)):
        kod = _dostawa(app).main(["zapewnij", "--app", app])
        if kod:
            return kod
    if app not in sys.path:
        sys.path.insert(0, app)
    from jarvo.cli import main
    return main(sys.argv[1:])


if __name__ == "__main__":
    sys.exit(_uruchom())
