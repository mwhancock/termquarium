//! Semantic checks that serde can't express: non-empty art, ranges in order,
//! anchors inside the sprite, and so on.
//!
//! Each check names the offending field so the message can be acted on
//! without reading the loader.

use super::schema::{
    AnchorPoint, Bounds, BreedingDef, DecorationDef, DietFood, DietProfile, FishSpeciesDef,
    MAX_DASH_SPEED_MULTIPLIER, MovementDef, ParentalCare, PlantArt, PlantSpeciesDef, PredationDef,
    PredationStyle, ReproductionMode, SocialDef, SpeciesClass, Sprite,
};

/// Content that can check itself after deserializing.
pub trait Validate {
    /// Every problem found; empty when the definition is usable.
    fn problems(&self) -> Vec<String>;
}

#[derive(Default)]
struct Checker {
    problems: Vec<String>,
}

impl Checker {
    fn fail(&mut self, msg: impl Into<String>) {
        self.problems.push(msg.into());
    }

    fn id(&mut self, id: &str) {
        if id.is_empty() {
            self.fail("`id` must not be empty");
        } else if !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        {
            self.fail(format!(
                "`id` \"{id}\" may only contain a-z, 0-9, `_` and `-`"
            ));
        }
    }

    fn name(&mut self, name: &str) {
        if name.trim().is_empty() {
            self.fail("`name` must not be empty");
        }
    }

    /// A finite value `>= 0`.
    fn non_negative(&mut self, field: &str, v: f32) {
        if !v.is_finite() || v < 0.0 {
            self.fail(format!("`{field}` must be a finite number >= 0 (got {v})"));
        }
    }

    /// A finite value `> 0`.
    fn positive(&mut self, field: &str, v: f32) {
        if !v.is_finite() || v <= 0.0 {
            self.fail(format!("`{field}` must be a finite number > 0 (got {v})"));
        }
    }

    /// A finite value in `0.0..=1.0`.
    fn fraction(&mut self, field: &str, v: f32) {
        if !(0.0..=1.0).contains(&v) {
            self.fail(format!("`{field}` must be between 0 and 1 (got {v})"));
        }
    }

    fn percent(&mut self, field: &str, v: f32) {
        if !(0.0..=100.0).contains(&v) {
            self.fail(format!("`{field}` must be between 0 and 100 (got {v})"));
        }
    }

    fn finite(&mut self, field: &str, v: f32) {
        if !v.is_finite() {
            self.fail(format!("`{field}` must be a finite number (got {v})"));
        }
    }

    fn temperature(&mut self, field: &str, b: &Bounds<f32>) {
        if !b.min.is_finite() || !b.max.is_finite() || b.min > b.max {
            self.fail(format!(
                "`{field}` must have finite min <= max (got {}..={})",
                b.min, b.max
            ));
        }
    }

    fn ordered<T: PartialOrd + std::fmt::Display>(&mut self, field: &str, b: &Bounds<T>) {
        if b.min > b.max {
            self.fail(format!(
                "`{field}.min` ({}) must not exceed `{field}.max` ({})",
                b.min, b.max
            ));
        }
    }

    fn glyph(&mut self, field: &str, c: char) {
        if c.is_control() {
            self.fail(format!(
                "`{field}` contains control character {c:?}; use spaces, not tabs"
            ));
        }
    }

    fn sprite(&mut self, field: &str, sprite: &Sprite) {
        if sprite.frames.is_empty() {
            self.fail(format!("`{field}.frames` must contain at least one frame"));
            return;
        }
        let height = sprite.height();
        self.frame_set(&format!("{field}.frames"), &sprite.frames, height);
        if sprite.frame_ticks == 0 {
            self.fail(format!("`{field}.frame_ticks` must be at least 1"));
        }

        let width = sprite.width();
        let a = sprite.anchor;
        if usize::from(a.x) >= width || usize::from(a.y) >= height {
            self.fail(format!(
                "`{field}.anchor` ({}, {}) is outside the {width}x{height} sprite",
                a.x, a.y
            ));
        }

        for key in sprite.palette.keys() {
            if key.chars().count() != 1 || key == " " {
                self.fail(format!(
                    "`{field}.palette` key \"{key}\" must be a single non-space character"
                ));
            }
        }
        self.mask(field, "mask", &sprite.mask, "frames", height, sprite);
        self.climb_frames(field, sprite);
    }

    /// Check one list of animation frames: each non-empty, `height` lines
    /// tall, free of control characters, and not all blank.
    fn frame_set(&mut self, field: &str, frames: &[Vec<String>], height: usize) {
        for (i, frame) in frames.iter().enumerate() {
            if frame.is_empty() {
                self.fail(format!("`{field}[{i}]` must contain at least one line"));
            } else if frame.len() != height {
                self.fail(format!(
                    "`{field}[{i}]` is {} line(s) tall but frame 0 is {height}; all frames must be the same height",
                    frame.len()
                ));
            }
            if let Some(c) = frame
                .iter()
                .flat_map(|l| l.chars())
                .find(|c| c.is_control())
            {
                self.fail(format!(
                    "`{field}[{i}]` contains control character {c:?}; use spaces, not tabs"
                ));
            }
        }
        if !frames.is_empty() && frames.iter().flatten().all(|l| l.trim().is_empty()) {
            self.fail(format!("`{field}` are entirely blank"));
        }
    }

    /// Check a colour mask is `height` lines and only uses palette keys.
    fn mask(
        &mut self,
        field: &str,
        name: &str,
        mask: &[String],
        art: &str,
        height: usize,
        sprite: &Sprite,
    ) {
        if mask.is_empty() {
            return;
        }
        if mask.len() != height {
            self.fail(format!(
                "`{field}.{name}` has {} line(s) but the {art} are {height} tall",
                mask.len()
            ));
        }
        let mut missing: Vec<char> = mask
            .iter()
            .flat_map(|l| l.chars())
            .filter(|&c| c != ' ' && !sprite.palette.contains_key(&c.to_string()))
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if !missing.is_empty() {
            let list: Vec<String> = missing.iter().map(|c| format!("'{c}'")).collect();
            self.fail(format!(
                "`{field}.{name}` uses {} with no entry in `{field}.palette`",
                list.join(", ")
            ));
        }
    }

    /// Check the optional glass-climbing pose: down frames and a climbing
    /// mask need up frames, and all of it shares one height.
    fn climb_frames(&mut self, field: &str, sprite: &Sprite) {
        if !sprite.has_climb_frames() {
            if !sprite.climb_down_frames.is_empty() {
                self.fail(format!(
                    "`{field}.climb_down_frames` needs `{field}.climb_up_frames` as well"
                ));
            }
            if !sprite.climb_mask.is_empty() {
                self.fail(format!(
                    "`{field}.climb_mask` is set but there are no `{field}.climb_up_frames`"
                ));
            }
            return;
        }
        let height = sprite.climb_height();
        self.frame_set(
            &format!("{field}.climb_up_frames"),
            &sprite.climb_up_frames,
            height,
        );
        self.frame_set(
            &format!("{field}.climb_down_frames"),
            &sprite.climb_down_frames,
            height,
        );
        self.mask(
            field,
            "climb_mask",
            &sprite.climb_mask,
            "climbing frames",
            height,
            sprite,
        );
    }

    /// Climbing art only means something on a species that climbs the glass.
    fn no_climb_frames(&mut self, field: &str, sprite: &Sprite) {
        if sprite.has_climb_frames() || !sprite.climb_down_frames.is_empty() {
            self.fail(format!(
                "`{field}` has climbing frames, but only species that climb the glass use them"
            ));
        }
    }

    fn points(&mut self, points: &[AnchorPoint], sprite: &Sprite) {
        let (w, h) = (sprite.width(), sprite.height());
        for p in points {
            if p.name.trim().is_empty() {
                self.fail("`points` entries need a `name`");
            }
            if usize::from(p.x) >= w || usize::from(p.y) >= h {
                self.fail(format!(
                    "point \"{}\" ({}, {}) is outside the {w}x{h} sprite",
                    p.name, p.x, p.y
                ));
            }
        }
    }

    fn finish(self) -> Vec<String> {
        self.problems
    }
}

impl Validate for FishSpeciesDef {
    fn problems(&self) -> Vec<String> {
        let mut c = Checker::default();
        c.id(&self.id);
        c.name(&self.name);
        c.sprite("sprite", &self.sprite);
        c.non_negative("cleaning.algae_per_hour", self.cleaning.algae_per_hour);
        c.non_negative("cleaning.waste_per_hour", self.cleaning.waste_per_hour);
        c.movement(&self.movement);
        c.social(&self.social);
        c.diet(&self.diet_profile);
        c.predation(&self.predation);

        let s = &self.stats;
        c.positive("stats.lifespan_hours", s.lifespan_hours);
        c.non_negative("stats.maturity_hours", s.maturity_hours);
        if s.maturity_hours >= s.lifespan_hours {
            c.fail(format!(
                "`stats.maturity_hours` ({}) must be less than `stats.lifespan_hours` ({})",
                s.maturity_hours, s.lifespan_hours
            ));
        }
        c.non_negative("stats.hunger_per_hour", s.hunger_per_hour);
        c.non_negative("stats.waste_per_hour", s.waste_per_hour);
        c.temperature("stats.temperature", &s.temperature);
        if !s.ph.min.is_finite()
            || !s.ph.max.is_finite()
            || s.ph.min > s.ph.max
            || s.ph.min < 0.0
            || s.ph.max > 14.0
        {
            c.fail(format!(
                "`stats.ph` must have 0 <= min <= max <= 14 (got {}..={})",
                s.ph.min, s.ph.max
            ));
        }
        c.non_negative("stats.ammonia_sensitivity", s.ammonia_sensitivity);
        c.percent("stats.min_water_quality", s.min_water_quality);
        c.fraction("stats.sickness_resistance", s.sickness_resistance);

        c.breeding(&self.breeding, self.class);

        c.non_negative("spawn_weight", self.spawn_weight);
        c.finish()
    }
}

impl Checker {
    fn movement(&mut self, m: &MovementDef) {
        self.non_negative("movement.speed", m.speed);
        self.fraction("movement.speed_variance", m.speed_variance);
        if !(1.0..=MAX_DASH_SPEED_MULTIPLIER).contains(&m.dash_speed_multiplier) {
            self.fail(format!(
                "`movement.dash_speed_multiplier` must be between 1 and {MAX_DASH_SPEED_MULTIPLIER} (got {})",
                m.dash_speed_multiplier
            ));
        }
        self.non_negative("movement.dash_secs", m.dash_secs);
        self.non_negative("movement.dash_cooldown_secs", m.dash_cooldown_secs);
        self.fraction("movement.shyness", m.shyness);
        self.fraction("movement.bubble_play_chance", m.bubble_play_chance);
        self.percent(
            "movement.stress_glass_surf_threshold",
            m.stress_glass_surf_threshold,
        );
        if m.surface_air_gulper && m.air_gulp_interval_ticks == 0 {
            self.fail(
                "`movement.air_gulp_interval_ticks` must be at least 1 when `surface_air_gulper` is on (300 ticks is about 30 seconds)",
            );
        }
        if let Some(z) = duplicate(&m.preferred_zones) {
            self.fail(format!(
                "`movement.preferred_zones` lists `{}` more than once",
                enum_name(&z)
            ));
        }
    }

    fn social(&mut self, s: &SocialDef) {
        self.positive("social.school_radius", s.school_radius);
        if let Some(r) = s.separation_radius
            && !(r.is_finite() && r >= 0.0)
        {
            self.fail(format!(
                "`social.separation_radius` must be a finite number >= 0 (got {r})"
            ));
        }
        self.fraction("social.territorial_aggression", s.territorial_aggression);
        if s.min_comfort_group_size > 1 && !s.social_mode.flocks() {
            self.fail(format!(
                "`social.min_comfort_group_size` is {} but `social_mode` is `{}`; only `loose_group` and `tight_school` species need company",
                s.min_comfort_group_size,
                enum_name(&s.social_mode)
            ));
        }
    }

    fn diet(&mut self, d: &DietProfile) {
        let listed: Vec<_> = d.listed().collect();
        for (i, &(list, food)) in listed.iter().enumerate() {
            if let Some(&(first, _)) = listed[..i].iter().find(|(_, f)| *f == food) {
                let hint = if first == "staple_foods" && d.staple_foods == [DietFood::Flakes] {
                    " (`staple_foods` defaults to [\"flakes\"] when left out)"
                } else {
                    ""
                };
                self.fail(format!(
                    "`diet_profile` lists `{}` in both `{first}` and `{list}`; put each food in one list{hint}",
                    food.as_str()
                ));
            }
        }
        if listed.iter().any(|&(_, f)| f == DietFood::BiofilmAlgae) && !d.grazes_tank_algae {
            self.fail(
                "`diet_profile` lists `biofilm_algae` but `grazes_tank_algae` is off; turn it on so the species can reach the algae",
            );
        }
        if listed.is_empty() && !d.grazes_tank_algae && !d.scavenges_detritus {
            self.fail(
                "`diet_profile` gives it nothing to eat: list at least one food, or turn on `grazes_tank_algae` or `scavenges_detritus`",
            );
        }
    }

    fn predation(&mut self, p: &PredationDef) {
        self.percent(
            "predation.predation_hunger_threshold",
            p.predation_hunger_threshold,
        );
        if p.predation_style == PredationStyle::None {
            self.non_negative("predation.predation_radius", p.predation_radius);
        } else {
            self.positive("predation.predation_radius", p.predation_radius);
        }
    }

    fn breeding(&mut self, b: &BreedingDef, class: SpeciesClass) {
        self.fraction("breeding.chance_per_hour", b.chance_per_hour);
        self.non_negative("breeding.cooldown_hours", b.cooldown_hours);
        self.fraction(
            "breeding.inexperienced_clutch_eat_chance",
            b.inexperienced_clutch_eat_chance,
        );
        let [min, max] = b.brood_size;
        if min > max {
            self.fail(format!(
                "`breeding.brood_size` is [{min}, {max}] but the first number (min) must not exceed the second (max)"
            ));
        }
        if b.breeds() && max == 0 {
            self.fail(format!(
                "`breeding.brood_size` must allow at least 1 offspring when `reproduction_mode` is `{}`; set `reproduction_mode = \"none\"` for a species that doesn't breed",
                b.reproduction_mode.as_str()
            ));
        }
        let mode = b.reproduction_mode;
        match class {
            SpeciesClass::Fish if mode.invertebrate_only() => self.fail(format!(
                "`breeding.reproduction_mode = \"{}\"` is for invertebrates; fish use `egg_scatterer`, `broad_leaf_or_slate_spawner`, `cave_spawner`, `bubble_nester`, `livebearer` or `none`",
                mode.as_str()
            )),
            SpeciesClass::Invertebrate
                if !matches!(
                    mode,
                    ReproductionMode::None
                        | ReproductionMode::Livebearer
                        | ReproductionMode::InvertebrateClutch
                        | ReproductionMode::BerriedCarrier
                ) =>
            {
                self.fail(format!(
                    "`breeding.reproduction_mode = \"{}\"` is for fish; invertebrates use `invertebrate_clutch`, `berried_carrier`, `livebearer` or `none`",
                    mode.as_str()
                ))
            }
            _ => {}
        }
        if class == SpeciesClass::Invertebrate
            && (b.parental_care != ParentalCare::None || b.requires_pair_bond)
        {
            self.fail(
                "`breeding.parental_care` and `breeding.requires_pair_bond` only apply to fish; remove them from invertebrates",
            );
        }
        if b.parental_care != ParentalCare::None && !mode.lays_fish_eggs() {
            self.fail(format!(
                "`breeding.parental_care = \"{}\"` needs a clutch to guard, but `reproduction_mode` is `{}`; use an egg-laying mode or `parental_care = \"none\"`",
                enum_name(&b.parental_care),
                mode.as_str()
            ));
        }
        if b.inexperienced_clutch_eat_chance > 0.0 && !mode.lays_fish_eggs() {
            self.fail(format!(
                "`breeding.inexperienced_clutch_eat_chance` is set but `reproduction_mode` `{}` lays no clutch to eat",
                mode.as_str()
            ));
        }
    }
}

/// The first value that appears twice in `items`.
fn duplicate<T: PartialEq + Copy>(items: &[T]) -> Option<T> {
    items
        .iter()
        .enumerate()
        .find(|(i, x)| items[..*i].contains(x))
        .map(|(_, &x)| x)
}

/// The TOML spelling of a unit enum variant.
fn enum_name<T: serde::Serialize>(value: &T) -> String {
    toml::Value::try_from(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "?".to_owned())
}

impl Validate for PlantSpeciesDef {
    fn problems(&self) -> Vec<String> {
        let mut c = Checker::default();
        c.id(&self.id);
        c.name(&self.name);
        match &self.art {
            PlantArt::Segmented(art) => {
                if art.sway.is_empty() {
                    c.fail("`art.sway` must list at least one glyph");
                }
                for &g in art.sway.iter().chain(&art.tip) {
                    c.glyph("art.sway", g);
                }
                c.ordered("art.height", &art.height);
                if art.height.max == 0 {
                    c.fail("`art.height.max` must be at least 1");
                }
            }
            PlantArt::Staged(art) => {
                if art.stages.is_empty() {
                    c.fail("`art.stages` must contain at least one stage");
                }
                for (i, stage) in art.stages.iter().enumerate() {
                    let field = format!("art.stages[{i}]");
                    c.sprite(&field, stage);
                    c.no_climb_frames(&field, stage);
                }
            }
        }
        let g = &self.growth;
        c.non_negative("growth.growth_per_hour", g.growth_per_hour);
        c.fraction("growth.spread_chance_per_hour", g.spread_chance_per_hour);
        if g.spread_distance == Some(0) {
            c.fail("`growth.spread_distance` must be at least 1");
        }
        if g.max_count == Some(0) {
            c.fail("`growth.max_count` must be at least 1 (use `spread_mode = \"none\"`)");
        }
        if let Some(l) = g.lifespan_hours {
            c.positive("growth.lifespan_hours", l);
        }
        c.temperature("growth.temperature", &g.temperature);
        c.non_negative(
            "effects.waste_absorption_per_hour",
            self.effects.waste_absorption_per_hour,
        );
        c.fraction("effects.algae_suppression", self.effects.algae_suppression);
        c.non_negative("spawn_weight", self.spawn_weight);
        c.finish()
    }
}

impl Validate for DecorationDef {
    fn problems(&self) -> Vec<String> {
        let mut c = Checker::default();
        c.id(&self.id);
        c.name(&self.name);
        c.sprite("sprite", &self.sprite);
        c.no_climb_frames("sprite", &self.sprite);
        c.points(&self.points, &self.sprite);
        let s = &self.stats;
        c.non_negative("stats.bubbles_per_minute", s.bubbles_per_minute);
        if s.bubbles_per_minute > 0.0 && !self.points.iter().any(|p| p.name == "bubbles") {
            c.fail(
                "`stats.bubbles_per_minute` is set but there is no point named \"bubbles\" to emit them from",
            );
        }
        c.non_negative("stats.algae_buildup_per_hour", s.algae_buildup_per_hour);
        c.finite("stats.water_quality_per_hour", s.water_quality_per_hour);
        c.finite("stats.ph_per_hour", s.ph_per_hour);
        c.fraction("stats.stress_reduction", s.stress_reduction);
        c.finish()
    }
}
