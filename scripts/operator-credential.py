#!/usr/bin/env python3
"""Create a new digest registry entry and a separate bearer secret, no stdout secret."""
import argparse
import hashlib
import json
import os
import pathlib
import secrets
import uuid


def create_private(path, data):
    fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    with os.fdopen(fd, "w") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tenant", required=True, type=uuid.UUID)
    parser.add_argument("--scope", choices=("read_only", "read_write"), default="read_only")
    parser.add_argument("--registry", required=True, type=pathlib.Path)
    parser.add_argument("--client-secret", required=True, type=pathlib.Path)
    args = parser.parse_args()
    if args.tenant.int == 0:
        parser.error("tenant must be nonzero")
    if args.registry.resolve() == args.client_secret.resolve():
        parser.error("registry and client secret must be separate files")
    for path in (args.registry, args.client_secret):
        if path.exists() or path.is_symlink() or not path.parent.is_dir():
            parser.error("output paths must be new files in existing private directories")
    token = secrets.token_urlsafe(32)
    digest = hashlib.sha256(token.encode("ascii")).hexdigest()
    create_private(args.client_secret, token + "\n")
    create_private(args.registry, json.dumps([{
        "tenant_id": str(args.tenant), "token_sha256": digest, "scope": args.scope,
    }], indent=2) + "\n")
    print("Created private digest registry and separate client secret. Never transfer the client secret to the server.")


if __name__ == "__main__":
    main()
