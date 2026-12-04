use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};

use serde::Serialize;

use super::*;

/// A scratch directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "termquarium-content-test-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sprite(frames: &[&[&str]]) -> Sprite {
    Sprite {
        frames: frames
            .iter()
            .map(|f| f.iter().map(|l| l.to_string()).collect())
            .collect(),
        frame_ticks: 5,
        anchor: Point::default(),
        color: ColorSpec::default(),
        palette: BTreeMap::new(),
        mask: Vec::new(),
        mirror: true,
        climb_up_frames: Vec::new(),
        climb_down_frames: Vec::new(),
        climb_mask: Vec::new(),
    }
}

fn sample_species() -> FishSpeciesDef {
    FishSpeciesDef {
        id: "ghost_shrimp".into(),
        name: "Ghost Shrimp".into(),
        description: "Nearly transparent; you mostly see what it ate.".into(),
        class: SpeciesClass::Invertebrate,
        sprite: Sprite {
            frame_ticks: 7,
            anchor: Point { x: 1, y: 0 },
            color: ColorSpec::Rgb(0xdd, 0xee, 0xff),
            palette: BTreeMap::from([("g".into(), ColorSpec::Named(NamedColor::LightGreen))]),
            mask: vec![" g ".into()],
            mirror: false,
            ..sprite(&[&["~=>"], &["-=>"]])
        },
        movement: MovementDef {
            locomotion_style: LocomotionStyle::WallAndSurfaceCling,
            speed: 0.75,
            preferred_zones: vec![SwimZone::Bottom, SwimZone::GlassWall],
            activity_cycle: ActivityCycle::Nocturnal,
            shyness: 0.6,
            ..Default::default()
        },
        social: SocialDef::default(),
        diet_profile: DietProfile {
            staple_foods: vec![DietFood::AlgaeWafers, DietFood::SinkingWafers],
            supplemental_foods: vec![DietFood::BiofilmAlgae],
            tolerated_foods: vec![DietFood::Flakes],
            grazes_tank_algae: true,
            scavenges_detritus: true,
        },
        predation: PredationDef {
            size_class: SizeClass::Tiny,
            predation_style: PredationStyle::None,
            ..Default::default()
        },
        cleaning: CleaningDef {
            algae_per_hour: 0.3,
            waste_per_hour: 0.5,
        },
        stats: SpeciesStats {
            lifespan_hours: 400.0,
            sickness_resistance: 0.8,
            ph: Bounds::new(6.5, 7.8),
            ammonia_sensitivity: 1.5,
            ..Default::default()
        },
        breeding: BreedingDef {
            reproduction_mode: ReproductionMode::BerriedCarrier,
            brood_size: [4, 10],
            ..Default::default()
        },
        spawn_weight: 1.5,
        max_population: 12,
    }
}

fn sample_segmented_plant() -> PlantSpeciesDef {
    PlantSpeciesDef {
        id: "hornwort".into(),
        name: "Hornwort".into(),
        description: String::new(),
        art: PlantArt::Segmented(SegmentedArt {
            sway: vec!['{', '}', '|'],
            tip: Some('*'),
            color: ColorSpec::Named(NamedColor::Green),
            height: Bounds::new(2, 9),
        }),
        placement: PlantPlacement::Rooted,
        growth: PlantGrowth {
            lifespan_hours: Some(900.0),
            ..Default::default()
        },
        effects: PlantEffects {
            waste_absorption_per_hour: 0.3,
            algae_suppression: 0.2,
            edible: true,
            ..Default::default()
        },
        spawn_weight: 2.0,
    }
}

fn sample_staged_plant() -> PlantSpeciesDef {
    PlantSpeciesDef {
        id: "anubias".into(),
        name: "Anubias".into(),
        description: "Broad leaves, grows on wood.".into(),
        art: PlantArt::Staged(StagedArt {
            stages: vec![
                sprite(&[&["v"]]),
                Sprite {
                    anchor: Point { x: 1, y: 1 },
                    ..sprite(&[&[r"\v/", " | "]])
                },
            ],
        }),
        placement: PlantPlacement::Attached,
        growth: PlantGrowth::default(),
        effects: PlantEffects::default(),
        spawn_weight: 1.0,
    }
}

fn sample_decoration() -> DecorationDef {
    DecorationDef {
        id: "driftwood".into(),
        name: "Driftwood".into(),
        description: "Tannins tint the water a little.".into(),
        sprite: Sprite {
            anchor: Point { x: 3, y: 1 },
            color: ColorSpec::Rgb(0x6b, 0x4a, 0x2b),
            ..sprite(&[&[r"  __/\ ", r"_/    \"]])
        },
        placement: DecorPlacement {
            zone: Zone::Bottom,
            layer: Layer::Foreground,
            max_count: 2,
        },
        points: vec![
            AnchorPoint {
                name: "plant".into(),
                x: 4,
                y: 0,
            },
            AnchorPoint {
                name: "shelter".into(),
                x: 3,
                y: 1,
            },
        ],
        stats: DecorStats {
            shelter_capacity: 3,
            bubbles_per_minute: 0.0,
            algae_buildup_per_hour: 0.4,
            water_quality_per_hour: -0.05,
            ph_per_hour: -0.05,
            stress_reduction: 0.25,
        },
    }
}

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + fmt::Debug>(def: &T) {
    let text = toml::to_string(def).unwrap();
    let back: T =
        toml::from_str(&text).unwrap_or_else(|e| panic!("failed to re-read:\n{text}\n{e}"));
    assert_eq!(
        &back, def,
        "round trip changed the value; TOML was:\n{text}"
    );
}

// ── Round trips ──────────────────────────────────────────────────────────────

#[test]
fn species_round_trips() {
    let def = sample_species();
    assert!(def.problems().is_empty(), "{:?}", def.problems());
    round_trip(&def);
}

#[test]
fn plants_round_trip() {
    for def in [sample_segmented_plant(), sample_staged_plant()] {
        assert!(
            def.problems().is_empty(),
            "{}: {:?}",
            def.id,
            def.problems()
        );
        round_trip(&def);
    }
}

#[test]
fn decoration_round_trips() {
    let def = sample_decoration();
    assert!(def.problems().is_empty(), "{:?}", def.problems());
    round_trip(&def);
}

#[test]
fn builtins_round_trip() {
    let reg = ContentRegistry::builtin();
    reg.species.iter().for_each(round_trip);
    reg.plants.iter().for_each(round_trip);
    reg.decor.iter().for_each(round_trip);
}

/// Serialized definitions, wrapped the way a user would write the file,
/// load back through the registry unchanged.
#[test]
fn serialized_defs_load_as_custom_files() {
    #[derive(Serialize)]
    struct File<'a> {
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        species: &'a [FishSpeciesDef],
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        plant: &'a [PlantSpeciesDef],
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        decor: &'a [DecorationDef],
    }
    let species = [sample_species()];
    let plants = [sample_segmented_plant(), sample_staged_plant()];
    let decor = [sample_decoration()];

    let dir = TempDir::new();
    let file = |species, plant, decor| {
        toml::to_string(&File {
            species,
            plant,
            decor,
        })
        .unwrap()
    };
    dir.write("species/custom.toml", &file(&species, &[], &[]));
    dir.write("plants/custom.toml", &file(&[], &plants, &[]));
    dir.write("decor/custom.toml", &file(&[], &[], &decor));

    let reg = ContentRegistry::load_from(&dir.0);
    assert_eq!(reg.issues(), &[]);
    assert_eq!(reg.species.get("ghost_shrimp"), Some(&species[0]));
    assert_eq!(reg.plants.get("hornwort"), Some(&plants[0]));
    assert_eq!(reg.plants.get("anubias"), Some(&plants[1]));
    assert_eq!(reg.decor.get("driftwood"), Some(&decor[0]));
}

// ── Built-ins ────────────────────────────────────────────────────────────────

#[test]
fn builtins_load_cleanly() {
    let reg = ContentRegistry::builtin();
    assert_eq!(
        reg.issues(),
        &[],
        "{}",
        reg.issues()
            .iter()
            .map(|i| format!("{i}\n"))
            .collect::<String>()
    );
    assert!(reg.species.len() >= 5);
    assert!(reg.plants.len() >= 3);
    assert!(reg.decor.len() >= 4);

    let snail = reg.species.get("nerite_snail").unwrap();
    assert_eq!(snail.class, SpeciesClass::Invertebrate);
    assert_eq!(
        snail.movement.locomotion_style,
        LocomotionStyle::WallAndSurfaceCling
    );
    assert!(snail.movement.climbs_glass() && snail.cleaning.is_cleaner());
    assert!(snail.diet_profile.grazes_tank_algae);
    assert!(
        reg.species
            .get("cherry_shrimp")
            .unwrap()
            .cleaning
            .is_cleaner()
    );
    assert!(matches!(
        reg.plants.get("vallisneria").unwrap().art,
        PlantArt::Segmented(_)
    ));
    assert_eq!(
        reg.species.source("guppy"),
        Some(&Source::Builtin("species.toml"))
    );
}

// ── Custom content ───────────────────────────────────────────────────────────

const CUSTOM_GUPPY: &str = r#"
[[species]]
id = "guppy"
name = "Fancy Guppy"
sprite = { frames = [["}<O>"]] }
"#;

#[test]
fn creates_missing_directories() {
    let dir = TempDir::new();
    let root = dir.0.join("nested").join("content");
    let reg = ContentRegistry::load_from(&root);
    assert_eq!(reg.issues(), &[]);
    for sub in ["species", "plants", "decor"] {
        assert!(root.join(sub).is_dir(), "{sub}/ was not created");
    }
}

#[test]
fn custom_overrides_builtin_and_fills_defaults() {
    let dir = TempDir::new();
    let path = dir.write("species/guppy.toml", CUSTOM_GUPPY);
    let builtin_count = ContentRegistry::builtin().species.len();

    let reg = ContentRegistry::load_from(&dir.0);
    assert_eq!(reg.issues(), &[]);
    assert_eq!(
        reg.species.len(),
        builtin_count,
        "override should replace, not add"
    );
    let guppy = reg.species.get("guppy").unwrap();
    assert_eq!(guppy.name, "Fancy Guppy");
    assert_eq!(guppy.stats, SpeciesStats::default());
    // Every trait table falls back to its defaults.
    assert_eq!(guppy.movement, MovementDef::default());
    assert_eq!(guppy.social, SocialDef::default());
    assert_eq!(guppy.diet_profile, DietProfile::default());
    assert_eq!(guppy.predation, PredationDef::default());
    assert_eq!(guppy.breeding, BreedingDef::default());
    assert_eq!(guppy.food_fit(FoodKind::Flakes), Some(FoodFit::Staple));
    assert_eq!(reg.species.source("guppy"), Some(&Source::File(path)));
}

#[test]
fn malformed_file_is_reported_and_skipped() {
    let dir = TempDir::new();
    let bad = dir.write("species/a_broken.toml", "[[species]\nid = \"oops\"\n");
    dir.write("species/b_good.toml", CUSTOM_GUPPY);
    dir.write("species/notes.txt", "not toml, ignored");

    let reg = ContentRegistry::load_from(&dir.0);
    let [issue] = reg.issues() else {
        panic!("expected one issue, got {:#?}", reg.issues())
    };
    assert_eq!(issue.kind, IssueKind::Parse);
    assert_eq!(issue.source, Source::File(bad));
    assert!(
        issue.message.contains("line 1"),
        "should point at the line: {}",
        issue.message
    );
    // The good file still loaded.
    assert_eq!(reg.species.get("guppy").unwrap().name, "Fancy Guppy");
}

#[test]
fn schema_errors_name_the_field() {
    let dir = TempDir::new();
    dir.write(
        "species/typo.toml",
        &CUSTOM_GUPPY.replace("name =", "nmae ="),
    );
    dir.write("plants/bad_type.toml", "[[plant]]\nid = \"x\"\nname = \"X\"\nart = { style = \"segmented\", sway = [\"|\"], height = { min = 1, max = \"tall\" } }\n");

    let reg = ContentRegistry::load_from(&dir.0);
    assert_eq!(reg.issues().len(), 2, "{:#?}", reg.issues());
    assert!(reg.issues().iter().all(|i| i.kind == IssueKind::Parse));
    assert!(
        reg.issues()[0].message.contains("nmae"),
        "{}",
        reg.issues()[0]
    );
    assert!(
        reg.issues()[1].message.contains("tall"),
        "{}",
        reg.issues()[1]
    );
    // The built-in guppy is untouched.
    assert_eq!(reg.species.get("guppy").unwrap().name, "Guppy");
}

#[test]
fn invalid_definitions_are_skipped_individually() {
    let dir = TempDir::new();
    let text = format!(
        "{CUSTOM_GUPPY}\n{}",
        r#"
[[species]]
id = "Bad Fish"
name = "Bad"
sprite = { frames = [["<>", "x"], ["<>"]], anchor = { x = 9, y = 0 }, mask = ["?", " "] }
stats = { lifespan_hours = 10.0, maturity_hours = 20.0, sickness_resistance = 2.0 }
"#
    );
    dir.write("species/mixed.toml", &text);

    let reg = ContentRegistry::load_from(&dir.0);
    let [issue] = reg.issues() else {
        panic!("expected one issue, got {:#?}", reg.issues())
    };
    assert_eq!(issue.kind, IssueKind::Invalid);
    assert_eq!(issue.entry.as_deref(), Some("Bad Fish"));
    for needle in [
        "`id`",
        "frames[1]",
        "anchor",
        "'?'",
        "maturity_hours",
        "sickness_resistance",
    ] {
        assert!(
            issue.message.contains(needle),
            "missing {needle:?} in:\n{issue}"
        );
    }
    assert_eq!(reg.species.get("guppy").unwrap().name, "Fancy Guppy");
    assert!(reg.species.get("Bad Fish").is_none());
}

#[test]
fn duplicates_and_misplaced_entries_are_reported() {
    let dir = TempDir::new();
    dir.write("species/1.toml", CUSTOM_GUPPY);
    dir.write("species/2.toml", &CUSTOM_GUPPY.replace("Fancy", "Fancier"));
    dir.write(
        "species/3.toml",
        &format!(
            "{CUSTOM_GUPPY}{}",
            CUSTOM_GUPPY.replace("Fancy", "Fanciest")
        ),
    );
    dir.write("decor/wrong.toml", CUSTOM_GUPPY);

    let reg = ContentRegistry::load_from(&dir.0);
    let kinds: Vec<_> = reg.issues().iter().map(|i| i.kind).collect();
    assert_eq!(
        kinds,
        [
            IssueKind::Duplicate,
            IssueKind::Duplicate,
            IssueKind::Duplicate,
            IssueKind::Misplaced
        ]
    );
    assert!(reg.issues()[0].message.contains("1.toml"));
    assert!(reg.issues()[3].message.contains("content/species/"));
    assert_eq!(reg.species.get("guppy").unwrap().name, "Fanciest Guppy");
}

#[test]
fn unreadable_directory_is_non_fatal() {
    let dir = TempDir::new();
    // A file where the species directory should be.
    dir.write("species", "");
    let reg = ContentRegistry::load_from(&dir.0);
    assert_eq!(reg.issues().len(), 1, "{:#?}", reg.issues());
    assert_eq!(reg.issues()[0].kind, IssueKind::Io);
    assert_eq!(reg.species.len(), ContentRegistry::builtin().species.len());
}

// ── Colours ──────────────────────────────────────────────────────────────────

#[test]
fn colours_parse_and_print() {
    assert_eq!("#FF8000".parse(), Ok(ColorSpec::Rgb(255, 128, 0)));
    assert_eq!(
        "Light Cyan".parse(),
        Ok(ColorSpec::Named(NamedColor::LightCyan))
    );
    assert_eq!(
        "dark-grey".parse(),
        Ok(ColorSpec::Named(NamedColor::DarkGray))
    );
    assert_eq!(ColorSpec::Rgb(1, 2, 255).to_string(), "#0102ff");
    assert!("#12345".parse::<ColorSpec>().is_err());
    assert!("#12345g".parse::<ColorSpec>().is_err());
    assert!(
        "chartreuse"
            .parse::<ColorSpec>()
            .unwrap_err()
            .contains("light_green")
    );
}

#[test]
fn diet_and_water_preferences_are_validated() {
    let mut def = sample_species();
    assert!(def.problems().is_empty(), "{:?}", def.problems());

    def.diet_profile.supplemental_foods = vec![DietFood::SinkingWafers, DietFood::BiofilmAlgae];
    def.diet_profile.grazes_tank_algae = false;
    def.stats.ph = Bounds::new(7.5, 6.5);
    def.stats.ammonia_sensitivity = -1.0;
    let problems = def.problems().join("\n");
    assert!(
        problems.contains("`sinking_wafers` in both `staple_foods` and `supplemental_foods`"),
        "{problems}"
    );
    assert!(problems.contains("biofilm_algae"), "{problems}");
    assert!(problems.contains("stats.ph"), "{problems}");
    assert!(problems.contains("stats.ammonia_sensitivity"), "{problems}");
}

#[test]
fn trait_ranges_and_combinations_are_validated() {
    let mut def = sample_species();
    def.movement.shyness = 1.5;
    def.movement.stress_glass_surf_threshold = 120.0;
    def.movement.surface_air_gulper = true;
    def.movement.air_gulp_interval_ticks = 0;
    def.social.territorial_aggression = -0.1;
    def.social.min_comfort_group_size = 6;
    def.breeding.brood_size = [9, 3];
    def.breeding.inexperienced_clutch_eat_chance = 2.0;
    def.breeding.parental_care = ParentalCare::GuardEggsAndFry;
    let problems = def.problems().join("\n");
    for needle in [
        "movement.shyness",
        "movement.stress_glass_surf_threshold",
        "air_gulp_interval_ticks",
        "social.territorial_aggression",
        "min_comfort_group_size",
        "[9, 3]",
        "inexperienced_clutch_eat_chance",
        "only apply to fish",
    ] {
        assert!(
            problems.contains(needle),
            "missing {needle:?} in:\n{problems}"
        );
    }

    // Fish and invertebrates each have their own reproduction modes.
    let mut fish = sample_species();
    fish.class = SpeciesClass::Fish;
    let problems = fish.problems().join("\n");
    assert!(problems.contains("is for invertebrates"), "{problems}");
    let mut snail = sample_species();
    snail.breeding.reproduction_mode = ReproductionMode::CaveSpawner;
    let problems = snail.problems().join("\n");
    assert!(problems.contains("is for fish"), "{problems}");

    // Guarding needs a clutch.
    let mut live = sample_species();
    live.class = SpeciesClass::Fish;
    live.breeding.reproduction_mode = ReproductionMode::Livebearer;
    live.breeding.parental_care = ParentalCare::FanAndGuardEggs;
    assert!(
        live.problems()
            .join("\n")
            .contains("needs a clutch to guard")
    );

    // A species that eats nothing is refused.
    let mut starving = sample_species();
    starving.diet_profile = DietProfile {
        staple_foods: vec![],
        supplemental_foods: vec![],
        tolerated_foods: vec![],
        grazes_tank_algae: false,
        scavenges_detritus: false,
    };
    assert!(starving.problems().join("\n").contains("nothing to eat"));
}

#[test]
fn trait_tables_parse_from_toml_and_reject_unknown_keys() {
    let text = r#"
        [[species]]
        id = "betta"
        name = "Betta"
        [species.sprite]
        frames = [["<)>"]]
        [species.movement]
        locomotion_style = "undulate"
        preferred_zones = ["surface", "hardscape_surface"]
        activity_cycle = "crepuscular"
        surface_air_gulper = true
        air_gulp_interval_ticks = 6000
        [species.social]
        social_mode = "territorial_solitary"
        territorial_aggression = 0.9
        fin_nipper = true
        [species.diet_profile]
        staple_foods = ["micro_pellets"]
        supplemental_foods = ["bloodworms"]
        [species.predation]
        size_class = "small"
        predation_style = "snail_hunter"
        predation_hunger_threshold = 35.0
        [species.breeding]
        reproduction_mode = "bubble_nester"
        parental_care = "guard_eggs_and_fry"
        brood_size = { min = 3, max = 9 }
    "#;
    let file: ContentFile = toml::from_str(text).unwrap();
    let betta = &file.species[0];
    assert!(betta.problems().is_empty(), "{:?}", betta.problems());
    assert_eq!(betta.movement.locomotion_style, LocomotionStyle::Undulate);
    assert_eq!(betta.movement.activity_cycle, ActivityCycle::Crepuscular);
    assert_eq!(betta.movement.speed, 2.0, "unset keys keep their defaults");
    assert_eq!(betta.social.social_mode, SocialMode::TerritorialSolitary);
    assert_eq!(betta.predation.predation_style, PredationStyle::SnailHunter);
    assert_eq!(betta.predation.predation_radius, 8.0);
    assert_eq!(
        betta.breeding.reproduction_mode,
        ReproductionMode::BubbleNester
    );
    assert_eq!(
        betta.breeding.brood_size,
        [3, 9],
        "the old table form still reads"
    );
    // Micro-pellets drop with the flakes.
    assert_eq!(betta.food_fit(FoodKind::Flakes), Some(FoodFit::Staple));
    assert_eq!(betta.food_fit(FoodKind::Wafers), None);

    for (table, typo) in [
        ("movement", "shynes = 0.5"),
        ("social", "schooling = true"),
        ("diet_profile", "staples = [\"flakes\"]"),
        ("predation", "radius = 3.0"),
        ("breeding", "needs_egg_surface = true"),
    ] {
        let text = format!(
            "[[species]]\nid = \"x\"\nname = \"X\"\nsprite = {{ frames = [[\"<>\"]] }}\n[species.{table}]\n{typo}\n"
        );
        let err = toml::from_str::<ContentFile>(&text)
            .unwrap_err()
            .to_string();
        let key = typo.split(' ').next().unwrap();
        assert!(err.contains(key), "{table}: {err}");
    }
    // The old flat `[species.behavior]` table is gone.
    let old = "[[species]]\nid = \"x\"\nname = \"X\"\nsprite = { frames = [[\"<>\"]] }\n[species.behavior]\nschooling = true\n";
    assert!(toml::from_str::<ContentFile>(old).is_err());
}

#[test]
fn builtin_species_use_explicit_traits() {
    let reg = ContentRegistry::builtin();
    let get = |id| reg.species.get(id).unwrap();
    let neon = get("neon_tetra");
    assert_eq!(neon.social.social_mode, SocialMode::TightSchool);
    assert!(neon.social.min_comfort_group_size >= 5);
    assert_eq!(neon.predation.size_class, SizeClass::Tiny);
    assert_eq!(
        neon.breeding.reproduction_mode,
        ReproductionMode::EggScatterer
    );
    let cory = get("corydoras_catfish");
    assert!(cory.movement.bottom_sifter && cory.movement.surface_air_gulper);
    assert!(cory.movement.glass_surfs());
    let angel = get("angelfish");
    assert_eq!(
        angel.predation.predation_style,
        PredationStyle::AmbushPiscivore
    );
    assert_eq!(
        angel.breeding.reproduction_mode,
        ReproductionMode::BroadLeafOrSlateSpawner
    );
    assert!(angel.breeding.requires_pair_bond && angel.social.long_finned);
    assert_eq!(angel.breeding.parental_care, ParentalCare::GuardEggsAndFry);
    assert!(angel.breeding.inexperienced_clutch_eat_chance > 0.0);
    let snail = get("mystery_snail");
    assert_eq!(
        snail.breeding.reproduction_mode,
        ReproductionMode::InvertebrateClutch
    );
    let shrimp = get("cherry_shrimp");
    assert_eq!(shrimp.movement.locomotion_style, LocomotionStyle::BottomHop);
    assert_eq!(
        shrimp.breeding.reproduction_mode,
        ReproductionMode::BerriedCarrier
    );
    assert!(shrimp.diet_profile.scavenges_detritus);
}

#[test]
fn foods_fit_and_cycle() {
    let builtin = ContentRegistry::builtin();
    let neon = builtin.species.get("neon_tetra").unwrap();
    assert_eq!(neon.stats.ph, Bounds::new(6.0, 7.0));
    assert_eq!(neon.stats.temperature, Bounds::new(22.0, 26.0));
    let cory = builtin.species.get("corydoras_catfish").unwrap();
    assert_eq!(cory.food_fit(FoodKind::Wafers), Some(FoodFit::Staple));
    assert!(cory.stats.ammonia_sensitivity > neon.stats.ammonia_sensitivity);
    let angel = builtin.species.get("angelfish").unwrap();
    assert_eq!(angel.stats.temperature, Bounds::new(25.0, 28.0));
    assert_eq!(angel.food_fit(FoodKind::Veggie), Some(FoodFit::Supplement));
    let shrimp = builtin.species.get("cherry_shrimp").unwrap();
    assert_eq!(shrimp.diet_profile.grazing_fit(), Some(FoodFit::Supplement));

    // Keys and cycling cover every food.
    for kind in FoodKind::ALL {
        assert_eq!(FoodKind::from_key(kind.key()), Some(kind));
        assert_eq!(kind.cycle(true).cycle(false), kind);
    }
    assert_eq!(FoodKind::Veggie.cycle(true), FoodKind::Flakes);
}

#[test]
fn readme_species_examples_load_cleanly() {
    let readme = include_str!("../../README.md");
    let blocks: Vec<&str> = readme
        .split("```toml")
        .skip(1)
        .filter_map(|b| b.split("```").next())
        .filter(|b| b.contains("[[species]]"))
        .collect();
    assert!(
        !blocks.is_empty(),
        "expected a species example in the README"
    );
    for block in blocks {
        let file: ContentFile = toml::from_str(block)
            .unwrap_or_else(|e| panic!("README example doesn't parse:\n{block}\n{e}"));
        for def in &file.species {
            assert!(
                def.problems().is_empty(),
                "{}: {:?}",
                def.id,
                def.problems()
            );
        }
    }
}

#[test]
fn custom_content_guide_examples_load_cleanly() {
    let guide = include_str!("../../docs/custom-content.md");
    let blocks: Vec<&str> = guide
        .split("```toml")
        .skip(1)
        .filter_map(|b| b.split("```").next())
        .collect();
    assert!(
        blocks.len() >= 5,
        "expected minimal + worked recipes in docs/custom-content.md"
    );
    let tmp = TempDir::new();
    let (mut species_n, mut plants_n, mut decor_n) = (0usize, 0usize, 0usize);
    for (idx, block) in blocks.iter().enumerate() {
        let dir = if block.contains("[[species]]") {
            species_n += 1;
            "species"
        } else if block.contains("[[plant]]") {
            plants_n += 1;
            "plants"
        } else if block.contains("[[decor]]") {
            decor_n += 1;
            "decor"
        } else {
            panic!(
                "unexpected TOML block #{idx} without [[species]], [[plant]], or [[decor]]:\n{block}"
            );
        };
        tmp.write(&format!("{dir}/example_{idx}.toml"), block);
    }
    assert!(species_n >= 4 && plants_n >= 1 && decor_n >= 1);
    let reg = ContentRegistry::load_from(&tmp.0);
    assert!(
        reg.issues().is_empty(),
        "docs/custom-content.md examples produced issues: {:#?}",
        reg.issues()
    );
    assert!(reg.species.get("platy").is_some());
    assert!(reg.species.get("cardinal_tetra").is_some());
    assert!(reg.species.get("betta").is_some());
    assert!(reg.species.get("otocinclus").is_some());
    assert!(reg.plants.get("anubias_barteri").is_some());
    assert!(reg.decor.get("sunken_log").is_some());
}

#[test]
fn climbing_frames_are_validated() {
    let lines = |frames: &[&[&str]]| -> Vec<Vec<String>> {
        frames
            .iter()
            .map(|f| f.iter().map(|l| l.to_string()).collect())
            .collect()
    };

    // Omitted climbing frames are fine.
    let mut def = sample_species();
    assert!(!def.sprite.has_climb_frames());
    assert!(def.problems().is_empty(), "{:?}", def.problems());

    // Climbing art on a species that never reaches the glass is unused but
    // harmless (e.g. a custom override of a built-in climber).
    def.movement.preferred_zones = vec![SwimZone::Bottom];
    def.sprite.climb_up_frames = lines(&[&["|^", "|@"]]);
    assert!(def.problems().is_empty(), "{:?}", def.problems());

    // A well-formed climbing pose on a glass climber.
    def.movement.preferred_zones = vec![SwimZone::Bottom, SwimZone::GlassWall];
    def.sprite.climb_down_frames = lines(&[&["|@", "|v"]]);
    def.sprite.climb_mask = vec!["  ".into(), " g".into()];
    assert!(def.problems().is_empty(), "{:?}", def.problems());
    assert_eq!(def.sprite.climb_height(), 2);
    assert_eq!(def.sprite.climb_width(), 2);
    assert_eq!(def.sprite.climb_anchor(), Point { x: 0, y: 0 });

    // Mismatched heights, a short mask, an unknown mask key and tabs.
    def.sprite.climb_down_frames = lines(&[&["|@", "|v", "|v"]]);
    def.sprite.climb_mask = vec!["z".into()];
    def.sprite
        .climb_up_frames
        .push(vec!["|\t".into(), "|@".into()]);
    let problems = def.problems().join("\n");
    for needle in [
        "`sprite.climb_down_frames[0]` is 3 line(s) tall",
        "`sprite.climb_mask` has 1 line(s) but the climbing frames are 2 tall",
        "`sprite.climb_mask` uses 'z'",
        "`sprite.climb_up_frames[1]` contains control character",
    ] {
        assert!(
            problems.contains(needle),
            "missing {needle:?} in {problems}"
        );
    }

    // Down frames or a climbing mask with no up frames.
    def.sprite.climb_up_frames.clear();
    def.sprite.climb_down_frames = lines(&[&["|@"]]);
    def.sprite.climb_mask = vec![" g".into()];
    let problems = def.problems().join("\n");
    assert!(
        problems.contains("needs `sprite.climb_up_frames`"),
        "{problems}"
    );
    assert!(
        problems.contains("`sprite.climb_mask` is set"),
        "{problems}"
    );

    // Decorations and plants never climb.
    let mut decor = sample_decoration();
    decor.sprite.climb_up_frames = lines(&[&["|"]]);
    let problems = decor.problems().join("\n");
    assert!(problems.contains("only species that climb"), "{problems}");
}

#[test]
fn climbing_frames_parse_from_toml() {
    let src = r#"
[[species]]
id = "bristlenose"
name = "Bristlenose Pleco"
class = "fish"

[species.sprite]
frames = [['<=(o'], ['<=(o']]
climb_up_frames = [['|o', '|(', '|=', '|^']]

[species.movement]
locomotion_style = "wall_and_surface_cling"
preferred_zones = ["bottom", "glass_wall"]
"#;
    #[derive(serde::Deserialize)]
    struct File {
        species: Vec<FishSpeciesDef>,
    }
    let file: File = toml::from_str(src).unwrap();
    let def = &file.species[0];
    assert_eq!(def.sprite.climb_height(), 4);
    assert!(def.sprite.climb_down_frames.is_empty());
    assert!(def.problems().is_empty(), "{:?}", def.problems());
}
