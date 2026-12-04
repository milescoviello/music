# Deploying the music API and Music Connect

The server first, then the apps. Every step is a plain command; each says how to check it.
Nothing here opens anything to the internet: home network and Tailscale only.

**Deployed 12-04**, all of it but the Framework (offline then): on it, `music-update`, then
step 3 with its own key. The steps stay here for a rebuild or a new machine.

Built and tested on branch `music-api` (12-04): the server beside the real one on the server (port
8652, a copy of the data, music mounted read-only), a desktop test copy on the laptop, the
iPhone Duo simulator on the Mac VM, Home Assistant on another server, and Claude Code over MCP.

## 1. The server (the server)

```sh
ssh 192.0.2.10
ss -ltn | grep -E ':(8649|8650) '          # only 8650 (today's sonic); 8649 must be free
rsync -a --exclude data ~/sonic/ ~/sonic.bak-$(date +%Y%m%d)/   # the code only; data/ stays where it is
```

From the laptop, the code (never `data/`):

```sh
cd ~/navidrome-ios && git fetch origin && git worktree add /tmp/music-api origin/music-api
rsync -a --delete --exclude data --exclude __pycache__ --exclude .env --exclude reresolve-imports.py --exclude '*.bak*' \
    /tmp/music-api/server/sonic/ 192.0.2.10:sonic/      # keeps the server's own reresolve-imports.py and backups
ssh 192.0.2.10 'cd ~/sonic && docker compose up -d --build && docker logs --tail 20 sonic'
```

Check:

```sh
curl -s 192.0.2.10:8650/healthz                      # {"ok":true}
curl -s 192.0.2.10:8650/v1/status | head -c 200      # as before
curl -s -o /dev/null -w '%{http_code}\n' 192.0.2.10:8650/v2/status   # 401 (needs a key)
```

Then open the Music app on the phone or a laptop: it links by itself (Settings → Devices says
"Linked") and gets its own admin key. The `/admin` page takes that key, or make one:

```sh
ssh 192.0.2.10 'cd ~/sonic && docker compose exec sonic python -m sonic keys create --name "Admin" --scopes admin --kind admin'
```

**Rollback:** `rsync -a --delete --exclude data --exclude reresolve-imports.py ~/sonic.bak-<date>/ ~/sonic/ && cd ~/sonic && docker compose up -d --build`.
The apps keep working without the API (Settings → Devices then says the server has no music API).

## 2. The apps

```sh
cd ~/navidrome-ios && git fetch origin
git merge-base --is-ancestor origin/main origin/music-api && echo fast-forward   # else rebase music-api on origin/main
git push origin origin/music-api:refs/heads/development origin/music-api:refs/heads/main   # iOS CI builds, publishes to Feather
ssh 192.0.2.10 ~/music-dev/release-linux                  # the desktop build, then on each laptop:
music-update                                                 # and reopen Music
```

(Pushed from the remote branch, not a local one: the local `development` here carries an
unrelated duo-look commit.)

Check: the phone and each laptop show each other in Play On as "Your device", and Settings →
Devices lists them under Through the Home Server.

## 3. Claude Code (the laptops)

A key per machine, kind `mcp`, scope admin (his rule: admin, but it asks before deleting):

```sh
ssh 192.0.2.10 'cd ~/sonic && docker compose exec sonic python -m sonic keys create --name "Claude Code (laptop)" --scopes admin --kind mcp'
claude mcp add --scope user --transport http music http://192.0.2.10:8650/mcp --header "Authorization: Bearer smk_..."
```

Check: `claude mcp list` shows `music` connected; ask "what's playing?".

## 4. The local model (`qq --music`)

A key that can't delete (qq skips permission prompts):

```sh
ssh 192.0.2.10 'cd ~/sonic && docker compose exec sonic python -m sonic keys create --name "qq (local model)" --scopes read,play,library,get --kind mcp'
umask 077; cat > ~/.config/music-mcp.json <<EOF
{"mcpServers": {"music": {"type": "http", "url": "http://192.0.2.10:8650/mcp",
  "headers": {"Authorization": "Bearer smk_..."}}}}
EOF
qq --music -p "what did I listen to most this week?"
```

## 5. Hermes (the server)

The MCP server, with its key in Hermes's `.env`:

```sh
ssh 192.0.2.10 'cd ~/sonic && docker compose exec sonic python -m sonic keys create --name "Hermes" --scopes admin --kind mcp'
ssh 192.0.2.10
cp ~/.hermes/config.yaml ~/.hermes/config.yaml.bak-$(date +%Y%m%d)-music-mcp
echo 'MUSIC_MCP_KEY=smk_...' >> ~/.hermes/.env
```

and in `~/.hermes/config.yaml`, at the top level:

```yaml
mcp_servers:
  music:
    url: "http://127.0.0.1:8650/mcp"
    headers:
      Authorization: "Bearer ${MUSIC_MCP_KEY}"
```

The announcements Hermes acts on (requests done or failed, recaps, milestones, new albums;
not every song, since each delivery is an agent run): a route, and a webhook to it.

```sh
cp ~/.hermes/webhook_subscriptions.json ~/.hermes/webhook_subscriptions.json.bak-$(date +%Y%m%d)-music
SECRET=$(python3 -c 'import secrets; print(secrets.token_hex(32))')
python3 - "$SECRET" <<'EOF'
import json, sys
p = "/home/user/.hermes/webhook_subscriptions.json"
d = json.load(open(p))
d["music-event"] = {
    "description": "Music server: requests done or failed, recaps, milestones, new albums",
    "events": ["request.done", "request.failed", "recap.daily", "recap.weekly", "milestone.reached", "library.album_added"],
    "signature": "github", "secret": sys.argv[1], "skills": [], "deliver": "telegram",
    "deliver_extra": {"chat_id": "7849201601"},
    "coalesce": {"key": "event_type", "window_seconds": 120},
    "prompt": "An event from The owner's music server: {__raw__}\n\nTell the owner about it in ONE short Telegram message, the way you would text a friend: a Soulseek request that finished (what is now in the library) or failed (and why, if it says); a daily or weekly listening recap (time, top artists and songs, anything notable); a milestone (congratulate him); albums added. No headings, no lists.",
}
json.dump(d, open(p, "w"), indent=2)
EOF
curl -s -H "Authorization: Bearer <admin key>" -H 'Content-Type: application/json' -X POST 127.0.0.1:8650/v2/webhooks \
  -d "{\"name\": \"Hermes\", \"url\": \"http://127.0.0.1:8644/webhooks/music-event\", \"style\": \"hermes\", \"secret\": \"$SECRET\", \"types\": [\"request.done\", \"request.failed\", \"recap\", \"milestone\", \"library.album_added\"]}"
systemctl --user restart hermes-gateway
```

Check: on `/admin`, the Hermes webhook's Test button gives a 200 (Hermes ignores the `test` type).

## 6. Home Assistant (another server)

Running since 12-04 at http://192.168.0.195:8123 (owner login in `another server:~/homeassistant/owner-login.txt`,
change it in your profile), pointed at the trial server. Point it at the real one:

```sh
ssh 192.0.2.10 'cd ~/sonic && docker compose exec sonic python -m sonic keys create --name "Home Assistant" --scopes read,play,library'
```

In Home Assistant: Settings → Devices & Services → Music Server → Delete, then Add Integration →
Music Server, address `http://192.0.2.10:8650` and the new key. Update the integration's code
after a change with `rsync -a --delete server/homeassistant/custom_components/music_server/ 192.168.0.195:homeassistant/config/custom_components/music_server/`
and `ssh 192.168.0.195 'docker restart homeassistant'`.

## 7. Clean up the trial

```sh
ssh 192.0.2.10 'docker rm -f sonic-trial; docker rmi sonic:trial; rm -rf ~/sonic-trial ~/music-dev/test-api'
ssh 192.168.0.195 'rm -f ~/homeassistant/music-key.txt'
rm -rf ~/.cache/music-testcopy
```

## What to try first

- Press play on the phone while a laptop plays: it asks; Move It Here carries on at the same second.
- Settings → Server API: make a key, see it on `/admin`, revoke it.
- "What's playing in Navidrome", "My top artists this week in Navidrome", "Rate this song five stars in Navidrome".
- Home Assistant: the media players, and an automation on `music_server_event`.
