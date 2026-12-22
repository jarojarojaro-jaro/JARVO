#!/usr/bin/env python3
"""Cienki styk PIL (Pillow) dla natywnego swiat.rs: odczyt/resize robot-front.png i zapis WebP.

Protokół: linie JSON na stdin (op: stan/robot/save/koniec); przy save surowe RGBA tuż za linią;
odpowiedź na stdout: "ok\\n" (przy robot dodatkowo surowe RGBA) albo "blad\\tTyp\\ttekst\\n".
"""
import json
import sys

o = sys.stdout.buffer
try:
    from PIL import Image
except Exception as e:
    n = type(e)
    typ = n.__name__ if n.__module__ == "builtins" else n.__module__ + "." + n.__name__
    o.write(("blad\t%s\t%s\n" % (typ, e)).encode())
    raise SystemExit(1)

i = sys.stdin.buffer
for linia in iter(i.readline, b""):
    try:
        c = json.loads(linia)
        if c["op"] == "koniec":
            break
        if c["op"] == "robot":
            d = Image.open(c["src"]).convert("RGBA").resize((56, 91), Image.BOX).tobytes()
            o.write(b"ok\n" + d)
        elif c["op"] == "save":
            w, h = c["w"], c["h"]
            d = i.read(w * h * 4)
            if len(d) != w * h * 4:
                raise EOFError("krótkie dane RGBA")
            Image.frombytes("RGBA", (w, h), d).save(c["dst"], format="WEBP", lossless=True, quality=100, method=6)
            o.write(b"ok\n")
        else:
            o.write(b"ok\n")
    except Exception as e:
        n = type(e)
        typ = n.__name__ if n.__module__ == "builtins" else n.__module__ + "." + n.__name__
        o.write(("blad\t%s\t%s\n" % (typ, e)).encode())
    o.flush()
