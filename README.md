# TrackWee

**Windows:** [**download the latest TrackWee.exe**](https://github.com/Batwee/trackwee/releases/latest/download/TrackWee.exe) — one click, no build required.

TrackWee is a small desktop app (Rust, single binary). Give it a **Spotify playlist
URL** (the default source) — or an [Exportify](https://exportify.net) **CSV export**,
or a **YouTube playlist link** — and it builds a clean audio folder: normalized file
names, ID3v2 / Vorbis tags, embedded cover art and a JSON run report.

> **No DRM circumvention.** Spotify encrypts its streams. TrackWee never touches
> that stream: it only reads public **metadata** (official API or CSV export), then
> delegates audio retrieval to configurable *providers* (local library, `yt-dlp`, or
> an external tool you supply).

## Availability

| Platform | Status | Download |
| --- | --- | --- |
| **Windows** (x64) | ✅ Available | [TrackWee.exe](https://github.com/Batwee/trackwee/releases/latest/download/TrackWee.exe) |
| **Windows** (ARM64) | ✅ Available | [TrackWee-arm64.exe](https://github.com/Batwee/trackwee/releases/latest/download/TrackWee-arm64.exe) |
| **macOS** (Apple Silicon) | ✅ Available | [TrackWee-macos-universal.zip](https://github.com/Batwee/trackwee/releases/latest/download/TrackWee-macos-universal.zip) |
| **Linux** | ⏳ Not released yet | — |

The links above always point to the latest release, so a single click downloads the
right build for your platform. The macOS build is a universal binary (Apple Silicon
+ Intel), but only **Apple Silicon** is confirmed — **Intel is not confirmed**. The
macOS download is a `.zip` containing **TrackWee.app**: unzip it and drag the app
into *Applications*. The app is not notarized, so macOS blocks the first launch: try
to open it, click **Done** on the warning, then go to **System Settings → Privacy &
Security**, scroll all the way down and click **Open Anyway**. You can also build
from source on any platform (see [Build](#build)).

## How it works

1. **Metadata** (`spotify.rs`, `csv_source.rs`, `youtube.rs`) — three input paths:
   * the **official Spotify API** (*Client Credentials*): title, artists, album,
     track number, duration, ISRC, cover art (with a fallback to the public page —
     Open Graph tags + `__NEXT_DATA__` — when no credentials are set);
   * an **Exportify CSV export** (`--csv`), which needs no credentials and doubles
     as the test path: columns `Track Name`, `Artist Name(s)`, `Album Name`,
     `Duration (ms)`, `ISRC`, `Track URI`…
   * a **YouTube playlist** (`--source youtube`), whose title and duration are
     read through `yt-dlp` (`--flat-playlist --dump-single-json`).
2. **Audio resolution** (`provider/`, `matcher.rs`, `query.rs`) — the
   `AudioSourceProvider` trait makes sources interchangeable. Candidates are ranked
   by a **match score** (title, artists, duration) that penalizes `remix`, `live`,
   `edit`, etc. Queries are tried in three passes: **title + artist as-is**, then
   **without parentheses** (`feat.`, `remastered`…), then **title only**. A pulled
   file whose source is not official (clip, live, cover…) is written but marked
   **uncertain**.
3. **Tags** (`tagger.rs`, `fs_organizer.rs`) — normalized renaming, ID3v2 / Vorbis
   tags, embedded cover art, then a `report.json`. The cover art is always
   embedded: it uses the track's official artwork (Spotify) when available,
   otherwise the thumbnail of the **video actually downloaded**, cropped to a
   square.

Everything runs on a bounded pool (`tokio`) with rate limiting, exponential-backoff
retries and clean cancellation.

## Requirements

- Rust stable (≥ 1.82) — to build from source.
- Spotify application credentials (*Client Credentials*) for the official API:
  <https://developer.spotify.com/dashboard> — **optional** if you use an Exportify
  CSV export.
- **`yt-dlp`** and **`ffmpeg`** on the `PATH` to download audio from the internet
  (`yt-dlp` provider). YouTube also needs a **JavaScript runtime** — **Deno** is
  enabled by default — otherwise extraction fails (`HTTP 403`).
- **At least one audio source configured** (see
  [Environment variables](#environment-variables)): without a provider, the
  pipeline stops with an explicit message.

## Build

```bash
cargo build --release
# binary: target/release/trackwee(.exe)
```

## GUI

Launch the binary **without** `--url` or `--csv`:

```bash
trackwee
```

The dark, minimalist interface (violet `#8B5CF6`) lets you pick the **source —
Spotify (default) or YouTube** — then enter a URL *or* pick an Exportify CSV file,
set the output folder, format, naming, layout, concurrency and the minimum score,
follow live progress and cancel at any time. A demo playlist lets you try the UI
without a network connection.

## Playlist sync (Spotify Sync)

Connect your own Spotify app (read-only) to list your playlists and sync each one
into its own folder. Syncing compares the **local state to the playlist** — the
number and names of files, backed by a **content signature** — and downloads only
what is missing:

- A file downloaded **outside the managed flow**, or one that is **not recognized
  as already present**, may be downloaded again. Naming/layout settings therefore
  affect recognition: change them and files can be seen as new.
- Local audio files that are **not part of the playlist** are shown as
  **“Local / Off-sync”**: they are never deleted, never re-downloaded and are
  excluded from the destructive mirror.
- The real folder, its content signature, the track inventory (name, size, source
  link) and thumbnail state are kept in `sync_ledger.json` (next to
  `settings.json`), **per playlist id**.

Handling of moves, deletions and renames:

- **Folder moved or renamed** → it is re-associated by its `root_path` /
  signature, without re-downloading.
- **Folder not found** → the playlist is flagged *missing*: automatic sync is
  **paused for safety** (nothing is re-downloaded) and a **Relocate** button lets
  you point to the folder so TrackWee can check what is already there.
- **Renamed MP3** → matched by its internal tags (fallback: normalized filename)
  to avoid duplicates; otherwise reported, never overwritten.
- **Thumbnails** can be re-downloaded/repaired on their own (cached in
  `.thumbnails/` inside the playlist folder) **without touching the MP3s**.

## CLI

Passing `--url` **or** `--csv` switches to automated (headless) mode:

```bash
# Try it with an Exportify CSV export (no Spotify credentials required)
trackwee --csv "C:/Users/Admin/Desktop/guitar_live.csv" --out ./out --format wav

# From a Spotify URL (default source)
trackwee --url "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M" --out ./out

# From a YouTube playlist
trackwee --source youtube --url "https://www.youtube.com/playlist?list=…" --out ./out

# Full control
trackwee \
  --csv "playlist.csv" \
  --out "D:/Music" \
  --format flac \
  --concurrency 4 \
  --naming index \
  --layout artist-album \
  --ascii
```

| Option | Default | Description |
| --- | --- | --- |
| `-u, --url <URL>` | — | URL, `spotify:playlist:…` URI or ID. |
| `--source <SOURCE>` | `spotify` | Metadata source: `spotify` (default) or `youtube`. |
| `--csv <FILE>` | — | Exportify CSV export providing the metadata (takes priority over `--url`). |
| `-o, --out <DIR>` | `./out` | Root folder; the playlist folder is created inside. |
| `-f, --format <FORMAT>` | `mp3` | `mp3`, `flac`, `wav` or `original` (no transcoding: the extension follows the source). |
| `-c, --concurrency <N>` | `4` | Tracks processed at the same time (bounded to `1..=8`). |
| `--naming <SCHEME>` | `index` | `index` (`01 - Artist - Title`) or `date` (`YYYYMMDD - Artist - Title`). |
| `--layout <LAYOUT>` | `flat` | `flat`, `artist`, `album` or `artist-album`. |
| `--ascii` | off | Transliterate file names to ASCII. |
| `--overwrite` | off | Overwrite existing files (otherwise they are skipped). |
| `--min-score <SCORE>` | `0.75` | Score below which a match is reported as uncertain. |
| `--reject-uncertain` | off | Reject uncertain matches instead of downloading them. |

Exit codes: `0` success, `1` at least one track failed, `2` missing arguments,
other codes on blocking errors.

## Environment variables

| Variable | Role |
| --- | --- |
| `SPOTIFY_CLIENT_ID` | Spotify application ID (official API). |
| `SPOTIFY_CLIENT_SECRET` | Spotify application secret. |
| `TRACKWEE_YTDLP` | `yt-dlp` binary (name or path). Default `yt-dlp`; an **empty** value disables the provider. |
| `TRACKWEE_LOCAL_INDEX` | Folder of a local audio library to index (`local-index` provider). |
| `TRACKWEE_EXTERNAL_SEARCH_CMD` | Search command for an external tool. |
| `TRACKWEE_EXTERNAL_FETCH_CMD` | Fetch command for an external tool. |
| `RUST_LOG` | Log level (e.g. `RUST_LOG=debug`). Default: `info`. |

Without `SPOTIFY_CLIENT_ID` / `SPOTIFY_CLIENT_SECRET`, the app falls back to public
metadata (less reliable) or to an Exportify CSV. The `yt-dlp`, `local-index` and
`external-cli` providers can be combined; the local index takes priority, then
`yt-dlp`, then the external tool.

## Audio sources (providers)

All sources implement the `AudioSourceProvider` trait (`resolve`, then `fetch`) and
are **interchangeable**.

### `yt-dlp` — Internet download (enabled by default)

Fetches audio at **maximum quality** through `yt-dlp` (YouTube Music search, then
audio extraction with `ffmpeg`). The provider is registered automatically when the
`yt-dlp` binary responds; otherwise it is simply ignored.

```bash
# Requirements: yt-dlp + ffmpeg on the PATH, plus a JS runtime (Deno) for YouTube
pip install -U yt-dlp        # or winget install yt-dlp ; brew install yt-dlp ffmpeg
winget install DenoLand.Deno # JS runtime required by yt-dlp for YouTube

# Custom binary, or disabled provider:
set TRACKWEE_YTDLP=C:\tools\yt-dlp.exe   # Windows
set TRACKWEE_YTDLP=                      # disables the provider
```

### `local-index` — local library

```bash
set TRACKWEE_LOCAL_INDEX=D:\Music          # Windows (cmd)
export TRACKWEE_LOCAL_INDEX=~/Music        # macOS / Linux
```

The folder is scanned recursively; existing tags build the candidates. Files are
**copied** (never moved).

### `external-cli` — external tool

You provide two command templates, run through the system shell (`cmd /C` on
Windows, `sh -c` elsewhere).

**Search** — must print one candidate per line, tab-separated:

```
title<TAB>artist<TAB>duration_in_ms_or_s<TAB>locator
```

**Fetch** — must produce a file at `{out}` from the `{locator}`.

Placeholders: `{title}`, `{artist}`, `{album}`, `{index}`, `{query}`, `{isrc}`
(search); `{locator}`, `{out}`, `{ext}` (fetch).

```bash
export TRACKWEE_EXTERNAL_SEARCH_CMD='my-tool search --q "{query}"'
export TRACKWEE_EXTERNAL_FETCH_CMD='my-tool get --id {locator} --out {out}'
```

## Output layout

```
<Chosen folder>/
└── <Playlist name>/
    ├── 01 - Artist - Title.mp3
    ├── 02 - Artist - Title.mp3
    └── report.json
```

- Normalized file names: forbidden characters (Windows/macOS) removed, reserved
  Windows names (`CON`, `NUL`, `LPT1`…) neutralized, lengths capped.
- Optional sub-folders: `Artist/`, `Album/` or `Artist/Album`.
- `report.json` lists each track with its status (`success`, `uncertain` or
  `failed`), the chosen source, the match score and, if relevant, a failure reason
  (`no_source`, `below_threshold`, `fetch_failed`, `tagging_failed`, `low_bitrate`,
  `unsupported_format`, `cancelled`, `provider_unavailable`).

## Tests

```bash
cargo test
```

The suite covers path sanitization, match scoring (`matcher`), tag writing
(`tagger`), Exportify CSV parsing (`csv_source`), query fallbacks (`query`), the
`yt-dlp` provider, pipeline orchestration and CLI argument parsing.

## Disclaimer

This software is provided for **personal use**, on content you have the right to
use. You are responsible for how you use it, for complying with the laws that
apply to you and with the terms of service of any website or service you access
with it. TrackWee ships without any content and does not endorse or encourage any
use that breaks those terms or infringes third-party rights.

## Licence

GPL-3.0-or-later — see the project notice.

---

## Résumé (français)

TrackWee est une petite application de bureau (Rust, un seul exécutable) : donnez
l'**URL d'une playlist Spotify** (source par défaut), un **export CSV Exportify**, ou
un **lien de playlist YouTube**, et elle construit un dossier audio propre : fichiers
renommés, taggés (ID3v2 / Vorbis), pochette intégrée et rapport `report.json`.

Aucun contournement de DRM : l'outil ne lit que des **métadonnées** publiques (API
officielle Spotify ou export CSV) et délègue la récupération audio à des *providers*
configurables (`yt-dlp`, bibliothèque locale, ou outil externe que vous fournissez).
Il faut `yt-dlp` + `ffmpeg` sur le `PATH` (et un runtime JS, Deno, pour YouTube) et au
moins une source audio configurée. Si la source retenue n'est pas officielle (clip,
live, reprise…), la piste est écrite mais marquée **incertaine**.

Interfaces : graphique (sans `--url` ni `--csv`) ou ligne de commande. Sortie :
un dossier par playlist, des pistes nommées `01 - Artiste - Titre.ext` et un
`report.json`. Licence GPL-3.0-or-later. Le crate et l'exécutable s'appellent
`trackwee`.

Disponibilité : les exécutables Windows `.exe` et macOS (Apple Silicon) sont
téléchargeables en un clic depuis la page **Releases** (voir le tableau
« Availability ») ; **Apple Silicon** est confirmé, **Intel** non confirmé ; Linux
pas encore publié (compilation depuis les sources possible).

Synchronisation des playlists (Spotify Sync) : l'application compare l'état local
(nombre et noms de fichiers, complétés par une signature) à la playlist et ne
télécharge que le manquant. Un fichier téléchargé hors du flux géré, ou non
reconnu comme déjà présent, peut être re-téléchargé ; les fichiers locaux absents
de la playlist sont marqués « Local / Hors sync » et ne sont jamais supprimés ni
retéléchargés. Un dossier déplacé ou renommé est réassocié par sa signature
(sans tout retélécharger) ; s'il est introuvable, la synchro auto est mise en
pause par sécurité et un bouton « Relocaliser » permet de vérifier ce qui est
déjà présent. Cette mémoire est conservée dans `sync_ledger.json` (à côté de
`settings.json`), par identifiant de playlist.

L'usage est de votre responsabilité : respectez les lois applicables et les
conditions d'utilisation des services que vous interrogez, sur des contenus que
vous êtes en droit d'utiliser.

---

Développé par Baptiste Garay (Montpellier — enseignant en informatique, développeur, maintenance informatique).
