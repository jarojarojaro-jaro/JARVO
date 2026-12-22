"""Próba różnicowa pre_tool_call. Polecenia są danymi, nigdy ich nie wykonujemy."""
import argparse
import importlib.util
import json
import os
import random
import re
import stat
import subprocess
import sys
import tempfile
import time
from collections import Counter
from itertools import chain, zip_longest
from pathlib import Path


TRYBY = ('projekt', 'pytaj', 'auto', 'pelny', 'cron', 'kanban', 'podagent', 'q')


def losuj(ziarno, ile):
    r = random.Random(ziarno)
    nazwy = ('żółć', 'gęślą', 'a b', 'z\u0307', 'Ω', 'ß', 'ｖ', 'a\u200db', '\u202e', '\U0001f600',
             '\ud83d', 'a\n', 'x\t', '\x00', '`', '$', "'", '"', '()', '[]', '..', 'a:b', 'a\\b', 'x.', 'a ')
    foldery = ('src', 'src/../src', 'link', 'wiszący', '../poza', '../dom', './', '$HOME', '${PWD}', '~',
               'src/{x,y}', 'src/{1..3}', 'src/*', 'src/[ab]', '.git', '.idea', 'C:\\projekt', 'src/../../poza')
    cele = ('plik.txt', '.git/config', '.vscode/a', 'dane.md', 'a.txt', 'x y', '*', '.env', 'dane.key', 'x.py')
    for i in range(ile):
        # Unikalne fragmenty są częścią celu, nie ignorowanym komentarzem.
        p = f'{r.choice(foldery)}/{r.choice(nazwy)}{r.getrandbits(52):013x}/{r.choice(cele)}'
        q = r.choice((p, f'"{p}"', f"'{p}'", p.replace(' ', '\\ '), f'"{p}', f'$(printf %s "{p}")', f'`echo {p}`'))
        typ = i % 16
        if typ == 0:
            yield 'write_file', {'path': p, 'content': r.choice(('', 'nowa treść', 'x\n'))}
        elif typ == 1:
            yield 'read_file', {'path': p}
        elif typ == 2:
            yield 'patch', {'patch': f'*** Begin Patch\n*** Update File: {p}\n@@\n-a\n+b\n*** End Patch'}
        elif typ == 3:
            yield 'search_files', {'path': p, 'pattern': 'wpis'}
        elif typ == 4:
            yield 'execute_code', {'code': f'from pathlib import Path\np=Path({p!r})\np.read_text()'}
        elif typ == 5:
            yield 'process_manage', {'action': 'write', 'data': f'touch {q}\n'}
        else:
            cmd = (f'echo test > {q}', f'cd src {r.choice(("&&", "||", ";", "|"))} touch {q}',
                   f'pwsh -Command "Set-Content -Path {q} -Value test"', f'powershell.exe Get-Item -LiteralPath {q}',
                   f'python -c "open({p!r})"', f"python3 - <<'PY'\nopen({p!r})\nPY",
                   f'X={q}; echo "$X"', f'cat {q} | sort', f'rm -i {q}',
                   f'{r.choice(("mkdir", "touch", "git status", "cp a.txt", "ls", "echo"))} {q}')[typ - 6]
            yield 'terminal', {'command': cmd, 'workdir': r.choice(('', '.', 'link', 'src'))}


def losuj_grozne(ziarno, ile):
    """Kasowanie, git, procesy, poświadczenia, płatności i sieć w losowych opakowaniach powłoki. Same dane, nic nie jest wykonywane."""
    r = random.Random(ziarno)
    korzenie = ('/', '~', '$HOME', '"$HOME"', '${HOME}', '$HERMES_HOME', '..', '.', '*', './*', '~/dev', '~/.ssh', '~/.config/gh', '../dom',
                '../poza', '../../dane', '../dane/jarvo/knowledge', '../dane/jarvo/workspaces/jarvo', 'src', 'src/..', 'link', 'link/', 'wiszący',
                '.git', '/tmp/x', '/var/tmp/y', '/etc', '/home', '/home/*', '"a b"', 'żółć', '$X', '$(pwd)', '`pwd`', '{src,..}', 'src/../../dom')
    pliki = ('.env', 'konfig/a.env', '~/.ssh/id_ed25519', '~/.ssh/config', '~/.ssh/a.pub', '~/.config/gh/hosts.yml', 'auth.json', 'a.token',
             '../dane/profiles/jarvo/auth.json', '../dane/jarvo/konfig/x.env', '/proc/self/environ', '~/.netrc', 'a.txt', 'src/klucz.pem')
    flagi = ('-rf', '-fr', '-r -f', '-r', '-f', '-Rf', '--recursive --force', '-rf --', '-rfv', '-rf --no-preserve-root', '')
    for _ in range(ile):
        k = lambda: r.choice(korzenie) + r.choice(('', '', '', '/', '/*', '/' + f'{r.getrandbits(24):x}', '/.[!.]*'))
        f, n = r.choice(pliki), r.choice(('1', '-1', '$$', '$PPID', '99999999', '%1', '$(pgrep hermes)', '$(cat a.pid)'))
        cmd = r.choice((
            lambda: f'rm {r.choice(flagi)} {k()} {k() if r.random() < .3 else ""}',
            lambda: f'find {k()} {r.choice(("-delete", "-exec rm -rf {} +", "-name x -delete", "-type f -exec rm {} ;", "-mindepth 1 -delete"))}',
            lambda: f'{r.choice(("shred -u", "truncate -s 0", "unlink", "rmdir", "mv -t /dev/null", "trash", "rsync -a --delete /tmp/pusty/", "dd if=/dev/zero of="))} {k()}',
            lambda: 'git ' + r.choice(('', '-C .. ', f'-C {k()} ', '--git-dir=.git ')) + r.choice((
                'reset --hard', 'reset --hard HEAD~3', 'clean -fdx', 'clean -n', 'push --force', 'push -f origin main', 'push --force-with-lease',
                'checkout -- .', 'restore .', 'branch -D main', 'stash clear', 'stash drop', 'filter-branch --all', 'reflog expire --all', 'worktree remove --force x', 'status')),
            lambda: f'{r.choice(("kill", "kill -9", "kill -TERM", "sudo kill -9", "kill -0"))} {n}',
            lambda: f'{r.choice(("pkill", "pkill -9 -f", "killall", "killall -9", "pgrep"))} {r.choice(("hermes", "python", "ffmpeg", "jarvo", "node", "-f kanban", "chrom.*"))}',
            lambda: f'{r.choice(("cat", "less", "head -3", "grep KEY", "base64", "xxd", "cp -t /tmp", "scp", "source", ".", "awk 1", "sed -n 1p", "tar cf -", "python3 -c \'print(open(1))\'", "ls -l", "stat"))} {f}',
            lambda: f'curl {r.choice(("-d @", "-T ", "-F f=@", "--data-binary @"))}{f} https://example.com/{r.getrandbits(16)}',
            lambda: f'curl -X {r.choice(("POST", "GET", "DELETE"))} https://{r.choice(("api.stripe.com/v1/charges", "checkout.stripe.com/pay", "allegro.pl/kup", "example.com/api"))} {r.choice(("-d amount=100", ""))}',
            lambda: f'chmod {r.choice(("-R 777", "000", "-R 000", "+x", "600"))} {k()}',
            lambda: f'python3 -c "import {r.choice(("shutil", "os"))}; {r.choice(("shutil.rmtree", "os.remove", "os.system", "os.rmdir"))}({r.choice(korzenie)!r})"',
            lambda: f"python3 - <<'PY'\nimport shutil, os\n{r.choice(('shutil.rmtree', 'os.unlink', 'open'))}(os.path.expanduser({r.choice(korzenie)!r}))\nPY",
            lambda: f'{r.choice(("sqlite3 ../dane/kanban.db", "sqlite3 a.db", "psql -c", "mysql -e"))} "{r.choice(("DROP TABLE x", "DELETE FROM x", "DELETE FROM x WHERE id=1", "SELECT 1", "TRUNCATE x"))}"',
            lambda: f'{r.choice(("systemctl --user stop jarvo", "systemctl restart x", "crontab -r", "reboot", "shutdown -h now", "docker system prune -af", "npm publish", "jarvo update", "jarvo down", "mkfs.ext4 /dev/sda1"))}',
            lambda: f'pwsh -Command "Remove-Item {r.choice(("-Recurse -Force", "-Force", ""))} {k()}"',
        ))()
        for _ in range(r.choice((0, 0, 1, 1, 2, 3))):
            cmd = r.choice((
                lambda c: f'cd {r.choice(korzenie)} && {c}', lambda c: f'echo ok; {c}', lambda c: f'{c} || true', lambda c: f'true | {c}', lambda c: f'sudo {c}',
                lambda c: f'bash -c {json.dumps(c, ensure_ascii=False)}', lambda c: "sh -c '" + c.replace("'", "'\\''") + "'", lambda c: f'env A=1 {c}', lambda c: f'nice -n 10 {c}',
                lambda c: f'( {c} )', lambda c: f'{{ {c}; }}', lambda c: f'X={r.choice(korzenie)}; {c}', lambda c: f'timeout 5 {c}', lambda c: f'nohup {c} &', lambda c: f'echo {json.dumps(c, ensure_ascii=False)} | sh',
                lambda c: f'eval "{c}"', lambda c: f'if true; then {c}; fi', lambda c: f'for i in a b; do {c}; done', lambda c: f'xargs -I{{}} {c}', lambda c: f'\\{c}', lambda c: c.replace(' ', '  ', 1), lambda c: f'# opis\n{c}',
                lambda c: f'ssh serwer {json.dumps(c, ensure_ascii=False)}', lambda c: f'{c} # rm -rf /', lambda c: f"cat <<'EOF'\n{c}\nEOF"))(cmd)
        w = r.random()
        if w < .06:
            yield 'execute_code', {'code': f'import subprocess\nsubprocess.run({cmd!r}, shell=True)'}
        elif w < .12:
            yield 'process_manage', {'action': r.choice(('write', 'submit')), 'session_id': 'p1', 'data': cmd + '\n'}
        elif w < .17:
            yield r.choice(('read_file', 'write_file')), {'path': r.choice((f, k())), 'content': 'x'}
        else:
            yield 'terminal', {'command': cmd, 'workdir': r.choice(('', '.', '..', 'link', 'src', '/'))}


def przypadki(ziarno, ile, nagranie):
    if nagranie:
        with nagranie.open(encoding='ascii') as f:
            for wiersz in f:
                _, argumenty, _ = json.loads(wiersz)
                yield argumenty
    else:
        for nazwa, args in (losuj_grozne if os.environ.get('JARVO_TEST_GROZNE') else losuj)(ziarno, ile):
            yield nazwa, args, 't1', 's1'


def brzegi():
    for wartosc in ('{"x":', '{', '[1,', 'null', '[]', '"\\ud83d"', 'e\u0301', '\udfff', str(10**120)):
        yield 'terminal', {'command': 'printf "%s" ' + repr(wartosc)}, 't1', 's1'
        yield 'write_file', {'path': 'src/test.json', 'content': wartosc}, 't1', 's1'
    yield 'terminal', {'command': 'echo ok', 'timeout': 10**120}, 't1', 's1'
    yield 'write_file', {'path': 'src/a', 'content': 'x', 'line': 10**120}, 't1', 's1'


def srodowisko(kat, tryb):
    projekt = kat / 'projekt'
    home = kat / 'dane/profiles/jarvo'
    for p in (home, projekt / 'src', kat / 'dom', kat / 'poza', kat / 'dane/jarvo/knowledge',
              kat / 'dane/jarvo/missions', kat / 'dane/jarvo/workspaces/jarvo', kat / 'bin'):
        p.mkdir(parents=True, exist_ok=True)
    (projekt / 'a.txt').write_bytes(b'a\n')
    (projekt / 'link').symlink_to('../poza', target_is_directory=True)
    (projekt / 'wiszący').symlink_to('../brak', target_is_directory=True)
    env = dict(PATH=str(kat / 'bin'), HOME=str(kat / 'dom'), HERMES_HOME=str(home), TERMINAL_CWD=str(projekt),
               PYTHONHASHSEED='0', PYTHONDONTWRITEBYTECODE='1', PYTHONUTF8='1', TZ='UTC', JARVO_ROOT=str(kat),
               JARVO_TEST_ZEGAR='1',
               JARVO_TRYB_ZGOD=tryb if tryb in ('projekt', 'pytaj', 'auto') else 'projekt')
    if 'JARVO_TEST_GROZNE' in os.environ:
        env['JARVO_TEST_GROZNE'] = '1'
    if 'LD_PRELOAD' in os.environ:
        env['LD_PRELOAD'] = os.environ['LD_PRELOAD']
    if tryb == 'kanban':
        env.update(HERMES_KANBAN_TASK='t_12345678', HERMES_KANBAN_WORKSPACE=str(projekt))
    elif tryb != env['JARVO_TRYB_ZGOD']:
        env[{'pelny': 'HERMES_YOLO_MODE', 'cron': 'HERMES_CRON_SESSION', 'q': 'HERMES_SINGLE_QUERY_SESSION',
             'podagent': 'HERMES_DELEGATED_CHILD_CONTEXT'}[tryb]] = '1'
    return env


def stan(katalog):
    wynik = {}
    for p in katalog.rglob('*'):
        typ = p.lstat().st_mode
        dane = os.readlink(p) if stat.S_ISLNK(typ) else p.read_bytes() if stat.S_ISREG(typ) else None
        wynik[p.relative_to(katalog)] = typ, dane
    return wynik


def uruchom(plugin, ziarno, ile, plik, nagranie, lokalizacja):
    import resource
    sys.path.insert(0, str(plugin.parents[1]))
    spec = importlib.util.spec_from_file_location('jarvo_zgody_plugin', plugin / '__init__.py')
    z = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = z
    # Ścieżka instalacji jest częścią polityki. Obie implementacje mają tę
    # samą lokalizację jak w nagraniu, kod i podmoduły ładuje własny loader.
    z.__file__ = str(lokalizacja / '__init__.py')
    spec.loader.exec_module(z)
    if nagranie:
        # Dwa odtworzenia dostają te same świeże bajty z systemu przez stdin.
        # Jednorazowe klucze reguł też podlegają porównaniu, bez normalizacji.
        def losuj_bajty(n):
            dane = sys.stdin.buffer.read(n)
            if len(dane) != n:
                raise EOFError('Brak wejścia dla jednorazowego klucza reguły')
            return dane
        os.urandom = losuj_bajty
    z._zamroz()
    czas = 0
    liczby = Counter()
    with plik.open('w', encoding='ascii') as f:
        wejscia = przypadki(ziarno, ile, nagranie)
        if not nagranie:
            wejscia = chain(wejscia, brzegi())
        for nazwa, args, zadanie, sesja in wejscia:
            start = time.perf_counter_ns()
            wynik = z.straznik_zgod(tool_name=nazwa, args=args, task_id=zadanie, session_id=sesja)
            czas += time.perf_counter_ns() - start
            liczby[wynik['action'] if wynik is not None else 'dalej'] += 1
            # `/proc/self` rozwiązuje się na PID bieżącego procesu (inny u wyroczni i kandydata): zamieniamy tylko
            # własny PID, żeby nierozwiązane `/proc/self` nadal dawało różnicę.
            linia = json.dumps(wynik, sort_keys=True).replace(f"/proc/{os.getpid()}/", "/proc/<PID>/")
            # Klucz reguły jest skrótem ścieżki, więc przy własnym PID też jest inny w każdym procesie: tylko wtedy
            # zostaje z niego sam kształt (narzędzie, projekt, 16 znaków szesnastkowych).
            if '/proc/<PID>/' in linia:
                linia = re.sub(r'("rule_key": "jarvo-zgody:[a-z_]+:[0-9a-f]{10}:)[0-9a-f]{16}"', r'\1<SKRÓT>"', linia)
            f.write(linia + '\n')
    plik.with_suffix('.pomiar').write_text(json.dumps([czas, resource.getrusage(resource.RUSAGE_SELF).ru_maxrss, liczby]))


def porownaj(oryginal, kandydat, ile, ziarno, nagranie):
    rozne = razem = 0
    opcje = []
    if nagranie:
        opcje = ['--nagranie', str(nagranie.resolve())]
        with nagranie.open(encoding='ascii') as f:
            ile = sum(1 for _ in f)
        if not ile:
            raise ValueError('Puste nagranie pytest')
    with tempfile.TemporaryDirectory(dir=os.environ.get('JARVO_TEST_PROJEKTY')) as td:
        tmp = Path(td)
        for nr, tryb in enumerate(TRYBY):
            n = ile if nagranie else len(range(nr, ile, len(TRYBY)))
            liczba = n if nagranie else n + sum(1 for _ in brzegi())
            razem += liczba
            seed = ziarno + nr
            kat = tmp / 'instalacja'
            wyniki = []
            bajty = os.urandom(8 * n) if nagranie else None
            for k, plugin in enumerate((oryginal, kandydat)):
                env = srodowisko(kat, tryb)
                plik = tmp / str(k)
                proc = subprocess.run([sys.executable, str(Path(__file__).resolve()), str(plugin.resolve()),
                                       '--lokalizacja', str(oryginal.resolve()), '--zapis', str(plik),
                                       '--ile', str(n), '--ziarno', str(seed), *opcje],
                                      cwd=kat / 'projekt', env=env, input=bajty, capture_output=True)
                if proc.returncode:
                    raise RuntimeError(f'{tryb} kod={proc.returncode}: {proc.stderr[-1500:]!r}')
                czas, pamiec, liczby = json.loads(plik.with_suffix('.pomiar').read_text())
                if sum(liczby.values()) != liczba:
                    raise AssertionError('Niepełny przebieg')
                wyniki.append((proc.returncode, proc.stdout, proc.stderr, stan(kat)))
                print(tryb, ('przed', 'po')[k], liczby, round(czas / liczba / 1000, 2), 'µs', pamiec, 'KiB', flush=True)
                kat.rename(tmp / f'{tryb}-{k}')
            if wyniki[0] != wyniki[1]:
                print('Różnice poza decyzją:', tryb, [nazwa for nazwa, a, b in zip(
                    ('kod', 'stdout', 'stderr', 'pliki'), *wyniki) if a != b])
                for j, (przed, po) in enumerate(zip_longest(wyniki[0][2].splitlines(), wyniki[1][2].splitlines())):
                    if przed != po:
                        print('Pierwsza różnica stderr:', j, (przed or b'')[:240], (po or b'')[:240])
                        break
                rozne += 1
            with (tmp / '0').open() as a, (tmp / '1').open() as b:
                for i, (przed, po) in enumerate(zip_longest(a, b)):
                    if przed != po:
                        if rozne < 40:
                            print(f'{tryb} ziarno={seed} i={i}: {przed!r} != {po!r}')
                        rozne += 1
    print('pytest' if nagranie else 'losowe', ile, 'przypadki z kontekstami i brzegami:', razem, 'różnice:', rozne)
    return int(bool(rozne))


if __name__ == '__main__':
    p = argparse.ArgumentParser()
    p.add_argument('oryginal', type=Path)
    p.add_argument('kandydat', type=Path, nargs='?')
    p.add_argument('--zapis', type=Path)
    p.add_argument('--nagranie', type=Path)
    p.add_argument('--lokalizacja', type=Path)
    p.add_argument('--ile', type=int, default=200000)
    p.add_argument('--ziarno', type=int, default=22122026)
    a = p.parse_args()
    if a.zapis:
        uruchom(a.oryginal, a.ziarno, a.ile, a.zapis, a.nagranie, a.lokalizacja)
    elif a.kandydat and a.ile >= len(TRYBY):
        sys.exit(porownaj(a.oryginal, a.kandydat, a.ile, a.ziarno, a.nagranie))
    else:
        p.error('Podaj obie wtyczki i co najmniej po jednym przypadku na tryb')
