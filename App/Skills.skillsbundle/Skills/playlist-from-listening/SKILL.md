---
name: playlist-from-listening
description: Make a playlist of the songs the user played most in a period, such as a week, a month, a year or a season. Use when the user asks for a playlist of their top, most played or favourite songs of a time. Not for only playing those songs.
---

# Playlist from listening

1. Work out the dates from what the user said, in their time zone. A month by name is that whole month, the most recent one that has ended or is under way; "this year" is January 1 until now; "last summer" is June 1 to August 31 of the last summer.
2. Use the Get Most Played Songs tool with those dates, for 25 songs unless the user gave a number.
3. Use the Create Playlist tool with the songs it returned, in the same order. Use the name the user gave; with none, name it after the period, such as "Top Songs November 2026".
4. If nothing was played in that period, say so instead of making an empty playlist.
