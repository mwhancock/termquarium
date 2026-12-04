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

### Ecology and food webs
- **Courtship and breeding** — well-fed, healthy adults circle a shared point
  trailing `<3` hearts, then spawn a brood of fry.
- **Predation** — big, hungry fish hunt fry, baby snails and shrimplets; prey
  shelter in plants and decorations, and fry dart for cover. Parents spare their
  own fry for a grace period.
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
  Driftwood Branches and Rock Caves from the shop. They give bottom-dwellers
  resting perches, provide egg-laying surfaces, and shelter shy fish — reducing
  their stress — while driftwood slowly leaches gentle tannins.

### Tank care and economy
- **Water chemistry** — quality, pH, ammonia (NH₃) and nitrate (NO₃) are all
  tracked. Uneaten food and waste foul the water and release ammonia, biofilter
  bacteria convert it to nitrate, plants absorb it back out, and a partial water
  change (`w`) dilutes it all and nudges pH back toward neutral.
- **Feeding** (`f`), **medicine** (`m`) and **maintenance** (`t`, `c`).
- **Tank Points economy and shop** (`s`) — earn points passively, spend them on
  fish, cleanups crew and plant cuttings.

### Persistence and "away" time
- **Autosave** every 60 seconds and on a clean exit to
  `~/.local/share/termquarium/save.json` (JSON), written atomically via a
  temp-file rename so a crash can't corrupt it. An unreadable save is moved
  aside rather than overwritten.
- **Offline catch-up** replays the time you were gone in coarse steps, capped at
  **24 hours** by default, and skips what only matters on screen. A summary
  modal shows how the tank fared while you were away.

### Everything is content
- Species, plants and decorations are **data**, not code. The built-ins live in
  `src/content/defaults/*.toml`; drop your own TOML into
  `~/.local/share/termquarium/content/{species,plants,decor}/` to add or retune
  content. A custom entry whose `id` matches a built-in replaces it.
- Loading **never fails**: bad files are skipped and reported in-game instead of
  crashing.
- Sprites, palettes, masks, animation, movement styles and diets are all
  described in TOML.

## Running it

You need a recent stable Rust toolchain — the crate uses **edition 2024**, so
**Rust 1.85+**.

```sh
cargo run --release
```

Run the test suite (there are 119 tests) with:

```sh
cargo test
```

> The included `flake.nix` pins the toolchain for the author's machine and
> references a local `path:` devshell, so it will not evaluate elsewhere. Plain
> `cargo` is the portable way to build.

## Controls

| Key            | Action                                    |
| -------------- | ----------------------------------------- |
| `q` / `Esc`    | Quit (or close the open modal)            |
| `?`            | Toggle help                               |
| `f`            | Drop food flakes                          |
| `w`            | Partial water change                      |
| `m`            | Give medicine to sick fish                |
| `c`            | Net out dead fish                         |
| `t`            | Trim overgrown plants                     |
| `s`            | Open the shop (spend Tank Points)         |
| `Tab`          | Inspect next living creature              |
| `Shift+Tab`    | Inspect previous living creature          |
| `Ctrl+C`       | Quit from anywhere                        |

In the shop: `↑`/`↓` choose, `Enter` buy, `s`/`Esc` close.

## Adding your own content

Create one or more TOML files under your data directory:

```
~/.local/share/termquarium/content/
  species/*.toml   [[species]]  — fish and invertebrates
  plants/*.toml    [[plant]]    — living flora
  decor/*.toml     [[decor]]    — decorations
```

A minimal species might look like this:

```toml
[[species]]
id = "betta"
name = "Betta"
description = "Territorial and colourful."
diet = ["flakes", "pellets"]

[species.sprite]
frames = [[' }<o>'], [' }<o>']]
anchor = { x = 3, y = 0 }
color = "light_magenta"

[species.movement]
style = "glide"
speed = 2.0
zones = ["middle"]

[species.stats]
lifespan_hours = 900.0
maturity_hours = 120.0
```

Only `id`, `name` and the art are required; everything else has a sensible
default. Unknown keys are **rejected** so a typo like `lifspan_hours` is
reported rather than silently ignored. See `src/content/schema.rs` for the full
schema and `src/content/defaults/` for worked examples.

## Project layout

```
src/
  main.rs            App: terminal setup, event loop, fixed-timestep stepping
  sim/
    mod.rs           World: tank state, one step() of the whole ecosystem
    config.rs        Player-tunable multipliers (speed, hunger, algae, …)
    entities.rs      Fish, life stages, colour variants, steering
    breeding.rs      Courtship, spawning, colour genetics, population cap
    predation.rs     Hunting, prey vulnerability, hiding
    care.rs          Feeding, waste, water chemistry, medicine, netting
    flora.rs         Plant growth, spreading, overgrowth and trimming
    hardscape.rs     Decorations: placement, rendering, pH, shelter, perches
    invertebrates.rs Snails, shrimp, algae, egg clutches, Tank Points
    inspect.rs       Read-only creature views and status for the inspector
    storage.rs       JSON save/restore and offline catch-up
  content/
    mod.rs           ContentRegistry: built-ins + user TOML, never fails to load
    schema.rs        Serde schema for species / plants / decor
    validate.rs      Semantic checks with actionable error messages
    defaults/        Built-in species.toml, plants.toml, decor.toml
  ui/
    mod.rs           Tank, HUD, inspector, help, shop and "away" modals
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
