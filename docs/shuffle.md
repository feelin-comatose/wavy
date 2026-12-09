# Shuffle

Wavy's shuffle is not a plain coin toss by default. Like Spotify's, it spreads each artist's
songs across the whole queue, so you don't get three songs by one artist in a row. Everything
about it can be changed in **Settings → Shuffle**, on the PC and on the phone. Both have the same
options, except one ("Turning shuffle off restores the order") that only the PC needs. All other
settings are described in the [settings guide](customization.md).

Shuffle itself is turned on and off as before: the shuffle button in the player, the `S` key, or
the "Shuffle" button on a playlist, album or the library. The settings below only change *how*
the songs are ordered. They apply the next time a queue is shuffled. To apply them to the
current queue, turn shuffle off and on again.

## How smart shuffle works

Say a playlist has 10 songs by artist A, 5 by B and 1 by C.

1. The songs are grouped by artist.
2. Each artist's songs are spread evenly across the queue. A, with 10 songs, gets one song about
   every 1/10 of the queue. B gets one every 1/5, and C goes somewhere at random. Each artist
   starts at a random point, so the order is different every time.
3. Every song is moved a little away from its exact spot, so the artists don't settle into a
   fixed A-B-A-B pattern. The **Randomness** setting says how far.
4. All songs are put in order of their spots.

Inside one artist the same happens with albums, so two songs from one album rarely follow each
other either.

The idea comes from Spotify's engineering blog post "How to shuffle songs?" (2014), written after
listeners complained that true random shuffle "didn't feel random".

## Settings

| Setting | Default | What it does |
| --- | --- | --- |
| **Mode** | Smart | **Smart**: the spreading described above. **Plain random**: every order is equally likely, as in most players. Songs by one artist can then come in a row. The settings marked *(smart)* below have no effect in this mode. |
| **Keep one artist's songs apart** *(smart)* | On | Spreads each artist's songs across the queue. Turn it off to spread only albums (if that's on) or nothing. |
| **Keep one album's songs apart** *(smart)* | On | Spreads each album's songs, within one artist. With the artist option off, albums are spread across the whole queue instead. |
| **Count "A feat. B" and "A, B" as artist A** *(smart)* | On | Only the main artist counts. "Eve feat. Ado", "Eve, Ado" and "Eve" are then all Eve's songs and get spread together. Turned off, each different artist line is its own artist. The separators it understands: `,` `&` `;` `feat` `ft.` ` x ` ` и ` ` with `. |
| **Randomness** *(smart)* | 20% | 0%: songs are placed at strictly even gaps (the most spread out, but a bit predictable). 100%: each song can move up to its whole gap (looser, sometimes two songs by one artist come closer). |
| **Don't play versions of one song in a row** | On | Two songs with the same title, ignoring anything in brackets and "feat.", never play back to back. "Idol", "Idol (Live)" and "Idol [Remix]" count as one song. Works in both modes. |
| **Recently played go last, hours** | 0 (off) | Songs you played in the last N hours (up to a week, 168) go to the end of the shuffled queue. They're shuffled among themselves too. Useful for a big library you shuffle every day. |
| **Earlier in the queue** | Nothing | Pulls some songs toward the start of the queue, without fixing their order. **Liked**: your liked songs. **Rarely played**: the fewer times a song was played, the stronger the pull; never-played songs are pulled the most. **Most played**: the more plays, the stronger the pull. |
| **How strongly** | 50% | Only with one of the choices above. At 100% favored songs mostly fill the first part of the queue. At 0% the choice has no effect. |
| **With repeat all, a new order every time round** | On | When repeat is "all" and the shuffled queue reaches its end, it's shuffled again for the next round instead of playing the same order twice. The song that just ended won't play again straight away. |
| **Added to the queue** | At the end | What happens to songs you "Add to queue" while shuffle is on. **At the end**: they play after everything else. **At random spots**: each is put at a random place among the songs still to come. **Reshuffle everything**: the songs still to come and the new ones are shuffled together with these settings. "Play next" ignores this: those songs always play next. |
| **Turning shuffle off restores the order** *(desktop)* | On | Turning shuffle off brings back the list's own order, and the current song keeps playing. Songs added while shuffling go after the rest. Turned off, the queue stays in its shuffled order. On the phone shuffle off always goes back to the list's order. |

**Reset** sets every option back to its default.

## Examples

- **"Just give me true random."** Set Mode to *Plain random*. You may want to keep *Don't play
  versions of one song in a row* on.
- **A playlist that's mostly one artist.** Keep the defaults. The other artists' songs are spread
  through it instead of clumping. If you also want that one artist's albums mixed evenly, keep
  *Keep one album's songs apart* on.
- **Daily shuffle of the whole library.** Set *Recently played go last* to 24 hours, so you don't
  hear yesterday's songs first.
- **Rediscover your library.** *Earlier in the queue: Rarely played* at 70–100%.
- **A party mix of favourites, with variety.** *Earlier in the queue: Liked* at 50%, Randomness
  around 30%.
- **Strict DJ-like alternation.** Randomness 0%.

## Where it's stored

In the settings file under `shuffleOpts` (desktop: `library.json` in the data folder; phone: the
app's own library). Fields: `mode` (`"smart"` / `"random"`), `spreadArtists`, `spreadAlbums`,
`mainArtistOnly`, `separateVersions`, `randomness` (0–1), `recentHours`, `favor` (`"none"` /
`"liked"` / `"unplayed"` / `"top"`), `favorStrength` (0–1), `reshuffleOnRepeat`, `added`
(`"end"` / `"random"` / `"reshuffle"`), `restoreOrder`. A missing field takes its default, so
older settings files keep working.

For developers: the algorithm is in `core/src/shuffle.rs` and is mirrored in
`android/.../player/Shuffle.kt`. Change both together; each has the same tests.
