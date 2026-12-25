"""Wcześniejsze tury rozmowy w historii Hermesa: historia.py '[{"ty": …, "jarvo": …}]' wypisuje identyfikator sesji."""
import json
import sys
import time
import uuid

from hermes_state import SessionDB

sesja = "egzamin-" + uuid.uuid4().hex[:12]
db = SessionDB()
db.create_session(sesja, "cli")
tury = json.loads(sys.argv[1])
t = time.time() - 600 * len(tury)
for i, tura in enumerate(tury):
    db.append_message(sesja, "user", tura["ty"], timestamp=t + 600 * i)
    db.append_message(sesja, "assistant", tura["jarvo"], timestamp=t + 600 * i + 300, finish_reason="stop")
print(sesja)
