"""`python -m sonic serve` runs the service; `python -m sonic compare-plex` checks it;
`python -m sonic requeue-unreadable-levels` queues tracks whose loudness was mismeasured;
`python -m sonic fill-lyrics` finds lyrics on LRCLIB for every song with none (`fill`);
`python -m sonic scan-damage` reads every file for stretches of zeros (`damage`);
`python -m sonic keys create|list|revoke` manages the music API's keys (`keys`)."""

from __future__ import annotations

import argparse
import logging
import threading

from .config import Config


def main() -> None:
    parser = argparse.ArgumentParser(prog="sonic")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("serve", help="sync, analyse and answer, forever")
    compare = commands.add_parser("compare-plex", help="how close our vectors are to the ones Plex stored")
    compare.add_argument("--plex-db", required=True, help="com.plexapp.plugins.library.db")
    compare.add_argument("--analysis", required=True, nargs="+", help="'Music Analysis <n>' directories")
    compare.add_argument("--plex-root", default="/media", help="Plex's path for the media root")
    compare.add_argument("--local-root", required=True, help="the same root here")
    commands.add_parser(
        "requeue-unreadable-levels",
        help="analyse again every track whose stored loudness is not all numbers; "
             "the running service takes them up on its next pass, or at once if restarted",
    )
    fill = commands.add_parser("fill-lyrics", help="LRCLIB's lyrics for every song with none, as .lrc files")
    fill.add_argument("--limit", type=int, help="ask about at most this many recordings")
    fill.add_argument("--delay", type=float, default=1.0, help="seconds between LRCLIB requests")
    commands.add_parser("scan-damage", help="read every file for a megabyte or more of zeros in its audio")
    keys = commands.add_parser("keys", help="the music API's keys")
    keys.add_argument("action", choices=["create", "list", "revoke"])
    keys.add_argument("--name", help="what the key is for (create)")
    keys.add_argument("--scopes", default="read", help="comma-separated: read, play, library, get, admin")
    keys.add_argument("--kind", default="integration", help="integration, mcp or admin")
    keys.add_argument("--id", help="the key to revoke")
    args = parser.parse_args()

    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(name)s %(levelname)s %(message)s")
    config = Config()

    if args.command == "keys":
        from .keys import KeyStore

        store = KeyStore(config.data_dir / "keys.db")
        if args.action == "create":
            key, token = store.create(args.name or "", args.scopes, kind=args.kind)
            print(f"{key.id}  {key.name}  [{', '.join(sorted(key.scopes))}]\n{token}")
        elif args.action == "list":
            for key in store.all():
                print(f"{key.id}  {key.name}  [{', '.join(sorted(key.scopes))}]  {key.kind}")
        else:
            print("revoked" if store.revoke(args.id or "") else "no such key")
        return
    if args.command == "serve":
        from .app import serve
        from .service import Service

        import os

        service = Service(config)
        if os.environ.get("SONIC_ANALYSE", "1") == "0":
            # A second copy beside the real one (a trial on another port): reads the library,
            # analyses nothing.
            threading.Thread(target=service.sync, name="sync", daemon=True).start()
        else:
            threading.Thread(target=service.run_forever, name="analysis", daemon=True).start()
            threading.Thread(target=service.backfill_voices, name="voices", daemon=True).start()
        serve(service, config)
    elif args.command == "compare-plex":
        from .plexcheck import report

        report(config, args.plex_db, args.analysis, args.plex_root, args.local_root)
    elif args.command == "requeue-unreadable-levels":
        from .store import Store

        print(f"{Store(config.database).requeue_unreadable_levels()} tracks queued to be analysed again")
    elif args.command == "fill-lyrics":
        from .fill import run

        print(run(config, limit=args.limit, delay=args.delay))
    elif args.command == "scan-damage":
        from .damage import run as scan

        print(scan(config))


if __name__ == "__main__":
    main()
