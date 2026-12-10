# Listen together

Listen to the same music with friends at the same moment, wherever they are, like a Spotify Jam.
One person (the **host**) starts a session and sends an invite. Friends join from the PC or the
phone. Everyone hears the host's song at the same position. Pause, seek, skip and the next song
follow the host within a second or so.

Contents:
[How to use it](#how-to-use-it) · [What plays for guests](#what-plays-for-guests) ·
[Privacy and encryption](#privacy-and-encryption) · [Own relay](#own-relay) ·
[Settings](#settings) · [Protocol](#protocol)

## How to use it

**Start (host).** PC: **Listen together** at the bottom of the sidebar, or `Ctrl+K` → "Listen
together". Phone: Settings → **Listen together**. Press **Start a session**, then **Copy invite**
and send it to your friends in any messenger. Play music as usual.

**Join (guest).** PC: copy the invite and press `Ctrl+V` anywhere in Wavy, or paste it into the
**Join** field. Phone: tap the `wavy://join/…` link, or paste it into **Join**. Your player then
follows the host:

- the play, pause, next and seek buttons are locked (pressing them explains why);
- **Add to queue** (and **Play next**) in any song's menu suggests the song for the shared queue,
  if the host allows it;
- a guest leaves with **Leave the session**; the host's **End for everyone** stops it for all.

The window shows who is listening, the host's song and what's next, and a small chat with quick
reactions (👍 🔥 ❤ 😂 🎉). The host can remove a guest with **Remove**.

| Who | Can do |
| --- | --- |
| Host | Everything as usual; allow or forbid guests to add songs; remove guests; end the session |
| Guest | Listen, suggest songs (if allowed), chat, leave |

## What plays for guests

Every participant streams the audio themselves; only short control messages travel between you.

- **YouTube songs, other sites and internet radio**: guests play the same video or link.
- **Local files and songs from your own server**: guests don't have them, so Wavy looks the song up
  on YouTube by artist, title and length (the same matching used when a video disappears). The
  version found may differ a little from yours.
- Guests correct their position when it's more than 1.5 seconds off. A guest whose song is still
  loading catches up on their own; it never makes the others stutter. If a song fails to load,
  the guest tries again every 20 seconds.

## Privacy and encryption

- The invite holds a random room id and a 256-bit key. **Anyone with the invite can listen and
  chat**, so share it only with friends.
- Every message is encrypted end to end (AES-256-GCM). The relay sees only the room's topic name
  and unreadable bytes. File paths and server links are never sent, only artist, title, length and
  YouTube ids.
- **Remove** asks the guest's app to leave and ignores their messages from then on. Someone who
  kept the invite could still join again, so for a fresh start end the session and start a new
  one: it gets a new key.

## Own relay

By default the messages go through the free public MQTT broker of
[shiftr.io](https://www.shiftr.io/try) (`wss://public:public@public.cloud.shiftr.io`, port 443,
which passes most firewalls). It has no account and no published limits; a session sends about
one small message every few seconds. If it's down or slow, run your own **MQTT broker with a
WebSocket listener** and put its address in **Own relay**:

- the address looks like `wss://user:password@host:port/path` (`ws://` without TLS, e.g. inside a
  home network);
- the host's own relay goes into the invite, so guests don't need to set anything;
- the same works on one Wi-Fi network: run the broker on any computer in it.

Mosquitto (any computer, or a cheap server):

```
# mosquitto.conf
listener 9001
protocol websockets
allow_anonymous true
```

Run it with `docker run -p 9001:9001 -v $PWD/mosquitto.conf:/mosquitto/config/mosquitto.conf eclipse-mosquitto`
and use `ws://<computer-address>:9001` as the relay. For use over the internet put it behind
TLS (Caddy or nginx with a certificate) and use `wss://`. Other public brokers that work:
`wss://broker.hivemq.com:8884/mqtt`, `wss://broker.emqx.io:8084/mqtt`.

## Settings

**PC, phone.** In the "Listen together" window (PC) or Settings → Listen together (phone).

| Setting | Default | What it does |
| --- | --- | --- |
| **Your name** | The computer's user name (PC), the phone's model (phone) | The name others see. |
| **Own relay** | Empty (shiftr.io) | Your MQTT-over-WebSocket broker, see [Own relay](#own-relay). |
| **Guests can add songs to the queue** | On | Lets guests suggest songs for the host's queue. |

In `library.json` (PC) these are `settings.together.name`, `settings.together.relay` and
`settings.together.allowAdd`.

## Protocol

Version 1, for people writing their own client. The PC (`core/src/together.rs`) and the phone
(`data/Together.kt`) share test vectors in `testdata/parity/together.json`.

**Invite.** `base64url` without padding of `01 · room[9] · key[32]` (56 characters). The link is
`wavy://join/<code>`, plus `?relay=<form-urlencoded URL>` when the host uses its own relay.

**Transport.** MQTT 3.1.1 over WebSocket (subprotocol `mqtt`), QoS 0, no retained messages. All
participants publish to and subscribe to the topic `wavy/<base64url(room)>`.

**Envelope.** Each MQTT payload is `01 · nonce[12] · ciphertext · tag[16]`, where nonce = sender
id `[4]` · counter `[8, big-endian]`, encrypted with AES-256-GCM using the invite key and the
additional data `01 · room[9]`. Each participant picks a random sender id and counts from 1;
receivers drop a counter that isn't bigger than the last one from that sender (replays) and their
own echoes. The sender id in hex (8 characters) is the participant's id.

**Messages.** The plaintext is JSON with a type field `t`. Unknown types and fields are ignored,
so new ones can be added without breaking older apps.

| `t` | From | Fields | Meaning |
| --- | --- | --- | --- |
| `hello` | guest | `name`, `client` (`desktop`/`android`), `v` (1) | "I'm here": on joining and every 20 s; the host forgets a guest silent for 65 s |
| `state` | host | `ts` (host clock, ms), `track`, `playing`, `pos` (s at `ts`), `queue` (up to 30), `allowAdd`, `peers` (`[{id, name}]`, the host first) | The host's player: on every change and every 5 s |
| `ping` | guest | `id`, `t0` (guest clock) | Clock sync request |
| `pong` | host | `to`, `id`, `t0`, `t1` (host clock) | Answer: offset = `t1 − (t0 + now) / 2`, the sample with the shortest round trip wins |
| `add` | guest | `track` | Suggest a song for the queue |
| `kick` | host | `to` | That guest must leave |
| `chat` | anyone | `name`, `text` (up to 300 characters) | Chat line or reaction |
| `bye` | anyone | | Leaving; from the host it ends the session |

A `track` is the usual Wavy track JSON (`id`, `type`, `title`, `artist`, `album`, `duration`,
`videoId`, `url`, `cover`) without file paths or server links. Guests treat the first participant
that sends `state` as the host. A guest's position is `pos + (now + offset − ts) / 1000` while
playing.
