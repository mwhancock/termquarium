# Custom Content & Modding Guide

Every species, plant, and decoration in `termquarium` is pure data defined in
TOML. The simulation never hard-codes behaviour by `id` — schooling, perching,
air-gulping, algae grazing, predation, courtship, nesting, plant cover, and
hardscape chemistry all come directly from the tables in your content files.

---

## Quickstart

### 1. Where custom files live

Drop one or more `.toml` files into your user data directory:

```text
~/.local/share/termquarium/content/
├── species/*.toml    [[species]]  — fish and invertebrates
├── plants/*.toml     [[plant]]    — living aquatic plants
└── decor/*.toml      [[decor]]    — hardscape and decorations
```

If `$XDG_DATA_HOME` is set to an absolute path, `termquarium` uses
`$XDG_DATA_HOME/termquarium/content/` instead. The three subdirectories
(`species/`, `plants/`, `decor/`) are created automatically on startup.

- Each `.toml` file may contain **one or many** entries (`[[species]]`,
  `[[plant]]`, or `[[decor]]`).
- Only `.toml` files (case-insensitive extension) directly inside each
  subdirectory are loaded, in alphabetical filename order.
- Each subdirectory only accepts its own top-level array key (`[[species]]` in
  `species/`, `[[plant]]` in `plants/`, `[[decor]]` in `decor/`). Entries of
  the wrong kind are ignored and reported as a warning.

### 2. Minimal example

Only `id`, `name`, and the art (`[species.sprite]`) are required — every other
table and field falls back to a sensible default (a peaceful, diurnal,
flake-eating community fish that scatters eggs):

```toml
# ~/.local/share/termquarium/content/species/platy.toml
[[species]]
id = "platy"
name = "Platy"

[species.sprite]
frames = [['><>']]
```

### 3. Overriding built-in definitions

Built-in definitions (from `src/content/defaults/*.toml`) are loaded first,
then your custom files are layered on top:

- **Overriding a built-in:** Give your custom entry the same `id` as a built-in
  (for example, `id = "neon_tetra"`, `id = "amazon_sword"`, or
  `id = "driftwood"`). Your definition cleanly replaces the built-in with no
  warning, so you can retune stats, sprites, or behaviour without modifying the
  binary.
- **Duplicate custom IDs:** If two custom entries share an `id` (either in the
  same file or across two files), the later definition wins (by alphabetical
  filename order, then file order) and a `Duplicate` warning is recorded so
  accidental collisions are easy to spot.

### 4. Hot-reloading without restarting

You do not need to quit `termquarium` to test edits:

1. Save your `.toml` file.
2. Press `b` in-game to open the **Builder** overlay.
3. Switch to the **Content Packs** tab with `←`/`→` or `Tab`.
4. Press `r` to reload all custom content from disk.

The HUD displays a summary such as
`Reloaded content: 10 species, 8 plants, 8 decor` (plus the warning count, if
any). Updated sprites, stats, and traits apply immediately. If you delete or
rename an `id` that already exists in your live tank, those existing entities
stay in the tank inert until their `id` is restored.

### 5. Non-fatal validation & error reporting

Content loading **never crashes the game**:

- **Strict field names:** Every table uses `#[serde(deny_unknown_fields)]`. A
  typo such as `lifspan_hours` or `social_type` fails parsing immediately
  instead of being silently ignored.
- **Fault isolation:** An unreadable or syntactically broken file is skipped
  (`Io` / `Parse` warning), while other files still load. Inside a valid TOML
  file, any single definition that fails semantic validation is skipped
  (`Invalid` warning), while the remaining valid definitions in that file still
  load.
- **Where warnings appear:** Open the **Builder** (`b`) → **Content Packs** tab.
  The top **Warnings** section lists every issue with its filename, offending
  `[id]`, and the exact field and reason. Highlight a warning row to read its
  full message in the bottom detail pane.

---

## Complete Schema Reference

Units throughout the schema:
- **Time:** in-game hours (except `frame_ticks` and `air_gulp_interval_ticks`,
  which are in simulation ticks at **10 ticks/second**).
- **Speed & distance:** terminal cells per second and terminal cells.
- **Scales:** stress, hunger, health, and water quality are on a `0.0`–`100.0`
  scale; fractions/chances are on a `0.0`–`1.0` scale.

### Shared Building Blocks

#### `ColorSpec`

Accepted anywhere a colour is expected (`color`, `palette` values):

| Format | Examples | Notes |
| --- | --- | --- |
| Named terminal colour | `"default"`, `"black"`, `"red"`, `"green"`, `"yellow"`, `"blue"`, `"magenta"`, `"cyan"`, `"gray"`, `"dark_gray"`, `"light_red"`, `"light_green"`, `"light_yellow"`, `"light_blue"`, `"light_magenta"`, `"light_cyan"`, `"white"` | Case-insensitive; spaces and hyphens are normalised to `_` (`"light-cyan"` and `"Light Cyan"` both work). `"grey"` and `"dark_grey"` are accepted aliases. `"default"` uses the terminal's foreground colour. |
| 24-bit RGB hex | `"#b98a52"`, `"#ff6600"` | Must be `#` followed by exactly 6 hex digits (`#rrggbb`). |

#### `Sprite`

Used by `[species.sprite]`, `[[plant.art.stages]]`, and `[decor.sprite]`.

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `frames` | `Array<Array<String>>` | *(required)* | Animation frames, each a list of lines top-to-bottom. Must have `>= 1` frame; each frame must have `>= 1` line; **all frames must have the exact same number of lines**; no control characters (no tabs); cannot be entirely blank. Draw art **facing right**; spaces are transparent. |
| `frame_ticks` | `u32` | `5` | Must be `>= 1`. Simulation ticks (0.1 s each) shown per frame. |
| `anchor` | `{ x = u16, y = u16 }` | `{ x = 0, y = 0 }` | 0-indexed cell from the sprite's top-left corner that sits on the entity's position. Must satisfy `x < width` and `y < height`. |
| `color` | `ColorSpec` | `"white"` | Base colour for all non-space cells not overridden by `mask`. |
| `palette` | `Table<String, ColorSpec>` | `{}` | Maps single non-space character keys (e.g. `r = "red"`) to colours for use in `mask`. |
| `mask` | `Array<String>` | `[]` | Optional colour mask laid over every frame. When non-empty, must have the same line count as `frames[0]`; every non-space character must be a key in `palette`. Spaces keep `color`. |
| `mirror` | `bool` | `true` | If `true`, auto-mirrors frames, `mask`, and `anchor.x` horizontally when facing left. Set to `false` for non-reversible art (such as text or icons). |
| `climb_up_frames` | `Array<Array<String>>` | `[]` | **Species only, optional.** Vertical pose for a creature clinging to the side glass, drawn on the **left** glass heading **up**: foot/belly in the left column, head at the top. Mirrored automatically for the right glass (whatever `mirror` says). Same frame rules as `frames`; may differ in size from `frames`. When omitted, a climber keeps its normal `frames` on the glass. See [Glass-climbing art](#glass-climbing-art). |
| `climb_down_frames` | `Array<Array<String>>` | `[]` | **Optional.** The pose heading **down** the left glass. Needs `climb_up_frames` and must be the same height. When omitted, `climb_up_frames` are flipped top to bottom. |
| `climb_mask` | `Array<String>` | `[]` | **Optional.** Colour mask for the climbing frames (one line per climbing art line, `palette` keys like `mask`). Flipped and mirrored with the art. Needs `climb_up_frames`. |

#### `Bounds` and `AnchorPoint`

- **`Bounds`:** `{ min = <number>, max = <number> }` — inclusive range (`min <= max`).
- **`AnchorPoint` (`[[decor.points]]`):** `{ name = String, x = u16, y = u16 }` —
  0-indexed coordinate inside the sprite (`x < width`, `y < height`) with a
  non-blank `name`.

---

### `[[species]]` (`FishSpeciesDef`)

Files live in `content/species/*.toml`. Describes both fish and cleaner
invertebrates.

#### Top-level fields

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `id` | `String` | *(required)* | Non-empty; only lowercase ASCII letters, digits, `_`, and `-` (`[a-z0-9_-]+`). Matching a built-in `id` overrides it. |
| `name` | `String` | *(required)* | Display name shown in the shop, builder, and inspector. Must not be blank. |
| `description` | `String` | `""` | Flavour/gameplay description shown in the builder. |
| `class` | `SpeciesClass` | `"fish"` | `"fish"` or `"invertebrate"`. Invertebrates are simulated on the substrate/glass, are exempt from fish diseases, and use invertebrate breeding modes. |
| `sprite` | `Sprite` | *(required)* | Adult/juvenile/elder art. Fish fry render as tiny animated 2-char sprites (`.>` / `,>`); invertebrate fry render as a single dimmed glyph. For fish, lowercase `'o'` automatically becomes `'x'` upon death. |
| `movement` | `[species.movement]` | *(see below)* | Locomotion, depth zones, daily cycle, and behavioural habits. |
| `social` | `[species.social]` | *(see below)* | Schooling, pairing, territory, and fin-nipping. |
| `diet_profile` | `[species.diet_profile]` | *(see below)* | Staple, supplemental, and tolerated foods, plus grazing/scavenging. |
| `predation` | `[species.predation]` | *(see below)* | Body size class and hunting behaviour. |
| `cleaning` | `[species.cleaning]` | *(see below)* | Passive algae and waste cleaning contribution. |
| `stats` | `[species.stats]` | *(see below)* | Lifespan, maturity, metabolism, water comfort ranges, and hardiness. |
| `breeding` | `[species.breeding]` | *(see below)* | Reproduction mode, pair bonding, parental care, and brood size. |
| `spawn_weight` | `f32` | `1.0` | Finite `>= 0.0`. Controls rarity and shop price (lower weight = higher Tank Point price). |
| `max_population` | `u16` | `0` | Per-species cap in a single tank. `0` means no per-species limit (still subject to the tank-wide cap of 1 creature per 40 water cells, clamped to 4–200). |

#### `[species.movement]` (`MovementDef`)

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `locomotion_style` | `LocomotionStyle` | `"cruise"` | See enum values below. For invertebrates, `"bottom_hop"` and `"dart_and_hover"` select the shrimp scuttler body plan; all other styles select the snail crawler body plan. |
| `speed` | `f32` | `2.0` | Finite `>= 0.0`. Adult cruising speed in cells/sec (scaled by life stage: Fry `0.65×`, Juvenile `0.90×`, Adult `1.0×`, Elder `0.75×`). |
| `speed_variance` | `f32` | `0.12` | `0.0`–`1.0`. How much individual fish differ from the species norm: each is permanently up to this share faster/slower, and turns more/less sharply. Derived from the fish's seed, so it survives save/load. `0.0` makes all fish identical. |
| `dash_speed_multiplier` | `f32` | `2.2` | `1.0`–`4.0`. Speed multiplier while dashing when spooked (tank-wide frights, bolting for cover or the glass) or when fry flee a hunter. `1.0` never dashes. |
| `dash_secs` | `f32` | `1.6` | Finite `>= 0.0`. Length of a dash in sim seconds (`0.0` never dashes). |
| `dash_cooldown_secs` | `f32` | `8.0` | Finite `>= 0.0`. Sim seconds after a dash ends before the fish can dash again. |
| `preferred_zones` | `Array<SwimZone>` | `[]` | Vertical/surface bands the species prefers; empty means anywhere in the water column. **No duplicate zones allowed.** |
| `activity_cycle` | `ActivityCycle` | `"diurnal"` | When the species is awake vs. resting. |
| `bottom_sifter` | `bool` | `false` | Periodically patrols the substrate nose-down sifting for sunken food. Also marks the species as a bottom-dweller (sensitive to substrate fouling). |
| `climbs_structures` | `bool` | *(by body plan)* | **Invertebrates only.** Climbs rooted plants and hardscape. Omitted: scuttlers (`bottom_hop`, `dart_and_hover`) do, crawlers don't. |
| `perch_on_hardscape` | `bool` | `false` | Rests on rocks/slate (`perch` points), egg surfaces, low rooted leaves, or the gravel — preferring to join nearby resting groupmates. |
| `surface_air_gulper` | `bool` | `false` | Darts to the surface periodically to gulp air (labyrinth fish, corydoras). Frequency scales up to **11×** as tank oxygen drops. |
| `air_gulp_interval_ticks` | `u32` | `30000` | Mean ticks between air gulps in clean, well-oxygenated water (`30000` ≈ 50 min at 10 ticks/s; `300` ≈ 30 s). **Must be `>= 1` when `surface_air_gulper = true`.** |
| `shyness` | `f32` | `0.0` | `0.0`–`1.0`. How readily a fish hides in tall plants or shelter decorations when startled, stressed (threshold drops from `70` at `shyness = 0` to `30` at `shyness = 1`), or near fish `>= 2` size classes larger while in a small group. `0.0` never hides. |
| `stress_glass_surf_threshold` | `f32` | `0.0` | `0.0`–`100.0`. Stress level above which the fish frantically surfs up and down the side glass. Any species with `> 0.0` also reacts to sudden water changes and temperature swings (`> 1.5 °C`). `0.0` disables glass surfing. |
| `plays_with_bubbles` | `bool` | `false` | Now and then rides and weaves through a nearby aerator stream or loose bubbles. Only awake, healthy, calm, well-fed non-fry fish play; food, courtship, hunting and frights cut it short. Playing eases stress and earns a few Tank Points. Fish only. |
| `bubble_play_chance` | `f32` | `0.15` | `0.0`–`1.0`. Chance of joining in during each 10 s spent near bubbles (off cooldown). Ignored unless `plays_with_bubbles = true`. |

**`LocomotionStyle` values:**
- `"cruise"` — steady cruising with gentle turns.
- `"glide"` — slow, stately motion with long straight runs.
- `"dart_and_hover"` — bursts of speed followed by near-stationary hovering pauses.
- `"undulate"` — slow, sinuous wriggle with higher vertical bob (loaches, eels).
- `"bottom_hop"` — short hops along the substrate with pauses (shrimp, gobies).
- `"wall_and_surface_cling"` — slow creeping along rocks, leaves, and glass (snails, suckermouths).

**`SwimZone` values:**
- `"surface"` (top 0–15% of water), `"upper"` (10–38%), `"middle"` (30–68%),
  `"lower"` (60–88%), `"bottom"` (78–100%; marks species as a bottom-dweller),
  `"hardscape_surface"` (55–100%, biased toward placed hardscape points),
  `"glass_wall"` (0–100%, hugs side walls; lets crawling invertebrates and
  fish such as plecos or otocinclus cling to and climb the left and right
  glass, drawn with their `climb_up_frames` while they're on it).

**`ActivityCycle` values** (tank clock: lights on `08:00–20:00`, dusk `06:30–08:00` and `20:00–21:30`, night `21:30–06:30`):
- `"diurnal"` — awake by day (`1.0`), winding down at dusk (`0.6`), rests at night (`0.15`).
- `"nocturnal"` — hides in caves/plants under bright light (`0.1`), active at dusk (`0.8`) and night (`1.0`).
- `"crepuscular"` — busiest at dawn/dusk (`1.0`), calmer in full day or full dark (`0.6`).
- `"cathemeral"` — equally active around the clock (`1.0`).

#### `[species.social]` (`SocialDef`)

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `social_mode` | `SocialMode` | `"solitary"` | See enum values below. |
| `school_radius` | `f32` | `10.0` | Finite `> 0.0`. Distance in cells within which same-species fish count as flock neighbours. |
| `separation_radius` | `f32` | sprite width `+ 1` | Finite `>= 0.0`. Horizontal cells within which `loose_group` and `tight_school` fish ease away from their own kind while cruising. The vertical distance keeps the sprite's proportion (default: height `+ 0.5`). `0` turns it off. Scaled by `separation_scale` in `config.toml`. |
| `min_comfort_group_size` | `u8` | `0` | Minimum living non-fry members of this species (itself included) before loneliness stress builds (up to +30 target stress). `0` or `1` means happy alone. **Values `> 1` are only valid when `social_mode` is `"loose_group"` or `"tight_school"`.** |
| `territorial_aggression` | `f32` | `0.0` | `0.0`–`1.0`. Drives three behaviours: (1) `territorial_solitary` adults claim a patch around a cave/hardscape spot and chase intruders out of a wider radius; (2) healthy flocking adults engage in brief, harmless sparring chases; (3) nesting parents defend a wider perimeter around their clutch. |
| `fin_nipper` | `bool` | `false` | When bored, crowded (`< 25%` tank capacity free), or underfed (`hunger > 50`), chases slower, `long_finned` tankmates within 12 cells and tears their fins (`+20` fin damage, `+10` stress per nip). |
| `long_finned` | `bool` | `false` | Marks the species as a target for faster `fin_nipper` tankmates. |

**`SocialMode` values:**
- `"solitary"` — keeps to itself.
- `"loose_group"` — shoals loosely with same-species neighbours.
- `"tight_school"` — schools tightly, matching schoolmates' heading and position.
- `"pair_bonding"` — bonds for life with its first mate and stays near it (implies lifelong pairing even if `breeding.requires_pair_bond` is `false`).
- `"territorial_solitary"` — adults claim a territory (preferring a nearby cave or hardscape spot) and chase intruders away when `territorial_aggression > 0`.

#### `[species.diet_profile]` (`DietProfile`)

| Field | Type | Default (table omitted) | Default (table present) | Validation / Notes |
| --- | --- | --- | --- | --- |
| `staple_foods` | `Array<DietFood>` | `["flakes", "micro_pellets"]` | `["flakes"]` | Everyday foods the species thrives on. |
| `supplemental_foods` | `Array<DietFood>` | `["bloodworms", "algae_wafers"]` | `[]` | Occasional extras (8–40% of recent meals maximizes nutrition variety at 100; bloodworms also add breeding conditioning). |
| `tolerated_foods` | `Array<DietFood>` | `["sinking_wafers"]` | `[]` | Only eaten when `hunger > 55.0`, granting `60%` nutrition; living solely on tolerated foods drops nutrition variety and drains health. |
| `grazes_tank_algae` | `bool` | `false` | `false` | Actively seeks and rasps algae patches off the glass and gravel, and off plants and hardscape if it can reach them (invertebrates need `movement.climbs_structures`). Required if `"biofilm_algae"` is in any food list. If `true` without listing `"biofilm_algae"`, grazed algae counts as a supplement. |
| `scavenges_detritus` | `bool` | `false` | `false` | Invertebrates pick up settled waste particles for food. |

> **Watch out for the partial-table default:** If you write a `[species.diet_profile]`
> header and omit `staple_foods`, `staple_foods` still defaults to `["flakes"]`.
> If you also list `"flakes"` in `tolerated_foods` (or `supplemental_foods`),
> validation will reject the duplicate! Always set `staple_foods` explicitly
> whenever you declare `[species.diet_profile]`.

**`DietFood` values & player feed keys:**

| `DietFood` value | Feed key | In-game food & physics |
| --- | --- | --- |
| `"flakes"` | `1` | Tropical Flakes — float briefly, then drift down slowly through midwater. |
| `"micro_pellets"` | `1` | Dropped alongside Tropical Flakes (if both are listed, the better fit applies). |
| `"sinking_wafers"` | `2` | Sinking Cory Wafers — drop straight to the gravel; eaten over multiple bites. |
| `"bloodworms"` | `3` | Frozen Bloodworms — wriggle down midwater; high-protein treat that brightens colours and boosts fertility, but rots fast. |
| `"algae_wafers"` | `4` | Veggie Wafers — sink to the bottom; greens for grazers and omnivores. |
| `"biofilm_algae"` | *(tank)* | Algae grazed directly off the glass, substrate, plants and hardscape. Requires `grazes_tank_algae = true`. |

**Diet validation rules:**
- Each `DietFood` may appear in **at most one** of the three lists.
- Listing `"biofilm_algae"` requires `grazes_tank_algae = true`.
- A species cannot have an empty diet: it must list at least one food, OR enable
  `grazes_tank_algae = true`, OR enable `scavenges_detritus = true`.

#### `[species.predation]` (`PredationDef`)

Only `class = "fish"` adults and elders hunt (and only when `predation_enabled`
is on in settings and no dropped food is within foraging range).

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `size_class` | `SizeClass` | `"small"` | `"tiny"` (rank 1, <3 cm), `"small"` (rank 2, 3–6 cm), `"medium"` (rank 3, 6–15 cm), `"large"` (rank 4, >15 cm). Determines what prey it can swallow and which fish scare shy smaller species (`rank >= prey_rank + 2`). |
| `predation_style` | `PredationStyle` | `"opportunistic_fry"` | See enum values below. |
| `predation_hunger_threshold` | `f32` | `70.0` | `0.0`–`100.0`. Hunger above which the fish hunts fry/invertebrates. (Ambush piscivores still require hunger `>= max(threshold, 70.0)` before hunting adult fish.) |
| `predation_radius` | `f32` | `8.0` | Finite `> 0.0` for hunting styles (`>= 0.0` when `predation_style = "none"`). Sight radius in cells for spotting exposed prey. |

**`PredationStyle` values:**
- `"none"` — never hunts.
- `"opportunistic_fry"` — chases exposed fish fry, baby shrimp, and (if big enough: `size_class >= "small"`) baby snails or young shrimp.
- `"ambush_piscivore"` — stalks slowly unnoticed until close range, then strikes. Hunts fry, baby snails, and juvenile shrimp above `predation_hunger_threshold`, and hunts **adult fish at least 2 size classes smaller** once hunger exceeds `max(predation_hunger_threshold, 70.0)`.
- `"snail_hunter"` — hunts fry, young shrimp, and shelled snails whose `size_class` is no larger than its own.

*(Prey inside dense plants or shelter decorations are hidden from hunters, and
parents spare their own fry for a 900-second kin grace period.)*

#### `[species.cleaning]` (`CleaningDef`)

Passive water-quality stabilisation contributed by each living adult (and used
during offline catch-up). All zero for most fish; non-zero for cleaners like
corydoras, otocinclus, snails, and shrimp.

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `algae_per_hour` | `f32` | `0.0` | Finite `>= 0.0`. Algae cleaning rating per adult per hour. |
| `waste_per_hour` | `f32` | `0.0` | Finite `>= 0.0`. Waste cleaning rating per adult per hour. |

#### `[species.breeding]` (`BreedingDef`)

To start courting, two healthy adult fish of the same species must have
`health > 80`, `hunger < 25`, `stress < 40`, `breed_cooldown <= 0`, and tank
`water_quality > 70`.

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `reproduction_mode` | `ReproductionMode` | `"egg_scatterer"` | See enum values and class rules below. |
| `requires_pair_bond` | `bool` | `false` | Fish only. Bonds for life with its first mate and courts no other while that mate lives. **Forbidden on invertebrates.** |
| `parental_care` | `ParentalCare` | `"none"` | Fish egg-laying modes only: `"none"`, `"fan_and_guard_eggs"`, or `"guard_eggs_and_fry"`. **Forbidden on invertebrates, `"livebearer"`, and `"none"`.** |
| `inexperienced_clutch_eat_chance` | `f32` | `0.0` | `0.0`–`1.0`. Probability over the 600 s incubation that a stressed (`mean stress > 30`) first-time pair eats its own first clutch. **Must be `0.0` unless `reproduction_mode` lays fish eggs.** |
| `brood_size` | `[u8, u8]` | `[1, 3]` | `[min, max]` offspring per spawning (`0`–`255`; legacy `{ min = .., max = .. }` table also accepted). Must have `min <= max`. When `reproduction_mode != "none"`, `max` must be `>= 1`. |
| `chance_per_hour` | `f32` | `0.02` | `0.0`–`1.0`. Base hourly chance that a ready pair (or mature invertebrate) breeds, multiplied by fertility and `config.breeding_rate`. |
| `cooldown_hours` | `f32` | `48.0` | Finite `>= 0.0`. In-game hours before the same adult can breed again. |

**`ReproductionMode` values:**

| Mode | Valid `class` | How it works in the tank |
| --- | --- | --- |
| `"none"` | Both | Does not breed (e.g. Nerite Snails in freshwater). |
| `"egg_scatterer"` | Fish | Scatters eggs in the nearest plant cover (within 25 cells, or open water); eggs hatch after 600 sim seconds. |
| `"broad_leaf_or_slate_spawner"` | Fish | **Requires a free `egg_surface`** (a plant with `effects.egg_surface = true` or a decoration with a `"egg_surface"` point). Pairs court beside it and won't spawn without one. |
| `"cave_spawner"` | Fish | **Requires a free cave** (a decoration with a `"shelter"` point). Pairs court beside it and won't spawn without one. |
| `"bubble_nester"` | Fish | Builds a bubble nest at the surface (`y = 0`), preferring underneath floating plants if any exist nearby. |
| `"livebearer"` | Both | Releases free-swimming fry (or young invertebrates) directly with no egg clutch. |
| `"invertebrate_clutch"` | Invertebrate | Lays an egg clutch on the glass near the waterline; hatches after 3 in-game hours. |
| `"berried_carrier"` | Invertebrate | Carries visible pink eggs (`o`) under its tail for 2 in-game hours before releasing young. |

**`ParentalCare` values (fish egg-laying modes only):**
- `"none"` — parents swim away; eggs hatch unguarded.
- `"fan_and_guard_eggs"` — both parents hover over the clutch fanning it and chase intruders off until hatching (600 sim s).
- `"guard_eggs_and_fry"` — guards the clutch, then herds and defends the fry for another 900 sim s after hatching.

#### `[species.stats]` (`SpeciesStats`)

Life stages derive automatically from `maturity_hours` and `lifespan_hours`:
- **Fry:** `age < 0.25 × maturity_hours`
- **Juvenile:** `0.25 × maturity_hours <= age < maturity_hours`
- **Adult:** `maturity_hours <= age < 0.80 × lifespan_hours`
- **Elder:** `age >= 0.80 × lifespan_hours`

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `lifespan_hours` | `f32` | `720.0` | Finite `> 0.0`. Expected lifespan in in-game hours. |
| `maturity_hours` | `f32` | `72.0` | Finite `>= 0.0` and **strictly `< lifespan_hours`**. Age when it reaches adulthood and can breed. |
| `hunger_per_hour` | `f32` | `4.0` | Finite `>= 0.0`. Hunger gained per hour (0–100 scale; 100 = starving). |
| `waste_per_hour` | `f32` | `0.5` | Finite `>= 0.0`. Waste produced per hour in water-quality points. |
| `temperature` | `{ min = f32, max = f32 }` | `{ min = 22.0, max = 28.0 }` | Finite `min <= max` (°C). Outside this range, temperature stress ramps up (maxing out 3 °C past the edge). |
| `ph` | `{ min = f32, max = f32 }` | `{ min = 6.0, max = 8.0 }` | Finite `0.0 <= min <= max <= 14.0`. Outside this range, pH stress ramps up (maxing out 0.8 pH units past the edge). |
| `ammonia_sensitivity` | `f32` | `1.0` | Finite `>= 0.0`. Multiplier on ammonia stress (and on substrate-fouling stress for bottom-dwellers). `2.0` = twice as sensitive; `0.0` = immune. |
| `min_water_quality` | `f32` | `40.0` | `0.0`–`100.0`. Below this water quality the creature suffers water-quality stress. |
| `sickness_resistance` | `f32` | `0.5` | `0.0`–`1.0`. `0.0` catches illness easily when stressed; `1.0` never falls sick. |

---

### `[[plant]]` (`PlantSpeciesDef`)

Files live in `content/plants/*.toml`.

#### Top-level fields

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `id` | `String` | *(required)* | Non-empty, `[a-z0-9_-]+`. Matching a built-in `id` replaces it. |
| `name` | `String` | *(required)* | Display name. Must not be blank. |
| `description` | `String` | `""` | Description shown in the builder. |
| `art` | `[plant.art]` | *(required)* | Tagged by `style = "segmented"` or `style = "staged"` (see below). |
| `placement` | `PlantPlacement` | `"rooted"` | `"rooted"`, `"floating"`, or `"attached"`. |
| `growth` | `[plant.growth]` | *(see below)* | Growth speed, runner spreading, lifespan, and temperature comfort range. |
| `effects` | `[plant.effects]` | *(see below)* | Waste/nitrate absorption, algae suppression, egg surfaces, and fry cover. |
| `spawn_weight` | `f32` | `1.0` | Finite `>= 0.0`. Controls initial tank seeding odds (for `"rooted"` plants) and shop cutting price. |

#### `[plant.art]` (`PlantArt`)

Choose one of two styles via `style`:

**1. `style = "segmented"` (`SegmentedArt`)** — a single-column swaying stem that grows upward one row at a time:

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `style` | `"segmented"` | *(required)* | Selects segmented stem rendering. |
| `sway` | `Array<char>` | *(required)* | Must contain `>= 1` single-character string (e.g. `['(', '\|', ')']`). No control characters (no tabs). Segments cycle through these glyphs in a sine wave. |
| `tip` | `char` | *(none)* | Optional glyph for the topmost segment (e.g. `'*'`). No control characters. |
| `color` | `ColorSpec` | `"white"` | Stem colour (drawn bold). |
| `height` | `{ min = u16, max = u16 }` | *(required)* | `min <= max` and `max >= 1`. Planted at `min` segments and grows up to `max` (clamped to leave the surface row free). |

**2. `style = "staged"` (`StagedArt`)** — discrete multi-line sprites from seedling to mature plant:

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `style` | `"staged"` | *(required)* | Selects staged sprite rendering. |
| `stages` | `Array<Sprite>` | *(required)* | Written as repeated `[[plant.art.stages]]` tables. Must contain `>= 1` stage; every stage is validated with the full `Sprite` rules. Stage `0` is the cutting/seedling; the last stage is mature. |

#### `placement` (`PlantPlacement`) — Substrate vs. Floating

| Value | Behaviour in simulation |
| --- | --- |
| `"rooted"` | Anchored to the substrate (the top of the ground in its column, which is the bottom water row on a flat floor and higher on a sculpted mound). Auto-seeded in new tanks proportionally to `spawn_weight`. Dissolves nearby settled waste particles (`±2.5` columns) as roots take up nutrients. Counts toward **height overgrowth** (`> 75%` of water rows) and **floor coverage overgrowth** (`> 45%` of tank width). |
| `"floating"` | Anchored to the water surface (`row 0`). Not auto-seeded; buy or place in the shop/builder. Gets an **extra nitrate and ammonia drawdown bonus** (see below) and serves as a preferred anchor for `bubble_nester` fish. Counts toward **surface canopy overgrowth** (`> 40%` of tank width). |
| `"attached"` | Currently anchors on the ground like `"rooted"` (including on a sculpted mound), except it is not auto-seeded in new tanks. Reserved for future attachment onto decoration `"plant"` anchor points. |

#### `[plant.growth]` (`PlantGrowth`)

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `growth_per_hour` | `f32` | `0.25` | Finite `>= 0.0`. Segments (for `segmented`) or stage units (for `staged`) gained per hour at normal nutrients, temperature, and light. Outside `temperature`, growth slows to `35%`. |
| `spread_chance_per_hour` | `f32` | `0.0` | `0.0`–`1.0`. Hourly chance that a mature plant (`>= 35%` of height span for `segmented`, or final stage for `staged`) spreads a new plant into open space, placed according to `spread_mode`. |
| `spread_mode` | `SpreadMode` (optional) | *(by placement)* | `"none"`, `"runners"`, `"horizontal_mat"` or `"surface_drift"` (see below). Omitted: `"surface_drift"` for floating plants, `"runners"` otherwise. |
| `spread_distance` | `u16` (optional) | `3` runners, `8` drift | Must be `>= 1`. Furthest an offshoot lands from its parent, in columns. Ignored by `"horizontal_mat"`. |
| `max_count` | `u16` (optional) | *(none)* | Must be `>= 1`. Spreading stops once the tank holds this many of the species. |
| `lifespan_hours` | `f32` (optional) | *(none / indefinite)* | If set, must be finite `> 0.0`. Plant dies back and disappears after this many in-game hours (e.g. Duckweed `300.0`). |
| `temperature` | `{ min = f32, max = f32 }` | `{ min = 20.0, max = 30.0 }` | Finite `min <= max` (°C). Growth slows to `35%` outside this range. |

**`SpreadMode` values:**

| Value | How offshoots are placed | Built-in examples |
| --- | --- | --- |
| `"none"` | Never spreads; the plant only grows. | Anacharis |
| `"runners"` | A random open column within `spread_distance`. | Vallisneria, Amazon Sword, Java Fern |
| `"horizontal_mat"` | Right beside the parent's left or right edge. | Java Moss |
| `"surface_drift"` | A random open column within `spread_distance`. | Duckweed, Hornwort |

An offshoot never overlaps another plant in the same layer (surface or
substrate), so a crowded tank stops spreading.

#### `[plant.effects]` (`PlantEffects`)

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `waste_absorption_per_hour` | `f32` | `0.0` | Finite `>= 0.0`. Base absorption at full maturity (scaled by maturity `0.2..=1.0`). Stabilises water quality (`+8.0 × absorption / h`), draws down **nitrate** (`-2.5 × absorption / h`, plus an extra `-3.5 × absorption / h` for `"floating"` plants), and draws down **ammonia** (`-0.12 × absorption / h`, plus an extra `-0.35 × absorption / h` for `"floating"` plants). |
| `algae_suppression` | `f32` | `0.0` | `0.0`–`1.0`. Fraction by which one mature plant slows glass and gravel algae and makes new patches on plants and hardscape less likely. Sums across all visible plants, capped at `0.75` (75% suppression) tank-wide. |
| `edible` | `bool` | `false` | Metadata flag for edible flora (validated and saved; reserved for herbivore grazing). |
| `egg_surface` | `bool` | `false` | If `true`, broad leaves act as spawning surfaces for `broad_leaf_or_slate_spawner` fish (and as resting spots for `perch_on_hardscape` fish). |
| `shelters_fry` | `bool` | `false` | If `true`, even a single lone plant of this species shields fry and baby shrimp from predators (e.g. Java Moss). |

#### Plant Cover, Overgrowth & Trimming Mechanics

- **Shelter & cover:** A visible plant provides predator-blocking cover if **any**
  of the following holds:
  1. `effects.shelters_fry = true` (works even as a lone carpet plant);
  2. Another visible plant sits within `4` columns (forming a cluster);
  3. It is a `segmented` stem at least `5` rows tall; or
  4. It is a `staged` sprite at least `3` cells wide and `2` rows tall.
- **Overgrowth & light dimming:** A tank is overgrown when any rooted plant
  exceeds `75%` of tank water height, rooted floor coverage exceeds `45%` of
  tank width, or floating surface coverage exceeds `40%` of tank width.
  Overgrowth dims tank light (down to a minimum of `35%`, slowing further
  growth) and turns dense canopies into swimming-lane obstacles.
- **Trimming (`t`):** Cuts tall stems back to `45%` of tank height (or drops
  overgrown staged plants by 1 stage), thins crowded floor growth down to `35%`
  and crowded floating mats down to `28%`, restores light, and awards Tank
  Points for the trimmings.

#### Algae and climbing on plants and hardscape

Rooted and attached plants, and decorations, can be fouled and climbed wherever
their drawn cells connect to the substrate. Floating plants can't.

- Algae on them grows faster in bright light and nitrate-rich water, and obeys
  the `algae_growth` setting. At most `30` patches exist at once, separate from
  the limit for glass and gravel.
- Every plant fouls at the same rate. A decoration's rate comes from
  `stats.algae_buildup_per_hour`.
- Trimming a plant removes the algae on the parts cut off.
- Which invertebrates climb is set by `movement.climbs_structures`. Of the
  built-ins, only Cherry Shrimp do.
- On a sculpted floor, decorations and rooted plants are climbed and fouled
  where they now stand, on top of the mound.

---

### `[[decor]]` (`DecorationDef`)

Files live in `content/decor/*.toml`.

#### Top-level fields

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `id` | `String` | *(required)* | Non-empty, `[a-z0-9_-]+`. Matching a built-in `id` replaces it. |
| `name` | `String` | *(required)* | Display name. Must not be blank. |
| `description` | `String` | `""` | Description shown in the builder. |
| `sprite` | `Sprite` | *(required)* | Full `Sprite` definition. For substrate hardscape, set `anchor.y = height - 1` so it rests flush on the gravel. |
| `placement` | `[decor.placement]` | *(see below)* | Vertical zone, draw layer, and count limit. |
| `points` | `Array<AnchorPoint>` | `[]` | Written as repeated `[[decor.points]]` tables. Named sprite cells used by the simulation (see below). |
| `stats` | `[decor.stats]` | *(see below)* | Shelter, aeration bubbles, water quality, pH/tannin drift, and stress relief. |

#### `[decor.placement]` (`DecorPlacement`)

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `zone` | `Zone` | `"bottom"` | Vertical anchor band: `"surface"` (`row 0`), `"upper"` (`25%` down), `"middle"` (`50%` down), `"lower"` (`75%` down), or `"bottom"` (substrate row). |
| `layer` | `Layer` | `"background"` | `"background"` (fish swim in front of it — rocks, driftwood, caves, castles) or `"foreground"` (drawn in front of fish — air stones, treasure chests). |
| `max_count` | `u16` | `0` | Maximum instances allowed in one tank. `0` = unlimited. |

#### Decorations on a sculpted floor

Players can pile up mounds and dig dips in the tank floor (`e` in-game, or
*Sculpt substrate…* in the Builder's **Aquascape & Spawn** tab). The floor is a
height per column, from `0` (flat) up to `8` rows, and never more than a third
of the water depth. Your content needs no extra fields for it. The `[decor.*]`
tables are unchanged, and a `[[decor]]` entry behaves like this:

- **`zone = "bottom"`** decorations stand on top of the ground at their
  *anchor column*, so their sprite, `[[decor.points]]` (perches, shelter, plant
  spots, bubbles) and the algae on them all rise and fall with the mound. Only
  that one column is measured, so a wide piece on a steep slope can overhang
  the lower side.
- **Every other zone** (`"surface"`, `"upper"`, `"middle"`, `"lower"`) hangs at
  its fixed depth and ignores the floor.
- Re-sculpting under a placed piece moves it to the new ground straight away.
  The piece's own column in the save never changes.

Rooted plants ride the same ground. A plant on a mound sees a shorter tank
above it, so its stems and stage art are drawn from the top of the mound.
Floating plants ignore the floor.

Because the lift comes from `anchor`, the advice under **Anchor points &
coordinates** matters more than ever: with `anchor.y = height - 1` a piece rests
flush on the ground wherever it is placed.

#### Built-in rock and wood variants

The built-in `decor.toml` ships fourteen pieces. These are the ones to copy
from when you want your own shape:

| `id` | Name | Notes |
| --- | --- | --- |
| `rock` | River Rock | Small stone with `perch`, `plant` and `shelter` points. |
| `boulder` | Boulder | Big rounded rock with `perch`, `plant` (a moss ledge) and `shelter` points. |
| `pebbles` | Pebble Cluster | Low `foreground` scatter with a `perch` point, for corydoras. |
| `rock_spire` | Rock Spire | Tall and narrow, breaks up the skyline; `perch` and `plant` points. |
| `flat_slate` | Flat Slate Stone | Flat; `egg_surface` and `perch` points for slate spawners. |
| `rock_cave` | Rock Cave | `shelter` point, so it counts as a spawning cave. |
| `driftwood` | Driftwood Branch | Leans right; `shelter` point; lowers pH (`ph_per_hour = -0.05`). |
| `driftwood_left` | Driftwood Branch (left) | The same size, leaning the other way. |
| `branch_twig` | Twig Branch | Small fork; `plant` and `shelter` points, light tannins. |
| `root_tangle` | Root Tangle | Wide mangrove roots with three shelter slots. |
| `fallen_log` | Fallen Log | Hollow log lying on its side with a `shelter` point. |
| `castle`, `treasure_chest`, `air_stone` | | Ornaments. The chest and air stone are `foreground` and have a `bubbles` point. |

The first six ids have been in the game since the beginning, so existing tanks
and custom packs keep working. Decorations are not flipped when placed. A
mirrored layout needs a separate entry, as `driftwood_left` is for `driftwood`.
To tweak a built-in, give your entry the same `id` and it replaces it.

#### `[[decor.points]]` (`AnchorPoint`)

Each entry has `name` (non-blank string), `x` (`0..width`), and `y` (`0..height`),
measured from the top-left corner of `sprite`.

| Recognized `name` | Simulation effect |
| --- | --- |
| `"bubbles"` | Emits rising bubble particles when `stats.bubbles_per_minute > 0`. **Required if `bubbles_per_minute > 0`.** |
| `"shelter"` | Marks the decoration as hiding cover for shy fish and fry, **and** registers it as a valid spawning cave for `cave_spawner` fish. |
| `"perch"` | Registers a resting perch for `perch_on_hardscape = true` bottom-dwellers (e.g. Corydoras). |
| `"egg_surface"` | Registers an egg-laying surface for `broad_leaf_or_slate_spawner` fish (e.g. Angelfish) and a resting spot for perchers. |
| `"plant"` | Marks a hardscape spot (used by `hardscape_surface` wanderers and future attached plants). |

#### `[decor.stats]` (`DecorStats`)

| Field | Type | Default | Validation / Notes |
| --- | --- | --- | --- |
| `shelter_capacity` | `u16` | `0` | Any value `> 0` (or a `"shelter"` point) makes the decoration's footprint provide predator cover for fry and hiding fish. Also increases shop price. *(Note: `cave_spawner` breeding specifically checks for a `"shelter"` point in `[[decor.points]]`.)* |
| `bubbles_per_minute` | `f32` | `0.0` | Finite `>= 0.0`. Bubble emission rate. **Requires a `[[decor.points]]` entry with `name = "bubbles"` when `> 0.0`.** Any placed decoration with `bubbles_per_minute > 0` boosts tank oxygen by `+0.25` (reducing air-gulping). |
| `algae_buildup_per_hour` | `f32` | `0.0` | Finite `>= 0.0`. How readily algae fouls it: `0.35` fouls like a plant, `0` never fouls, effect capped at 3x. |
| `water_quality_per_hour` | `f32` | `0.0` | Finite (may be positive or negative). Water-quality points added (or removed) per in-game hour (e.g. `0.5` on an Air Stone). |
| `ph_per_hour` | `f32` | `0.0` | Finite (may be negative or positive). Continuous pH shift per hour, balanced against natural tap-water buffering (`0.10/h` toward neutral pH `7.0`). Equilibrium pH is `7.0 + sum(ph_per_hour) / 0.10`, clamped to `5.5`–`8.5`. For example, one driftwood piece at `-0.05` settles around **pH 6.5**; crushed coral at `+0.06` settles around **pH 7.6**. |
| `stress_reduction` | `f32` | `0.0` | `0.0`–`1.0`. Fraction of stress reduced for shy fish sheltering within `5` cells of the decoration (or its `"shelter"` point). |

---

## Worked Copy-Paste Recipes

Every recipe below is complete, validated against `termquarium`'s schema, and
ready to drop into `~/.local/share/termquarium/content/`. After saving, open the
Builder (`b`) → **Content Packs** → press `r` to load them immediately.

### Recipe 1: Tight-Schooling Nano Fish (Cardinal Tetra)

Save as `~/.local/share/termquarium/content/species/cardinal_tetra.toml`.
Demonstrates tight schooling, group-size comfort stress, dart-and-hover
locomotion, high shyness, soft acidic water preferences, and a two-colour
sprite mask.

```toml
[[species]]
id = "cardinal_tetra"
name = "Cardinal Tetra"
description = "A vivid tight-schooling nano fish with a full-length scarlet belly and electric-blue stripe."
spawn_weight = 2.5
max_population = 20

[species.sprite]
frames = [
  ['><=o>'],
  ['=<=o>'],
]
frame_ticks = 4
anchor = { x = 2, y = 0 }
color = "light_blue"
palette = { r = "light_red", e = "white" }
mask = ['rrre ']

[species.movement]
locomotion_style = "dart_and_hover"
speed = 4.2
preferred_zones = ["middle", "upper"]
activity_cycle = "diurnal"
shyness = 0.85

[species.social]
social_mode = "tight_school"
school_radius = 9.0
min_comfort_group_size = 6
territorial_aggression = 0.05

[species.diet_profile]
staple_foods = ["micro_pellets", "flakes"]
supplemental_foods = ["bloodworms"]
tolerated_foods = ["sinking_wafers", "algae_wafers"]

[species.predation]
size_class = "tiny"
predation_style = "opportunistic_fry"
predation_hunger_threshold = 75.0
predation_radius = 9.0

[species.breeding]
reproduction_mode = "egg_scatterer"
parental_care = "none"
brood_size = [2, 5]
chance_per_hour = 0.008
cooldown_hours = 72.0

[species.stats]
lifespan_hours = 700.0
maturity_hours = 60.0
hunger_per_hour = 5.0
waste_per_hour = 0.2
temperature = { min = 23.0, max = 27.0 }
ph = { min = 5.8, max = 6.8 }
ammonia_sensitivity = 1.3
min_water_quality = 55.0
sickness_resistance = 0.45
```

### Recipe 2: Territorial Labyrinth Bubble-Nester (Betta)

Save as `~/.local/share/termquarium/content/species/betta.toml`.
Demonstrates `territorial_solitary` territory defence, surface air-gulping
(`surface_air_gulper = true`), `bubble_nester` spawning under floating plants,
`guard_eggs_and_fry` parental care, `long_finned` vulnerability to fin-nippers,
and a 3-line multi-colour sprite.

*(Want a **cave-spawner** instead, like a Bristlenose Pleco? Change
`reproduction_mode = "cave_spawner"`, `parental_care = "fan_and_guard_eggs"`,
`preferred_zones = ["bottom", "hardscape_surface"]`, and make sure the tank has
a decoration with a `"shelter"` point.)*

```toml
[[species]]
id = "betta"
name = "Siamese Fighting Fish"
description = "A flowing-finned territorial labyrinth fish that gulps surface air and guards a bubble nest."
spawn_weight = 1.2
max_population = 3

[species.sprite]
frames = [
  [' ~/\  ', '}}<=o>', ' ~/v  '],
  [' -/\  ', '{{<=o>', ' -/v  '],
]
frame_ticks = 7
anchor = { x = 3, y = 1 }
color = "light_magenta"
palette = { f = "light_blue", e = "white" }
mask = [
  ' fff  ',
  'ff  e ',
  ' fff  ',
]

[species.movement]
locomotion_style = "glide"
speed = 1.8
preferred_zones = ["surface", "upper"]
activity_cycle = "diurnal"
surface_air_gulper = true
air_gulp_interval_ticks = 6000
shyness = 0.25

[species.social]
social_mode = "territorial_solitary"
school_radius = 10.0
min_comfort_group_size = 0
territorial_aggression = 0.8
long_finned = true

[species.diet_profile]
staple_foods = ["micro_pellets", "flakes"]
supplemental_foods = ["bloodworms"]
tolerated_foods = ["sinking_wafers"]

[species.predation]
size_class = "small"
predation_style = "opportunistic_fry"
predation_hunger_threshold = 65.0
predation_radius = 10.0

[species.breeding]
reproduction_mode = "bubble_nester"
requires_pair_bond = false
parental_care = "guard_eggs_and_fry"
inexperienced_clutch_eat_chance = 0.2
brood_size = [3, 6]
chance_per_hour = 0.01
cooldown_hours = 96.0

[species.stats]
lifespan_hours = 900.0
maturity_hours = 110.0
hunger_per_hour = 3.5
waste_per_hour = 0.45
temperature = { min = 24.0, max = 28.0 }
ph = { min = 6.5, max = 7.5 }
ammonia_sensitivity = 1.0
min_water_quality = 45.0
sickness_resistance = 0.55
```

### Recipe 3: Algae-Grazing Cleaner Fish (Otocinclus Catfish)

Save as `~/.local/share/termquarium/content/species/otocinclus.toml`.
Demonstrates a peaceful **fish** (not invertebrate) algae cleaner:
`grazes_tank_algae = true` with `biofilm_algae` as a staple,
`wall_and_surface_cling` locomotion, glass-wall and hardscape zones,
`perch_on_hardscape`, passive `cleaning` stats, social group comfort, and zero
predation.

```toml
[[species]]
id = "otocinclus"
name = "Otocinclus Catfish"
description = "A gentle dwarf suckermouth catfish that tirelessly grazes soft algae off glass, rocks, and leaves."
spawn_weight = 2.0
max_population = 10

[species.sprite]
frames = [
  ['><=o)'],
  ['=<=o)'],
]
frame_ticks = 6
anchor = { x = 2, y = 0 }
color = "gray"
palette = { s = "dark_gray", b = "light_yellow" }
mask = ['sssb ']
# Clinging to the left glass, head up; mirrored and flipped automatically.
climb_up_frames = [
  ['(o', '|=', '|=', '/\'],
  ['(o', '|=', '|=', '\/'],
]
climb_mask = [' b', 's ', 's ', '  ']

[species.movement]
locomotion_style = "wall_and_surface_cling"
speed = 2.0
preferred_zones = ["bottom", "hardscape_surface", "glass_wall"]
activity_cycle = "crepuscular"
perch_on_hardscape = true
shyness = 0.55

[species.social]
social_mode = "loose_group"
school_radius = 12.0
min_comfort_group_size = 4

[species.diet_profile]
staple_foods = ["biofilm_algae", "algae_wafers"]
supplemental_foods = ["sinking_wafers"]
grazes_tank_algae = true

[species.predation]
size_class = "tiny"
predation_style = "none"
predation_radius = 0.0

[species.cleaning]
algae_per_hour = 0.7
waste_per_hour = 0.1

[species.breeding]
reproduction_mode = "egg_scatterer"
parental_care = "none"
brood_size = [2, 4]
chance_per_hour = 0.004
cooldown_hours = 120.0

[species.stats]
lifespan_hours = 1100.0
maturity_hours = 100.0
hunger_per_hour = 3.0
waste_per_hour = 0.25
temperature = { min = 22.0, max = 26.0 }
ph = { min = 6.5, max = 7.5 }
ammonia_sensitivity = 1.6
min_water_quality = 55.0
sickness_resistance = 0.55
```

### Recipe 4: Custom Plant & Hardscape Decoration

Because `[[plant]]` and `[[decor]]` belong in different subdirectories, save
these as two separate files.

**4a. Staged broad-leaf plant — Anubias Barteri**
Save as `~/.local/share/termquarium/content/plants/anubias_barteri.toml`.
Demonstrates a 3-stage animated rosette plant that serves as an egg-laying
surface (`egg_surface = true`) and fry shelter (`shelters_fry = true`).

```toml
[[plant]]
id = "anubias_barteri"
name = "Anubias Barteri"
description = "Tough, deep-green broad leaves that shelter fry and offer sturdy egg-laying blades."
placement = "rooted"
spawn_weight = 1.4

[plant.art]
style = "staged"

[[plant.art.stages]]
frames = [['\v/']]
anchor = { x = 1, y = 0 }
color = "green"

[[plant.art.stages]]
frames = [
  ['\_|_/'],
  ['/_|_\'],
]
frame_ticks = 22
anchor = { x = 2, y = 0 }
color = "green"

[[plant.art.stages]]
frames = [
  [' (O) (O) ', '  \_|_/  '],
  [' (0) (0) ', '  \_|_/  '],
]
frame_ticks = 24
anchor = { x = 4, y = 1 }
color = "#2e8b57"
palette = { l = "light_green" }
mask = [
  ' lll lll ',
  '         ',
]

[plant.growth]
growth_per_hour = 0.12
spread_chance_per_hour = 0.015
spread_mode = "runners"
spread_distance = 6
max_count = 4
temperature = { min = 20.0, max = 29.0 }

[plant.effects]
waste_absorption_per_hour = 0.2
algae_suppression = 0.12
egg_surface = true
shelters_fry = true
```

**4b. Hollow bogwood log — Sunken Hollow Log**
Save as `~/.local/share/termquarium/content/decor/sunken_log.toml`.
Demonstrates multi-line hardscape with a bottom-row anchor, multiple named
points (`shelter` for caves & cave-spawners, `perch` for corydoras, `plant`),
stress relief, and gentle tannin pH softening (`ph_per_hour = -0.04`, settling
around pH 6.6).

```toml
[[decor]]
id = "sunken_log"
name = "Sunken Hollow Log"
description = "A weathered bogwood tunnel with a mossy top — calms shy fish, hosts cave spawners, and softens pH."

[decor.sprite]
frames = [[
  '  _..====.._  ',
  ' / ==____== \ ',
  '|=/ /    \ \=|',
  '|_|_|    |_|_|',
]]
anchor = { x = 6, y = 3 }
color = "#7a5230"
palette = { m = "green", d = "dark_gray" }
mask = [
  '  mmmmmmmmmm  ',
  '              ',
  '    d    d    ',
  '    d    d    ',
]

[decor.placement]
zone = "bottom"
layer = "background"
max_count = 2

[[decor.points]]
name = "shelter"
x = 6
y = 3

[[decor.points]]
name = "perch"
x = 6
y = 0

[[decor.points]]
name = "plant"
x = 4
y = 0

[decor.stats]
shelter_capacity = 3
algae_buildup_per_hour = 0.35
ph_per_hour = -0.04
stress_reduction = 0.45
```

---

## ASCII Sprite & Troubleshooting Tips

### Multi-line frame alignment & mirroring

- **Use TOML single-quoted literal strings (`'...'`):** Backslashes (`\`) are
  common in ASCII fish fins and rocks. In double-quoted strings (`"..."`), every
  `\` must be escaped as `\\`; in single-quoted literal strings (`'...'`),
  backslashes are taken verbatim (`'  \|  '`).
- **Keep every frame the same height:** Validation requires every frame in
  `frames` (and `mask`, if provided) to have the exact same number of lines.
- **Pad lines to uniform width:** Shorter lines are right-padded with spaces
  during compilation, so padding every line in your TOML to the same character
  width makes alignment (and `anchor`/`mask`/`points` coordinates) easy to verify
  by eye.
- **Spaces, never tabs:** Control characters (including `\t`) are rejected by
  validation. Spaces in `frames` are transparent (the water or background shows
  through); spaces in `mask` fall back to `sprite.color`.
- **Always draw facing right:** When `mirror = true` (the default),
  `termquarium` generates left-facing frames automatically by reversing each
  line, flipping `anchor.x` to `(width - 1) - anchor.x`, and swapping directional
  characters:

  | Right-facing | Left-facing |
  | --- | --- |
  | `<` / `>` | `>` / `<` |
  | `/` / `\` | `\` / `/` |
  | `(` / `)` | `)` / `(` |
  | `[` / `]` | `]` / `[` |
  | `{` / `}` | `}` / `{` |
  | `d` / `b` | `b` / `d` |
  | `p` / `q` | `q` / `p` |

  All other characters stay as-is. Set `mirror = false` for non-directional art
  or text.
- **Fish eyes:** Lowercase `'o'` is swapped to `'x'` automatically when a fish
  dies, and corpses fade to a muted grey.

### Glass-climbing art

Any species with `"glass_wall"` in `movement.preferred_zones` can cling to the
side glass: snails and other crawlers climb it, and fish (plecos, otocinclus,
hillstream loaches) cling to it while pottering, resting or grazing. A
horizontal fish sprite stuck to a vertical pane looks wrong, so give these
species a vertical pose with `climb_up_frames`:

- **Draw it once:** on the **left** glass, heading **up**. Put the foot, belly
  or suckermouth in the left column (it is drawn in the cell touching the
  glass) and the head or eyestalks at the top.
- **Right glass:** the art is mirrored left-to-right using the same character
  swaps as facing left (`/`↔`\`, `(`↔`)`, …), so the foot hugs the right pane.
- **Heading down** (moving toward the substrate): `climb_down_frames` if you
  give them, otherwise `climb_up_frames` flipped top to bottom. Flipping
  reverses the line order and swaps `^`↔`v`, `/`↔`\`, `A`↔`V`, `M`↔`W`,
  `m`↔`w`, `n`↔`u`, `'`↔`.` and `` ` ``↔`,`; anything else stays as-is. Draw
  `climb_down_frames` yourself if the flip doesn't read well (e.g. `_` feet).
- **Placement is automatic:** the sprite sits flush against the glass (never
  over the tank border) with its middle row on the creature's position, and
  is nudged up or down so no row pokes above the waterline or into the
  gravel. `anchor` doesn't apply to climbing frames.
- **Optional:** without `climb_up_frames` a climber keeps its normal frames
  on the glass, still pushed flush against it.

```toml
[[species]]
id = "zebra_nerite"
name = "Zebra Nerite"
class = "invertebrate"

[species.sprite]
frames = [['_@/'], ['_@|']]
palette = { s = "yellow" }
mask = [' s ']
climb_up_frames = [['|\', '|@'], ['|^', '|@']]   # foot on the glass, head up
climb_mask = ['  ', ' s']

[species.movement]
locomotion_style = "wall_and_surface_cling"
preferred_zones = ["bottom", "glass_wall"]

[species.breeding]
reproduction_mode = "none"
```

On the right glass heading down, the first frame above is drawn as
`@|` over `\|`.

### Anchor points & coordinates

- Both `sprite.anchor` and `[[decor.points]]` use **0-indexed `(x, y)`**
  coordinates from the **top-left** cell `(0, 0)` of the sprite.
- Valid range: `0 <= x < width` and `0 <= y < height`.
- **Fish:** Place `anchor` near the centre of the fish body so turns and
  mirroring pivot naturally.
- **Substrate decorations (`zone = "bottom"`):** Set `anchor.y = height - 1`
  (the bottom row) and `anchor.x = width / 2`. If you leave `anchor` at the
  default `{ x = 0, y = 0 }`, a 4-line rock will sink 3 rows below the gravel!
  On a sculpted floor the anchor cell sits on the top of the ground in the
  anchor column, so the piece rises with any mound under it.
- **Staged plants:** `anchor.x` centres the sprite horizontally on the plant's
  column; vertical placement is automatic (bottom-aligned for `rooted`/`attached`,
  top-aligned at row `0` for `floating`).

### Colour names, palettes & dynamic tints

- **Named colours vs. hex:** All 17 named colours (`default`, `black`, `red`,
  `green`, `yellow`, `blue`, `magenta`, `cyan`, `gray`, `dark_gray`,
  `light_red`, `light_green`, `light_yellow`, `light_blue`, `light_magenta`,
  `light_cyan`, `white`) adapt to the user's terminal theme; `#rrggbb` hex codes
  give exact true-colour shades (e.g. bogwood `"#8b5a2b"` or slate `"#7a828e"`).
- **Masks & palettes:** Every `palette` key must be a single non-space
  character, and every non-space character in `mask` must appear in `palette`.
- **Dynamic fish tints:** For fish, the renderer automatically layers genetics
  (`Standard`, `Gold`, `Albino`, `Pastel`), nutrition/stress vibrancy (fading
  toward dull grey when stressed/poorly fed, or glowing up to `1.25×` when
  conditioned on bloodworms), Elder dimming, and a sickly green blend during
  illness on top of your sprite colours.

### Common validation mistakes

Check **Builder (`b`) → Content Packs → Warnings** whenever a custom entry
doesn't show up. The table below maps the most frequent mistakes to their fixes:

| Warning / symptom | Cause | Fix |
| --- | --- | --- |
| `unknown field ...` (`Parse`) | A misspelled key or a field placed in the wrong table (`deny_unknown_fields`). | Check spelling and table header (e.g. `[species.stats]` vs `[species.movement]`). |
| `ignored N [[plant]] entries: put them in content/plants/` (`Misplaced`) | A `[[plant]]` or `[[decor]]` table was placed in the wrong subdirectory. | Move the file (or entry) to `content/species/`, `content/plants/`, or `content/decor/`. |
| TOML parse error near `\` (`Parse`) | Unescaped backslash inside double quotes `"..."`. | Wrap sprite lines in single quotes (`'...'`). |
| `` `id` "..." may only contain a-z, 0-9, `_` and `-` `` | Uppercase letters, spaces, or punctuation in `id`. | Use lowercase snake_case or kebab-case (e.g. `"cardinal_tetra"`). |
| `` `sprite.anchor` (x, y) is outside the WxH sprite `` | 1-indexed coordinate (`x == width` or `y == height`). | Remember coordinates are 0-indexed (`0..width-1`, `0..height-1`). |
| `` `sprite.frames[1]` is N line(s) tall but frame 0 is M `` | Animation frames have different line counts. | Give every frame the same number of strings. |
| `` `sprite.climb_down_frames[0]` is N line(s) tall but frame 0 is M `` | Climbing frames (up and down together) have different line counts. | Give every climbing frame the same number of strings as `climb_up_frames[0]`. |
| `` `sprite.climb_down_frames` needs `sprite.climb_up_frames` as well `` | Down frames or `climb_mask` without up frames. | Add `climb_up_frames` (down frames alone are never used). |
| Climber looks horizontal on the glass | No `climb_up_frames`, or no `"glass_wall"` in `preferred_zones`. | Add both. |
| `` `diet_profile` lists `flakes` in both `staple_foods` and `tolerated_foods` `` | `[species.diet_profile]` was declared without `staple_foods`, so `staple_foods` defaulted to `["flakes"]`. | Explicitly set `staple_foods = [...]` (without `"flakes"`). |
| `` `diet_profile` lists `biofilm_algae` but `grazes_tank_algae` is off `` | Listed `"biofilm_algae"` without enabling grazing. | Add `grazes_tank_algae = true` under `[species.diet_profile]`. |
| `` `social.min_comfort_group_size` is N but `social_mode` is `solitary` `` | Group-size stress set on a non-flocking `social_mode`. | Set `social_mode = "loose_group"` or `"tight_school"`, or set `min_comfort_group_size = 0`. |
| `` `breeding.reproduction_mode = "berried_carrier"` is for invertebrates `` | Fish/invertebrate breeding mode mismatch. | Fish: `egg_scatterer`, `broad_leaf_or_slate_spawner`, `cave_spawner`, `bubble_nester`, `livebearer`, `none`. Invertebrates: `invertebrate_clutch`, `berried_carrier`, `livebearer`, `none`. |
| `` `breeding.parental_care` ... needs a clutch to guard `` | `parental_care != "none"` or `inexperienced_clutch_eat_chance > 0` set on a `livebearer`, `none`, or invertebrate. | Use an egg-laying fish mode or set `parental_care = "none"` and `inexperienced_clutch_eat_chance = 0.0`. |
| `` `breeding.brood_size` must allow at least 1 offspring `` | `brood_size = [0, 0]` while `reproduction_mode` is not `"none"`. | Set `reproduction_mode = "none"` for non-breeding species, or raise `max >= 1`. |
| `` `stats.bubbles_per_minute` is set but there is no point named "bubbles" `` | Decoration has `bubbles_per_minute > 0` without a `"bubbles"` point. | Add a `[[decor.points]]` entry with `name = "bubbles"`. |
| `` `movement.air_gulp_interval_ticks` must be at least 1 `` | `surface_air_gulper = true` with `air_gulp_interval_ticks = 0`. | Set `air_gulp_interval_ticks` to a positive integer (e.g. `6000`–`30000`). |
| `` `growth.spread_distance` must be at least 1 `` / `` `growth.max_count` must be at least 1 `` | Either was set to `0`. | Remove the key, or use `spread_mode = "none"` to stop spreading. |
| `` `stats.maturity_hours` must be less than `stats.lifespan_hours` `` | `maturity_hours >= lifespan_hours`. | Increase `lifespan_hours` or lower `maturity_hours`. |
