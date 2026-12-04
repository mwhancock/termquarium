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
            style: MovementStyle::Crawl,
            speed: 0.75,
            zones: vec![Zone::Bottom, Zone::Lower],
        },
        behavior: BehaviorFlags {
            climbs_glass: true,
            hides: true,
            nocturnal: true,
            ..Default::default()
        },
        diet: vec![Food::Algae, Food::Waste],
        cleaning: CleaningDef {
            algae_per_hour: 0.3,
            waste_per_hour: 0.5,
        },
        stats: SpeciesStats {
            lifespan_hours: 400.0,
            sickness_resistance: 0.8,
            ..Default::default()
        },
        breeding: BreedingDef {
            brood_size: Bounds::new(4, 10),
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
    assert_eq!(snail.movement.style, MovementStyle::Crawl);
    assert!(snail.behavior.climbs_glass && snail.cleaning.is_cleaner());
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
    assert_eq!(guppy.diet, vec![Food::Flakes]);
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
