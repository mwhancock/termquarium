# termquarium

> **⚠️ Built entirely by AI agents.** Every line of code, every built-in
> species, plant and decoration, the tests, and this README were written by AI
> coding agents. A human directed the work and reviewed the result, but no
> source here was authored by hand. See [Built by AI agents](#built-by-ai-agents).

A tiny, living aquarium that swims in your terminal. `termquarium` is a
real-time ASCII fish tank — a Rust TUI built on [ratatui][ratatui] and
[crossterm][crossterm] — where fish are born, grow up, get hungry, court, breed,
fall sick, hunt each other, and die, all inside a fixed-timestep simulation
that keeps running (a little more gently) while you're away.

```
 ┌─ tank ────────────────────────────────────────────┐
 │       ><=o>          }<o>      |>< o >            │
 │  ~=>         , ,  \|/   \|/         o.            │
 │  . . _ , . _ . . , . . . o , . . _ , . . . , . .  │
 └───────────────────────────────────────────────────┘
  Day 3  ·  25.4°C  ·  Water ███████░░ 72%  ·  128 TP
```

## What it is

A self-contained ecosystem you watch rather than win. The tank has water
chemistry, a nitrogen cycle, an algae problem, a cleanup crew, a food web, and a
population of fish that each have a species, a life stage, a colour variant, a
name, and a set of needs. Leave it alone for a day and you'll find a summary of
what happened when you get back.

## Features

### A living simulation
- **Fixed-timestep loop** at 10 ticks/second, decoupled from a 30 FPS renderer,
  so behaviour is consistent regardless of how busy the machine is.
- **Fish lifecycle** — every fish is a *fry*, *juvenile*, *adult* or *elder*,
  ages over in-game hours, and changes speed and sprite complexity as it grows.
- **Hunger, health, sickness and death**, plus medicine (`m`) and netting out
  the dead (`c`).
- **Genetics** — fry inherit a colour variant (*standard*, *gold*, *albino*,
  *pastel*) from a parent, with a small chance of mutation, so tints drift over
  generations.

### Species-authentic behaviour
Every behaviour is composed from a species' trait tables (`movement`,
`social`, `diet_profile`, `predation`, `breeding`), never from its id, so a new
species defined in TOML gets the same behaviours as the built-ins. The
inspector names what a creature is doing right now, with a line on what that
says about the tank.

- **Day and night** — the tank lights run on a 24-hour clock (on 08:00–20:00,
  dusk either side; the HUD clock is yellow, orange or blue). Diurnal fish
  sleep at night; nocturnal ones tuck into caves and plants under the lights
  and come out at dusk; crepuscular ones are busiest at dawn and dusk.
- **Company** — fish kept below their species' minimum group size grow
  stressed, and the inspector says how many they want.
- **Grazing** — algae-eating fish (and snails) rasp algae off the glass and
  gravel.
- **Territory and fin nipping** — territorial fish claim a patch and chase
  intruders off it; bored, crowded or underfed fin-nippers tear the fins of
  slower, long-finned tankmates, which stresses them and wears them down.
- **Corydoras** shoal loosely along the floor, **sift** the substrate for
  sunken food, and **rest** together on the gravel, a flat rock or a low leaf.
  Now and then one darts up for an **air gulp** — rarely in clean water, far
  more often when the water is dirty, warm or unaerated (low oxygen). A water
  change, a sudden heater swing or poor water sends them **glass surfing**
  frantically up and down the glass.
- **Neon Tetras** **school** tightly, matching heading, and want a school of
  five or more. A fright, lasting stress, or much bigger fish nearby when
  their school is small sends them **hiding** in tall plants or driftwood. Healthy schoolmates have brief,
  harmless **sparring** chases; stressed ones turn **lethargic** and faded.
- **Angelfish** cruise in loose groups, or alone. A ready pair **bonds for
  life** and **courts** beside a free Amazon Sword leaf or flat slate, lays its
  eggs right on it, and both parents **guard the nest**, fanning the clutch,
  while one breaks off to chase tankmates **territorially** out of the nest
  area. The eggs hatch into fry the parents keep guarding, driving off hunters.
  A stressed, first-time pair may eat its first clutch. Angelfish are **ambush
  predators**: they creep up unnoticed on exposed fry, baby snails and
  shrimplets, then strike — snapping those up even when only peckish, and
  taking adult neons when properly hungry.

### Ecology and food webs
- **Courtship and breeding** — well-fed, healthy adults circle a shared point
  trailing `<3` hearts, then breed as their species does: livebearers give
  birth, egg scatterers leave eggs among the plants, and leaf/slate spawners,
  cave spawners and bubble nesters lay at their spot (and court only if the
  tank has one free), guarding the eggs (and fry) if their species does.
- **Predation** — big, hungry fish hunt fry, baby snails and shrimplets; prey
  shelter in dense plants, moss and decorations, and fry dart for cover. Parents
  spare their own fry for a grace period.
- **Cleaner invertebrates** — snails crawl the substrate and glass rasping algae;
  cherry shrimp scuttle along the floor and can become *berried* with eggs.
- **Spawning surfaces** — substrate/leaf spawners like Angelfish only breed when
  a flat stone or broad-leaf plant (Amazon Sword) is available to lay eggs on.
- **Living plants** — anchor to the substrate or float at the surface, grow as
  they absorb waste, spread runners, shelter small fish, and can overgrow until
  trimmed (`t`). Java Moss carpets shelter fry and shrimplets, while floating
  Hornwort grows fast and rapidly draws down nitrate and ammonia; dense surface
  mats dim the tank until thinned.
- **Hardscape and aquascaping** — place River Rocks, Flat Slate Stones,
  Driftwood Branches, Rock Caves, Castles, Treasure Chests and Air Stones from
  the shop (`s`) or builder (`b`). They give bottom-dwellers resting perches,
  provide egg-laying surfaces, emit aerator bubbles, and shelter shy fish —
  reducing their stress — while driftwood slowly leaches gentle tannins.

### Tank care and economy
- **Water chemistry** — temperature, quality, pH, ammonia (NH₃) and nitrate
  (NO₃) are all tracked. A **heater** (`+`/`-`) brings the water gradually to
  its setting. Uneaten food, waste and dead fish foul the water and release
  ammonia (a corpse spikes it), biofilter bacteria convert it to nitrate,
  plants absorb it back out, and a partial water change (`w`) dilutes it all
  and nudges pH back toward neutral.
- **Species have their own comfort zones** — every species has a preferred
  temperature and pH range: Neon Tetras like soft, slightly acidic water
  (pH 6.0–7.0, 22–26 °C), Corydoras mild water (22–25 °C, pH 6.5–7.5) and are
  extra sensitive to ammonia and dirty gravel, and Angelfish like it warm
  (25–28 °C, pH 6.5–7.4). Outside its range a creature's **stress** climbs;
  lasting stress wears down health, raises the risk of illness and stops
  courtship. The inspector names what's bothering it (*too cold*, *pH too
  high*, *dirty gravel*…).
- **Four foods, each with its own physics** — pick with `1`–`4` (or open the
  feed selector with `F`) and drop with `f`:
  1. **Tropical Flakes** float briefly, then drift slowly down through
     midwater — the staple for Neon Tetras and Angelfish.
  2. **Sinking Cory Wafers** drop straight to the gravel and are nibbled away
     over several bites — the staple for Corydoras, snails and shrimp.
  3. **Frozen Bloodworms** wriggle down through midwater: a protein treat that
     brightens colours and conditions fish for breeding, but rots fast and
     fouls the water if overfed.
  4. **Veggie Wafers** sink to the bottom — for Mystery Snails and Cherry
     Shrimp, and a greens supplement for Angelfish.
- **Diet and nutrition** — each fish tracks its recent meals and earns a
  **nutrition variety** score. Its staple plus the occasional supplement keeps
  it vividly coloured and fertile; living only on food it merely tolerates (or
  only on treats) fades its colours, slows its growth and costs it health.
- **Medicine** (`m`) and **maintenance** (`t`, `c`).
- **Tank Points economy and shop** (`s`) — earn points passively (and from
  trimming overgrown plants), then spend them on fish, cleanup crew, plant
  cuttings and hardscape decorations.

### Persistence and "away" time
- **Autosave** every 60 seconds and on a clean exit to
  `~/.local/share/termquarium/save.json` (JSON), written atomically via a
  temp-file rename so a crash can't corrupt it. An unreadable save is moved
  aside rather than overwritten. The save holds the whole tank: every fish's
  behaviour, pair bond, stress, fin damage and colour variant, invertebrates,
  egg clutches and nests, plants, placed hardscape, food/waste/algae, water
  chemistry, the active food, Free-Build state, Tank Points and the tick
  count. New fields default when missing, so older saves keep loading.
- **Offline catch-up** replays the time you were gone in coarse steps, capped at
  **24 hours** by default, and skips what only matters on screen. Plants grow
  and overgrow, driftwood keeps softening the pH, the nitrogen cycle turns
  waste into ammonia and nitrate, invertebrates and bonded pairs breed, and
  fin nippers and hunters stay active, all at gentler "away" rates and with
  your settings' multipliers on top. Hunters only take fry and young
  invertebrates while you're gone, and cover hides most of those. A summary
  modal shows the time away, births, deaths (including who ate whom), growth,
  fin nips, plant growth and overgrowth, and the water before and after.
- **Settings** (simulation speed, heater target, hunger/waste/algae/sickness/
  breeding rates, predation, catch-up cap, lighting mode, free build, sound
  switches and volumes, and the radio station) are
  edited live in the builder and saved to
  `~/.local/share/termquarium/config.toml`. Missing keys fall back to their
  defaults, so a partial or hand-edited file always loads.
  `separation_scale` (hand-edited only, default `1.0`) sets how much room
  schooling fish give each other; `0` lets them overlap freely.

### Building and atmosphere
- **Builder overlay** (`b`) with three tabs: **Aquascape & Spawn** (place,
  slide and remove hardscape; plant cuttings; spawn any registered fish or
  invertebrate), **Parameters** (live settings), and **Content Packs** (every
  loaded definition, built-in or custom, plus load warnings, with `r` to
  hot-reload your TOML).
- **Free build / sandbox** mode skips Tank Point costs in the builder.
- **Lighting** follows the tank clock (`Auto`) or can be pinned to `Day`,
  `Dusk` or `Night`; the water tint and every species' activity cycle follow
  it.
- **Aerator streams**: air stones send up columns of bubbles that grow from
  `.` to `o` to `O` as they rise.

### Sound and radio (optional)
- **Procedural sound effects**, synthesized in memory (no audio files): a
  water plop for feeding, a splash and whoosh for water changes, a snip for
  trimming, soft bloops and chimes for netting and medicine, a warm two-note
  chime when eggs are laid or fry are born, and a click as the radio dial
  turns.
- **Air bubbler ambience**: aerators make sparse, quiet, randomly pitched
  bubble pops that follow the bubbles they release. They can be switched off
  on their own (`b` in the radio, or the builder's **Parameters** tab).
- **Internet radio** (`r`): a retro desk-radio tuner with four bands (Lofi &
  Chill, Ambient, Classical, Synth & Retro), a dial with a moving needle, a
  live / buffering / stopped readout, a volume gauge and dancing VU bars. The
  built-in stations are ad-free streams from SomaFM, Nightride FM, Radio Swiss
  Classic, WCPE and BR-Klassik. Add your own in
  `~/.local/share/termquarium/radio.toml` (a commented starter file is written
  there the first time). Direct MP3, AAC and Ogg streams work, as do `.pls` and
  `.m3u` playlists; HLS does not. The radio keeps playing when you close the
  tuner, shows as `♪ Station` in the HUD, and resumes at the next launch if it
  was on when you quit.
- **Never in the way**: the sound device is opened on a background thread,
  streams buffer and decode on their own worker thread, and with no sound
  device (headless, SSH, no sound server) the tank simply runs silently and
  the tuner says why.

### Everything is content
- Species, plants and decorations are **data**, not code. The built-ins live in
  `src/content/defaults/*.toml`; drop your own TOML into
  `~/.local/share/termquarium/content/{species,plants,decor}/` to add or retune
  content. A custom entry whose `id` matches a built-in replaces it.
- Loading **never fails**: bad files are skipped and reported in-game under the
  Builder's **Content Packs** tab (with `r` to hot-reload) instead of crashing.
- Sprites, palettes, masks, animation, movement styles, social traits, diets,
  predation and breeding are all described in TOML — see the
  **[Custom Content & Modding Guide](docs/custom-content.md)** for the full
  schema and ready-to-run recipes.

## Running it

You need a recent stable Rust toolchain — the crate uses **edition 2024**, so
**Rust 1.85+**.

```sh
cargo run --release
```

Run the test suite with:

```sh
cargo test
```

Sound is the default `audio` Cargo feature (rodio, symphonia and ureq). On
Linux it plays through ALSA (PipeWire and PulseAudio both serve ALSA clients),
so building it needs the ALSA development headers and `pkg-config`
(`libasound2-dev` on Debian/Ubuntu, `alsa-lib-devel` on Fedora, `alsa-lib` on
Arch and Nix). For a silent build with no audio dependencies at all:

```sh
cargo run --release --no-default-features
```

One opt-in test streams a real station at zero volume, to check the device,
the network and the decoder end to end:

```sh
cargo test live_radio -- --ignored --nocapture
```

> The included `flake.nix` pins the toolchain for the author's machine and
> references a local `path:` devshell, so it will not evaluate elsewhere. Plain
> `cargo` is the portable way to build.

## Controls

| Key              | Action                                           |
| ---------------- | ------------------------------------------------ |
| `q`              | Quit (or close the open modal)                   |
| `Esc`            | Close open modal or inspector card, otherwise quit |
| `?`              | Toggle help                                      |
| `f`              | Drop the selected food                           |
| `1`–`4`          | Choose food: flakes, cory wafers, bloodworms, veggie wafers |
| `F`              | Open the feed selector                           |
| `+` / `-`        | Turn the heater up / down (0.5 °C steps; `=`/`_` also work) |
| `w`              | Partial water change                             |
| `m`              | Give medicine to sick fish                       |
| `c`              | Net out dead fish                                |
| `t`              | Trim overgrown plants                            |
| `s`              | Open the shop (spend Tank Points)                |
| `b`              | Open the builder (aquascape, settings, content)  |
| `r`              | Open the radio tuner                             |
| `Tab`            | Inspect next living creature                     |
| `Shift+Tab`      | Inspect previous living creature                 |
| Left click       | Inspect creature under mouse (click open water to close) |
| `Ctrl+C`         | Quit from anywhere                               |

- **Shop (`s`):** `↑`/`↓` or `k`/`j` choose, `Enter`/`Space` buy, `s`/`q`/`Esc`
  close.
- **Feed selector (`F`):** `Tab`/`↓`/`→`/`j`/`l` and `Shift+Tab`/`↑`/`←`/`k`/`h`
  choose, `Enter`/`Space`/`f` drop it, `1`–`4` pick and drop in one press,
  `F`/`q`/`Esc` close. (`Tab` outside the selector still cycles the inspector.)
- **Builder (`b`):** `←`/`→`, `Tab`/`Shift+Tab` or `h`/`l` switch tabs;
  `↑`/`↓` or `k`/`j` choose (`PageUp`/`PageDown` jump 10 rows); `Enter`/`Space`
  toggle Free Build, place/spawn, remove placed hardscape, or cycle a setting;
  `b`/`q`/`Esc` close.
  - On placed hardscape: `,`/`-` and `.`/`+` slide 1 column, `<`/`>` slide 5
    columns, `x`/`Delete`/`Backspace`/`Enter` remove it.
  - On a parameter: `+`/`=`/`.`/`>` step up, `-`/`_`/`,`/`<` step down,
    `Enter`/`Space` cycle.
  - On the **Content Packs** tab: `r` hot-reloads custom content from disk.
- **Radio tuner (`r`):** `←`/`→`, `Tab`/`Shift+Tab` or `h`/`l` switch band;
  `↑`/`↓` or `k`/`j` turn the dial; `Enter`/`Space` play the station under the
  needle (or stop it if it's already playing); `+`/`-` or `]`/`[` radio
  volume; `b` toggle air bubbler sounds; `m` mute or unmute all sound;
  `Esc`/`r`/`q` close and leave the radio playing.
- **Away summary:** `Enter`/`Space`/`q`/`Esc` dismiss.

The inspector card is pinned to the tank's top-left corner.

## Adding your own content

See the **[Custom Content & Modding Guide](docs/custom-content.md)** for the
complete schema reference (every field, enum, default and validation rule for
`[[species]]`, `[[plant]]`, and `[[decor]]`), four copy-paste recipes, ASCII
sprite & mirroring rules, and troubleshooting tips.

To get started right away, create one or more TOML files under your data
directory (`$XDG_DATA_HOME/termquarium/content/` if set):

```
~/.local/share/termquarium/content/
  species/*.toml   [[species]]  — fish and invertebrates
  plants/*.toml    [[plant]]    — living flora
  decor/*.toml     [[decor]]    — decorations
```

The smallest valid species is just this; every other table and key has a
default (a peaceful, diurnal, flake-eating community fish that scatters eggs):

```toml
[[species]]
id = "platy"
name = "Platy"

[species.sprite]
frames = [['><>']]
```

Or combine trait tables to build richer behaviours (air-gulping, territory,
schooling, grazing, bubble-nesting, and water comfort ranges):

```toml
[[species]]
id = "betta"
name = "Betta"
description = "Territorial labyrinth fish that builds bubble nests."

[species.sprite]
frames = [[' }<o>'], [' {<o>']]
anchor = { x = 3, y = 0 }
color = "light_magenta"

[species.movement]
locomotion_style = "glide"
preferred_zones = ["surface", "upper"]
surface_air_gulper = true
air_gulp_interval_ticks = 6000

[species.social]
social_mode = "territorial_solitary"
territorial_aggression = 0.8
long_finned = true

[species.breeding]
reproduction_mode = "bubble_nester"
parental_care = "guard_eggs_and_fry"
brood_size = [3, 6]

[species.stats]
temperature = { min = 24.0, max = 28.0 }
ph = { min = 6.5, max = 7.5 }
```

Save the file, open the Builder (`b`) → **Content Packs**, and press `r` to
hot-reload it into your running tank. Unknown keys and invalid values are
reported as non-fatal warnings in the Content Packs tab rather than crashing.
See [`docs/custom-content.md`](docs/custom-content.md) for the full guide and
`src/content/defaults/` for all built-in definitions.

## Project layout

```
docs/
  custom-content.md  Custom content & modding guide (schema, recipes, sprites)
src/
  main.rs            App: terminal setup, event loop, fixed-timestep stepping
  audio/
    mod.rs           AudioManager: non-blocking front end, audio thread that
                     owns the sound device, silent stand-in without the
                     `audio` feature
    sfx.rs           Procedural sound effects (bloops, noise, bells, clicks)
    radio.rs         Station catalog and radio.toml, stream worker (playlists,
                     HTTP, symphonia decode, ring buffer), ADTS fix-up
  sim/
    mod.rs           World: tank state, one step() of the whole ecosystem
    config.rs        Player settings (rates, heater, lighting, free build,
                     sound) and config.toml load/save
    events.rs        Sound cues queued by the sim for the audio front end
    builder.rs       Builder actions: live parameters, moving/removing
                     hardscape, content hot-reload
    entities.rs      Fish, life stages, colour variants, steering
    behavior.rs      Trait-driven everyday behaviour: schooling, group stress,
                     sleeping, sifting, perching, grazing, air gulps, glass
                     surfing, hiding, sparring, territory, fin nipping
    daylight.rs      Tank light clock and per-species activity cycles
    breeding.rs      Courtship, pair bonds, spawning, colour genetics, cap
    nesting.rs       Egg sites by reproduction mode, fanning, territory, fry
                     guarding, first-clutch egg eating
    predation.rs     Hunting by size class and predation style, cover
    care.rs          Food types and feeding, waste, ammonia, medicine, netting
    chemistry.rs     Heater, per-species comfort ranges, stress
    nutrition.rs     Diet log, nutrition variety, conditioning, growth
    flora.rs         Plant growth, spreading, overgrowth and trimming
    hardscape.rs     Decorations: placement, rendering, pH, shelter, perches
    invertebrates.rs Snails, shrimp, algae, egg clutches, Tank Points
    inspect.rs       Creature views, behaviour status and tooltips, picking
    storage.rs       JSON save/restore and offline catch-up
  content/
    mod.rs           ContentRegistry: built-ins + user TOML, never fails to load
    schema.rs        Serde schema for species / plants / decor
    validate.rs      Semantic checks with actionable error messages
    tests.rs         Content loading, override, and validation tests
    defaults/        Built-in species.toml, plants.toml, decor.toml
  ui/
    mod.rs           Tank, HUD, inspector, help, shop, feed and "away" modals,
                     lighting tints, aerator bubble streams
    builder.rs       Tabbed builder overlay (List + ListState rows)
    radio.rs         Radio tuner modal: band switch, dial, readout, VU bars
    sprites.rs       Multi-line ASCII sprite compilation, tinting, rendering
```

The simulation knows nothing about the terminal: the UI tells `World` the
interior size via `resize`, and every entity is clamped in bounds, so shrinking
the window can never push a fish out of the tank.

## Built by AI agents

This project was **created entirely by AI coding agents** — all of it:

- the simulation, UI, content system and tests in `src/`;
- the built-in species, plants and decorations in the TOML files;
- the commit history;
- this README.

A human set the direction, made the design decisions, and reviewed the output,
but wrote none of the source. Treat it as an AI-authored codebase: read it,
test it, and judge it on its merits rather than on assumptions about how (or by
whom) it was written.

## License

Released under the [MIT License](LICENSE) — you are free to use, modify and
redistribute this project, including commercially, as long as the copyright
notice is kept. See [`LICENSE`](LICENSE) for the full text.

[ratatui]: https://ratatui.rs
[crossterm]: https://github.com/crossterm-rs/crossterm
