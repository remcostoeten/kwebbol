"""Creates a message database with made-up chats, in the schema of this checkout."""

import random
import re
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

WORDS = (
    "hello there this is a longer message about dinner plans tomorrow evening maybe 😀 "
    "kom je ook gezellig mee met de trein naar het strand"
).split()


def schema(source: Path) -> tuple[str, list[str]]:
    text = source.read_text()
    found = re.search(r'const SCHEMA: &str = "(.*?)";', text, re.S)
    if not found:
        sys.exit(f"no SCHEMA in {source}, update seed.py")
    return found[1], re.findall(r'"(ALTER TABLE[^"]+)"', text)


def picture(size: str, hue: int) -> bytes:
    command = ["ffmpeg", "-v", "quiet", "-f", "lavfi", "-i", f"testsrc2=size={size}:rate=1,hue=h={hue}"]
    return subprocess.run([*command, "-frames:v", "1", "-f", "mjpeg", "-"], capture_output=True, check=True).stdout


def main() -> None:
    source, database, media = (Path(argument) for argument in sys.argv[1:4])
    tables, migrations = schema(source)
    media.mkdir(parents=True, exist_ok=True)
    photos = []
    for ix in range(4):
        path = media / f"photo-{ix}.jpg"
        path.write_bytes(picture("2400x1800", ix * 80))
        photos.append(str(path))
    thumb = picture("96x72", 0)

    db = sqlite3.connect(database)
    db.executescript(tables)
    for migration in migrations:
        db.execute(migration)
    random.seed(1)
    now = int(time.time())
    db.executemany("INSERT INTO meta VALUES (?, ?)", [("linked", "1"), ("me_jid", "31600000000@s.whatsapp.net")])
    for chat in range(60):
        group = chat % 4 == 0
        jid = f"1203{chat:08d}@g.us" if group else f"316{chat:08d}@s.whatsapp.net"
        last = now - chat * 3000
        db.execute(
            "INSERT INTO chats (jid, name, is_group, pinned, unread, last_ts) VALUES (?, ?, ?, ?, ?, ?)",
            (jid, f"Contact {chat}", group, chat < 3, int(chat % 7 == 0), last),
        )
        count = 2000 if chat < 3 else 60
        for ix in range(count):
            photo = ix % 12 == 0
            db.execute(
                "INSERT INTO messages (chat, wire_id, sender, sender_name, from_me, ts, text, media, dl_path, dl_key,"
                " dl_sha, width, height, thumb, local_path) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                (
                    jid,
                    f"W{chat}-{ix}",
                    f"3169{ix % 5:08d}@s.whatsapp.net",
                    f"Member {ix % 5}",
                    ix % 3 == 0,
                    last - (count - ix) * 97,
                    "" if photo else " ".join(random.choices(WORDS, k=random.randint(1, 30))),
                    "photo" if photo else "",
                    "/none" if photo else None,
                    b"k" * 32 if photo else None,
                    b"s" * 32 if photo else None,
                    2400,
                    1800,
                    thumb if photo else None,
                    photos[ix // 12 % 4] if photo else None,
                ),
            )
    db.commit()


main()
