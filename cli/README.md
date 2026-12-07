# music-cli

The Music app in a terminal: a command line (`mcli now`, `mcli play ...`) and a full-screen app (`mcli tui`) for the
Music server (sonic's `/v2` API, the same one the iPhone and desktop apps use). It can also play music itself and show
up as a device the other apps can control.

The command is `mcli` (`music` is the desktop app's).

## Layout and who owns what

Built by four agents at once, one area each. Edit only your own files; for a change in someone else's, message them
(`wsx agent send --workspace music/<slug> primary "..."`).

| Area | Files | Owner (workspace) |
|---|---|---|
| Core: API client, models, config | `music_cli/api.py`, `models.py`, `config.py`, `tests/test_api*.py`, `tests/test_models*.py`, `tests/test_config*.py` | `music/cli-core` |
| Commands | `music_cli/cli.py`, `music_cli/commands/`, `tests/test_cli*.py` | `music/cli-commands` |
| Full-screen app | `music_cli/tui/`, `tests/test_tui*.py` | `music/cli-tui` |
| Player and device link | `music_cli/player/`, `tests/test_player*.py` | `music/cli-player` |
| This README, `pyproject.toml` | shared: append only, small edits | everyone |

`music_cli/api.py` and `models.py` hold the contract (method names, signatures, fields) everyone codes against.

## Running

```sh
cd cli
uv venv .venv && uv pip install -p .venv/bin/python -e '.[test]'
.venv/bin/pytest            # every test; none reach the real server
.venv/bin/mcli --help
```

Configure once with `mcli config --server http://<host>:8650 --key smk_...` (written to `~/.config/music-cli/config.toml`, mode 0600).

## Rules for tests

- Never call the real server from a test, and never anything that plays, pauses, skips or changes the library on it.
- Never make sound: mpv runs with `--ao=null` in tests.
- `docs/SHAPES.md` has the real response shapes (field names only); fake data in tests is made up.
