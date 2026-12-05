# termquarium

A small, living aquarium for your terminal. `termquarium` is a real-time ASCII
fish tank written in Rust with [ratatui][ratatui] and [crossterm][crossterm].
Fish grow, get hungry, school, court, breed, fall sick, hunt and die, and the
tank carries on (more gently) while you're away.

```
╭───────────────────────────────────── termquarium ──────────────────────────────────────╮
│                                     _/\          _/\    _/\                            │
│                                 _/\=<=o>        ><=o>  ><=o>                           │
│                  /|            =<=o>                                                   │
│                >< o >                             ,>                                   │
│|^                \|                                                                    │
│|.-.         /|                                               /\_                       │
│|(@)       =< o >                                            <o=><                      │
│|`-'         \| *  /^\      (                  Y  /     *             /^\      |        │
│                {=-o__>=    (      *  /^\     / \/      {           =~o__><    (        │
│      *         {__         |      {><__o~= =/==/       {          / ___ \     (        │
│      {         {  \_       )      {     { /===/        }         / /   \ \    (        │
│      }        /}__~w~      )      {     }/=\|/\_\|/    } <=~  ~=>/_|   |_\|/  (   ~w~  │
│.,'..o'o....,'..,.o,..'o,,.....'.,._..,_.,,._oo.._o..o'_o,.,_.,.o,..,,o,_.,o..o...,..,o.│
│o:.o::°..o:.:.:..:.::0.:.:0.0.0::.°:.:o:o.0.:o°°::o.::°.:.::..:.o..:..::.:.:.:0.00::..::│
╰────────────────────────────────────────────────────────────────────────────────────────╯
 Tick 59 │ Temp 25.0 °C │ Water 99% │ pH 7.0 │ NH3 0.0 NO3 5 │ Fish 11 │ TP 0 │ 10:00
```

## Features

### Creatures
- **Seven built-in species:** Neon Tetra, Guppy, Angelfish and Corydoras
  Catfish, plus Nerite Snail, Mystery Snail and Cherry Shrimp.
- **Lifecycle and genetics:** fish pass through fry, juvenile, adult and elder
  stages. Fry inherit a colour variant (standard, gold, albino, pastel) from a
  parent, with a small chance of mutation.
- **Behaviour from traits, not species ids,** so custom species get the same
  behaviours: tight schools patrol the tank side to side, bottom dwellers sift
  and perch, grazers clean algae, shy fish hide, and stressed fish may surf the
  glass. Territorial chases and fin nipping are available as traits too.
- **Glass climbing:** snails crawl up and down the side glass with their own
  vertical sprites.
- **Bubble play:** contented Neon Tetras and Guppies sometimes ride and weave
  through bubbles, which eases stress and earns a few Tank Points.
- **Plant and hardscape climbing:** shrimp clamber up rooted plants, rocks,
  driftwood and caves to explore and graze, then come back down. Algae films
  over those surfaces too, faster in bright light and nitrate-rich water;
  grazers clean it off and trimming removes it with the cuttings.
- **Day and night:** a 24-hour tank clock (lights 08:00–20:00, dusk either
  side) drives diurnal, nocturnal, crepuscular and round-the-clock species.
- **Breeding:** healthy pairs court and reproduce according to their species:
  live birth, scattered eggs, spawning sites, or carried eggs and clutches for
  invertebrates. Angelfish bond for life, need a flat slate or broad leaf, and
  guard their eggs and fry.
- **Predation:** hungry hunters take fry, young invertebrates and sometimes
  small adults. Plants, moss and decorations give cover.
- **Inspector:** `Tab` or click a creature to see its age, hunger, health,
  stress, diet, what it is doing and what that says about the tank.

### Water and care
- **Chemistry:** temperature, water quality, pH, ammonia and nitrate. Waste and
  corpses release ammonia, a biofilter turns it into nitrate, plants absorb
  both, and a water change dilutes them and nudges pH toward neutral.
- **Comfort zones:** each species has preferred temperature and pH ranges.
  Lasting discomfort builds stress, which harms health and stops courtship.
- **Four foods:** Tropical Flakes (drift down), Sinking Cory Wafers (drop to
  the gravel), Frozen Bloodworms (a protein treat that fouls water if overfed)
  and Veggie Wafers. A varied diet built on each species' staple keeps fish
  colourful and fertile.
- **Upkeep:** feed, set the heater (20–30 °C), change water, treat sickness,
  net out the dead and trim overgrown plants.

### Plants, hardscape and Tank Points
- **Plants:** Vallisneria, Anacharis, Amazon Sword, Java Fern, Java Moss,
  Duckweed and Hornwort grow. Vallisneria, Amazon Sword and Java Fern send
  runners, Java Moss creeps as a mat and floating plants drift; Anacharis only
  grows upward. Dense surface mats dim the tank.
- **Hardscape:** River Rock, Flat Slate Stone, Driftwood Branch, Rock Cave,
  Castle, Treasure Chest and Air Stone provide shelter, perches, egg sites or
  bubbles; driftwood slowly lowers pH.
- **Tank Points:** earned over time and from trimming, and spent in the shop on
  fish, cleaners, plants and decorations.

### Builder, sound and radio
- **Builder** (`b`) has three tabs: **Aquascape & Spawn**, **Parameters** and
  **Content Packs**. Free Build mode places and spawns at no cost.
- **Settings** on the Parameters tab apply live: simulation speed, heater,
  lighting, hunger, waste, algae, sickness and breeding rates, predation, the
  offline catch-up cap, sound switches and volumes.
- **Content Packs** lists loaded species, plants and decorations, where each
  came from, and any loading warnings.
- **Sound effects** are synthesized in memory, including soft aerator bubbles.
- **Internet radio** (`r`) is a retro tuner with four bands (Lofi & Chill,
  Ambient, Classical, Synth & Retro) and streams from SomaFM, Nightride FM,
  Radio Swiss Classic, WCPE and BR-Klassik. It keeps playing after you close
  the tuner, and `d` docks a mini tuner at the right of the bottom panel (a
  small badge on its border when the terminal is too small). Without a sound
  device the tank runs silently.

## Saves and settings

Files live in `$XDG_DATA_HOME/termquarium/`, or `~/.local/share/termquarium/`:

| Path          | Contents                                                |
| ------------- | ------------------------------------------------------- |
| `save.json`   | The tank: creatures, eggs, plants, decor, water, points |
| `config.toml` | Settings                                                |
| `radio.toml`  | Your own stations (a commented starter is written)      |
| `content/`    | Custom species, plants and decorations                  |

The tank autosaves every 60 seconds and on a clean exit. Saves are written to a
temporary file and renamed into place. A save that can't be loaded is renamed to
`save.unreadable-<time>.json` and a new tank is started.

On start-up the tank catches up on the time it was closed (up to 24 hours by
default) at gentler rates, and shows a summary if you were gone at least a
minute.

Most settings are edited in the Builder's **Parameters** tab or the radio tuner.
Missing keys in `config.toml` use their defaults.

| Key                            | Default | Meaning                                  |
| ------------------------------ | ------- | ---------------------------------------- |
| `simulation_speed`             | `1.0`   | Tank time multiplier; `0` pauses         |
| `target_temperature_c`         | `25.0`  | Heater setting                           |
| `lighting_mode`                | `"auto"` | `auto`, `day`, `dusk` or `night`        |
| `hunger_decay`, `waste_growth`, `algae_growth`, `sickness_chance`, `breeding_rate` | `1.0` | Rate multipliers |
| `predation_enabled`            | `true`  | Whether predators hunt                   |
| `offline_catchup_cap_hours`    | `24`    | Catch-up limit; `0` disables it          |
| `free_build`                   | `false` | Sandbox mode (the save remembers it)     |
| `separation_scale`             | `1.0`   | Room between schooling fish (file only)  |
| `audio_enabled`, `sfx_enabled`, `bubbler_sfx_enabled` | `true` | Sound switches    |
| `sfx_volume`, `radio_volume`   | `0.6`, `0.7` | Volumes, `0.0`–`1.0`                |
| `radio_enabled`, `last_radio_station_id` | `false`, unset | Resume the radio at launch |
| `tuner_docked`                 | `false` | Compact tuner in the bottom panel        |

## Running and testing

You need a recent stable Rust toolchain — the crate uses **edition 2024**, so
**Rust 1.88+**.

```sh
cargo run --release
```

Run the test suite with:

```sh
cargo test
cargo test --no-default-features  # without audio dependencies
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

> `flake.nix` imports a devshell from a local path on the author's machine, so
> it won't evaluate elsewhere. Use plain `cargo` instead.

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
| `n` / `N`        | Next / previous station (tuner docked or radio on) |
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
  `d` dock or undock a compact tuner in the bottom panel;
  `Esc`/`r`/`q` close and leave the radio playing.
  With the tuner closed, `n`/`N` step through every station on all bands,
  retuning if the radio is on and otherwise just moving the dial.
- **Help (`?`) and away summary:** `Esc`/`q` close; `Enter`/`Space` also
  dismiss the away summary.

The inspector card is pinned to the tank's top-left corner.

## Custom content

Species, plants and decorations are TOML data. The built-ins are in
`src/content/defaults/`; add your own under the data directory:

```
~/.local/share/termquarium/content/
  species/*.toml   [[species]]  fish and invertebrates
  plants/*.toml    [[plant]]    living plants
  decor/*.toml     [[decor]]    decorations
```

A species needs only an `id`, a `name` and a sprite:

```toml
[[species]]
id = "platy"
name = "Platy"

[species.sprite]
frames = [['><>']]
```

An `id` matching a built-in replaces it. Press `r` on the Builder's **Content
Packs** tab to reload. Bad files or entries are skipped and listed there.

The **[Custom Content & Modding Guide](docs/custom-content.md)** covers the full
schema, recipes, sprite and glass-climbing art, and troubleshooting.

Radio stations go in `radio.toml` (restart to load). Each `[[station]]` takes
`id`, `name`, `category` (one of the four bands), `url` and an optional
`frequency_label`. Direct MP3, AAC and Ogg streams and `.pls`/`.m3u` playlists
work. URLs must start with `http://` or `https://`, and reusing a built-in
station's `id` replaces it.

## Project layout

```
Cargo.toml           Crate manifest and the `audio` feature
flake.nix            Author's Nix devshell (see Running and testing)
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
    surface.rs       Glass and floor contact for climbing creatures
    structures.rs    Climbable plants and hardscape, and the algae on them
    inspect.rs       Creature views, behaviour status and tooltips, picking
    storage.rs       JSON save/restore and offline catch-up
    testdata/        Old-format save used by compatibility tests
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

## Development

termquarium was built with AI coding agents under human direction and design
guidance, with human testing and review.

## License

Released under the [MIT License](LICENSE) — you are free to use, modify and
redistribute this project, including commercially, as long as the copyright
notice is kept. See [`LICENSE`](LICENSE) for the full text.

[ratatui]: https://ratatui.rs
[crossterm]: https://github.com/crossterm-rs/crossterm
