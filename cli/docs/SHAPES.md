# Music API (sonic) response shapes

Field names and JSON types of the live server's read endpoints (`GET`), taken on 2026-12-07 from sonic on the server:8650.
Only the shapes: no real library data belongs in this public repo. Lists show their first item's shape.

## GET /v2/me

```json
{
 "id": "str",
 "name": "str",
 "scopes": [
  "str"
 ],
 "created": "float",
 "lastUsed": "float",
 "kind": "str",
 "device": "NoneType",
 "revoked": "bool"
}
```

## GET /v2/status

```json
{
 "server": "str",
 "sonic": {
  "tracks": "int",
  "analysed": "int",
  "failed": "int",
  "indexed": "int",
  "analysing": "bool",
  "model": "str",
  "version": "int",
  "lastSync": "float",
  "alsoAt": [
   "str"
  ]
 },
 "navidrome": {
  "url": "str",
  "signedIn": "bool",
  "user": "str",
  "nativeApi": "bool"
 },
 "devices": [
  {
   "id": "str",
   "name": "str",
   "kind": "str",
   "version": "str",
   "addresses": [
    "str"
   ],
   "port": "int",
   "online": "bool",
   "linkedAt": "float",
   "lastSeen": "float",
   "playedAt": "float",
   "playing": "bool",
   "song": {
    "id": "str",
    "title": "str",
    "artist": "str",
    "album": "str",
    "coverArt": "str",
    "duration": "int"
   },
   "elapsed": "float",
   "volume": "int"
  }
 ],
 "events": {
  "types": "int"
 },
 "time": "float"
}
```

## GET /v2/now

```json
{
 "playing": "bool",
 "device": {
  "id": "str",
  "name": "str",
  "kind": "str",
  "version": "str",
  "addresses": [
   "str"
  ],
  "port": "int",
  "online": "bool",
  "linkedAt": "float",
  "lastSeen": "float",
  "playedAt": "float",
  "playing": "bool",
  "song": {
   "id": "str",
   "title": "str",
   "artist": "str",
   "album": "str",
   "coverArt": "str",
   "duration": "int"
  },
  "elapsed": "float",
  "volume": "int"
 },
 "session": {
  "device": "str",
  "count": "int",
  "version": {
   "counter": "int",
   "device": "str"
  },
  "queue": {
   "source": "str",
   "position": "int",
   "listID": "str",
   "songs": [
    {
     "displayArtist": "str",
     "bitDepth": "int",
     "albumId": "str",
     "size": "int",
     "channelCount": "int",
     "moods": [],
     "bitRate": "int",
     "coverArt": "str",
     "albumArtists": [
      {
       "name": "str",
       "id": "str"
      }
     ],
     "album": "str",
     "replayGain": {},
     "discNumber": "int",
     "contentType": "str",
     "bpm": "int",
     "duration": "int",
     "track": "int",
     "artists": [
      {
       "name": "str",
       "id": "str"
      }
     ],
     "genre": "str",
     "comment": "str",
     "played": "str",
     "suffix": "str",
     "created": "str",
     "samplingRate": "int",
     "year": "int",
     "title": "str",
     "artist": "str",
     "playCount": "int",
     "artistId": "str",
     "id": "str",
     "genres": [
      {
       "name": "str"
      }
     ]
    }
   ],
   "repeatMode": "str"
  },
  "elapsed": "float",
  "deviceName": "str",
  "listID": "str",
  "source": "str",
  "at": "float",
  "isPlaying": "bool"
 }
}
```

## GET /v2/devices

```json
{
 "items": [
  {
   "id": "str",
   "name": "str",
   "kind": "str",
   "version": "str",
   "addresses": [
    "str"
   ],
   "port": "int",
   "online": "bool",
   "linkedAt": "float",
   "lastSeen": "float",
   "playedAt": "float",
   "playing": "bool",
   "song": {
    "id": "str",
    "title": "str",
    "artist": "str",
    "album": "str",
    "coverArt": "str",
    "duration": "int"
   },
   "elapsed": "float",
   "volume": "int"
  }
 ],
 "active": "str"
}
```

## GET /v2/search?q=love&limit=2

```json
{
 "artists": [
  {
   "id": "str",
   "name": "str",
   "coverArt": "str",
   "albumCount": "int",
   "artistImageUrl": "str",
   "musicBrainzId": "str",
   "sortName": "str",
   "roles": [
    "str"
   ]
  }
 ],
 "albums": [
  {
   "id": "str",
   "name": "str",
   "artist": "str",
   "artistId": "str",
   "coverArt": "str",
   "songCount": "int",
   "duration": "int",
   "created": "str",
   "year": "int",
   "genre": "str",
   "userRating": "int",
   "genres": [
    {
     "name": "str"
    }
   ],
   "musicBrainzId": "str",
   "isCompilation": "bool",
   "sortName": "str",
   "discTitles": [],
   "originalReleaseDate": {
    "year": "int",
    "month": "int",
    "day": "int"
   },
   "releaseDate": {},
   "releaseTypes": [
    "str"
   ],
   "recordLabels": [
    {
     "name": "str"
    }
   ],
   "moods": [],
   "artists": [
    {
     "id": "str",
     "name": "str"
    }
   ],
   "displayArtist": "str",
   "explicitStatus": "str",
   "version": "str"
  }
 ],
 "songs": [
  {
   "id": "str",
   "parent": "str",
   "isDir": "bool",
   "title": "str",
   "album": "str",
   "artist": "str",
   "track": "int",
   "year": "int",
   "genre": "str",
   "coverArt": "str",
   "size": "int",
   "contentType": "str",
   "suffix": "str",
   "duration": "int",
   "bitRate": "int",
   "path": "str",
   "discNumber": "int",
   "created": "str",
   "albumId": "str",
   "artistId": "str",
   "type": "str",
   "bpm": "int",
   "comment": "str",
   "sortName": "str",
   "mediaType": "str",
   "musicBrainzId": "str",
   "isrc": [],
   "genres": [
    {
     "name": "str"
    }
   ],
   "replayGain": {},
   "channelCount": "int",
   "samplingRate": "int",
   "bitDepth": "int",
   "moods": [],
   "artists": [
    {
     "id": "str",
     "name": "str"
    }
   ],
   "displayArtist": "str",
   "albumArtists": [
    {
     "id": "str",
     "name": "str"
    }
   ],
   "displayAlbumArtist": "str",
   "contributors": [],
   "displayComposer": "str",
   "explicitStatus": "str"
  }
 ]
}
```

## GET /v2/playlists

```json
{
 "items": [
  {
   "id": "str",
   "name": "str",
   "comment": "str",
   "songCount": "int",
   "duration": "int",
   "owner": "str",
   "created": "str",
   "changed": "str",
   "coverArt": "str",
   "readonly": "bool",
   "validUntil": "str"
  }
 ]
}
```

## GET /v2/queue

```json
{
 "device": "str",
 "count": "int",
 "version": {
  "counter": "int",
  "device": "str"
 },
 "queue": {
  "source": "str",
  "position": "int",
  "listID": "str",
  "songs": [
   {
    "displayArtist": "str",
    "bitDepth": "int",
    "albumId": "str",
    "size": "int",
    "channelCount": "int",
    "moods": [],
    "bitRate": "int",
    "coverArt": "str",
    "albumArtists": [
     {
      "name": "str",
      "id": "str"
     }
    ],
    "album": "str",
    "replayGain": {},
    "discNumber": "int",
    "contentType": "str",
    "bpm": "int",
    "duration": "int",
    "track": "int",
    "artists": [
     {
      "name": "str",
      "id": "str"
     }
    ],
    "genre": "str",
    "comment": "str",
    "played": "str",
    "suffix": "str",
    "created": "str",
    "samplingRate": "int",
    "year": "int",
    "title": "str",
    "artist": "str",
    "playCount": "int",
    "artistId": "str",
    "id": "str",
    "genres": [
     {
      "name": "str"
     }
    ]
   }
  ],
  "repeatMode": "str"
 },
 "elapsed": "float",
 "deviceName": "str",
 "listID": "str",
 "source": "str",
 "at": "float",
 "isPlaying": "bool"
}
```

## GET /v2/history?limit=2

```json
{
 "items": [
  {
   "at": "float",
   "song": {
    "id": "str",
    "title": "str",
    "artist": "str",
    "album": "str",
    "albumId": "str",
    "artistId": "str",
    "duration": "int"
   },
   "source": "str"
  }
 ],
 "total": "int"
}
```

## GET /v2/starred?limit=2

```json
{
 "artists": [],
 "albums": [
  {
   "id": "str",
   "name": "str",
   "artist": "str",
   "artistId": "str",
   "coverArt": "str",
   "songCount": "int",
   "duration": "int",
   "playCount": "int",
   "created": "str",
   "starred": "str",
   "year": "int",
   "genre": "str",
   "played": "str",
   "userRating": "int",
   "averageRating": "int",
   "genres": [
    {
     "name": "str"
    }
   ],
   "musicBrainzId": "str",
   "isCompilation": "bool",
   "sortName": "str",
   "discTitles": [],
   "originalReleaseDate": {
    "year": "int",
    "month": "int",
    "day": "int"
   },
   "releaseDate": {
    "year": "int",
    "month": "int",
    "day": "int"
   },
   "releaseTypes": [
    "str"
   ],
   "recordLabels": [
    {
     "name": "str"
    }
   ],
   "moods": [],
   "artists": [
    {
     "id": "str",
     "name": "str"
    }
   ],
   "displayArtist": "str",
   "explicitStatus": "str",
   "version": "str"
  }
 ],
 "songs": [
  {
   "id": "str",
   "parent": "str",
   "isDir": "bool",
   "title": "str",
   "album": "str",
   "artist": "str",
   "track": "int",
   "year": "int",
   "genre": "str",
   "coverArt": "str",
   "size": "int",
   "contentType": "str",
   "suffix": "str",
   "starred": "str",
   "duration": "int",
   "bitRate": "int",
   "path": "str",
   "playCount": "int",
   "created": "str",
   "albumId": "str",
   "artistId": "str",
   "type": "str",
   "userRating": "int",
   "averageRating": "int",
   "played": "str",
   "bpm": "int",
   "comment": "str",
   "sortName": "str",
   "mediaType": "str",
   "musicBrainzId": "str",
   "isrc": [],
   "genres": [
    {
     "name": "str"
    }
   ],
   "replayGain": {
    "trackGain": "float",
    "albumGain": "float",
    "trackPeak": "float",
    "albumPeak": "float"
   },
   "channelCount": "int",
   "samplingRate": "int",
   "bitDepth": "int",
   "moods": [],
   "artists": [
    {
     "id": "str",
     "name": "str"
    }
   ],
   "displayArtist": "str",
   "albumArtists": [
    {
     "id": "str",
     "name": "str"
    }
   ]
  }
 ]
}
```

## GET /v2/events/types

```json
{
 "types": {
  "playback.started": "str",
  "playback.paused": "str",
  "playback.resumed": "str",
  "playback.stopped": "str",
  "playback.seeked": "str",
  "playback.moved": "str",
  "queue.changed": "str",
  "device.online": "str",
  "device.offline": "str",
  "listen.recorded": "str",
  "library.starred": "str",
  "library.unstarred": "str",
  "library.rated": "str",
  "playlist.created": "str",
  "playlist.changed": "str",
  "playlist.deleted": "str",
  "library.album_added": "str",
  "library.scan_finished": "str",
  "request.done": "str",
  "request.failed": "str",
  "request.changed": "str",
  "recap.daily": "str",
  "recap.weekly": "str",
  "milestone.reached": "str",
  "lyrics.saved": "str",
  "key.created": "str",
  "key.revoked": "str"
 }
}
```

## GET /v2/stats

```json
{
 "period": "str",
 "from": "float",
 "to": "float",
 "plays": "int",
 "minutes": "int",
 "hours": "float",
 "days": "int",
 "artists": "int",
 "songs": "int",
 "topArtists": [
  {
   "name": "str",
   "plays": "int",
   "minutes": "int"
  }
 ],
 "topAlbums": [
  {
   "name": "str",
   "artist": "str",
   "plays": "int"
  }
 ],
 "topSongs": [
  {
   "id": "str",
   "title": "str",
   "artist": "str",
   "album": "str",
   "plays": "int"
  }
 ]
}
```
