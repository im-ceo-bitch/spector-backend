#!/usr/bin/env python3
"""Generate a development-only configuration; never overwrite an existing file."""
import json
import os
import secrets
import uuid
from pathlib import Path

path = Path(".env")
password = secrets.token_urlsafe(32)
token = secrets.token_urlsafe(32)
credentials = json.dumps([{"tenant_id": str(uuid.uuid4()), "token": token, "scope": "read_write"}], separators=(",", ":"))
fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
with os.fdopen(fd, "w") as file:
    file.write(f"POSTGRES_PASSWORD={password}\nSPECTOR_API_KEYS_JSON='{credentials}'\n")
print("Created .env (development only). Read the integration token from that file; never commit it.")
