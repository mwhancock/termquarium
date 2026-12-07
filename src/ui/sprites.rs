//! Multi-line ASCII sprite compilation, mirroring, tinting, and rendering.

use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::content::{
    ColorSpec, ContentRegistry, DecorationDef, NamedColor, PlantArt, PlantPlacement,
    PlantSpeciesDef, Point, Sprite,
};
use crate::sim::entities::{ColorVariant, Facing, Fish, LifeStage};
use crate::sim::flora::Plant;
use crate::sim::hardscape::{PlacedDecoration, decoration_origin};
use crate::sim::invertebrates::Invertebrate;
use crate::sim::surface::{Contact, Heading, WallSide};

/// One visible cell of a compiled sprite frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpriteCell {
    pub glyph: char,
    pub color: ColorSpec,
}

/// A single pre-parsed animation frame for one facing direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteFrame {
    pub width: u16,
    pub height: u16,
    pub anchor: Point,
    /// `height` rows of `width` cells; `None` is transparent.
    pub rows: Vec<Vec<Option<SpriteCell>>>,
}

/// Compiled right-facing and left-facing animation frames for a species.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledSprite {
    pub right_frames: Vec<SpriteFrame>,
    pub left_frames: Vec<SpriteFrame>,
    pub frame_ticks: u32,
    pub base_color: ColorSpec,
    /// Vertical poses for clinging to the side glass, if the art has them.
    pub climb: Option<ClimbFrames>,
}

/// A climber's vertical poses for each wall and heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClimbFrames {
    pub left_up: Vec<SpriteFrame>,
    pub left_down: Vec<SpriteFrame>,
    pub right_up: Vec<SpriteFrame>,
    pub right_down: Vec<SpriteFrame>,
}

impl ClimbFrames {
    /// Compile `sprite`'s climbing art, if it has any.
    ///
    /// The art is drawn on the left glass heading up. Heading down uses
    /// `climb_down_frames`, or the up frames flipped top to bottom; the right
    /// glass mirrors the left.
    fn from_sprite(sprite: &Sprite) -> Option<Self> {
        if !sprite.has_climb_frames() {
            return None;
        }
        let width = sprite.climb_width();
        let height = sprite.climb_height();
        let anchor = sprite.climb_anchor();
        let mask = &sprite.climb_mask;
        let compile = |frames: &[Vec<String>], mirrored: bool, flipped: bool| -> Vec<SpriteFrame> {
            frames
                .iter()
                .map(|lines| {
                    let art = FrameArt {
                        lines,
                        mask,
                        width,
                        height,
                        anchor,
                    };
                    build_frame_from(&art, sprite, mirrored, flipped)
                })
                .collect()
        };
        let (down, flip_down) = if sprite.climb_down_frames.is_empty() {
            (&sprite.climb_up_frames, true)
        } else {
            (&sprite.climb_down_frames, false)
        };
        Some(Self {
            left_up: compile(&sprite.climb_up_frames, false, false),
            left_down: compile(down, false, flip_down),
            right_up: compile(&sprite.climb_up_frames, true, false),
            right_down: compile(down, true, flip_down),
        })
    }

    /// The poses for clinging to `side` while heading `heading`.
    pub fn frames(&self, side: WallSide, heading: Heading) -> &[SpriteFrame] {
        match (side, heading) {
            (WallSide::Left, Heading::Up) => &self.left_up,
            (WallSide::Left, Heading::Down) => &self.left_down,
            (WallSide::Right, Heading::Up) => &self.right_up,
            (WallSide::Right, Heading::Down) => &self.right_down,
        }
    }
}

impl CompiledSprite {
    /// Compile a [`Sprite`] definition into right-facing and mirrored left-facing frames.
    pub fn from_sprite(sprite: &Sprite) -> Self {
        let width = sprite.width();
        let height = sprite.height();
        let frame_ticks = sprite.frame_ticks.max(1);

        let right_frames: Vec<SpriteFrame> = sprite
            .frames
            .iter()
            .map(|lines| build_frame(lines, width, height, sprite, false))
            .collect();

        let left_frames: Vec<SpriteFrame> = if sprite.mirror {
            sprite
                .frames
                .iter()
                .map(|lines| build_frame(lines, width, height, sprite, true))
                .collect()
        } else {
            right_frames.clone()
        };

        Self {
            right_frames,
            left_frames,
            frame_ticks,
            base_color: sprite.color,
            climb: ClimbFrames::from_sprite(sprite),
        }
    }

    /// Select the active animation frame for `facing` at `tick`.
    pub fn frame(&self, facing: Facing, tick: u64) -> Option<&SpriteFrame> {
        let frames = match facing {
            Facing::Right => &self.right_frames,
            Facing::Left => &self.left_frames,
        };
        self.pick(frames, tick)
    }

    /// Select the active frame for a creature with `contact`: its climbing
    /// pose when it clings to the glass and has one, otherwise its normal
    /// art for `facing`.
    pub fn frame_for_contact(
        &self,
        contact: Contact,
        facing: Facing,
        tick: u64,
    ) -> Option<&SpriteFrame> {
        if let (Some(climb), Some((side, heading))) = (&self.climb, contact.wall()) {
            return self.pick(climb.frames(side, heading), tick);
        }
        self.frame(facing, tick)
    }

    fn pick<'a>(&self, frames: &'a [SpriteFrame], tick: u64) -> Option<&'a SpriteFrame> {
        if frames.is_empty() {
            return None;
        }
        let idx = ((tick / u64::from(self.frame_ticks)) as usize) % frames.len();
        frames.get(idx)
    }
}

/// Top-left cell of a `size` sprite anchored at `anchor` for a creature at
/// `(x, y)` with `contact`, kept wholly inside the `width` x `water_rows`
/// water so no row or column is clipped.
///
/// A creature on the glass sits flush against that wall (the tank border is
/// drawn outside the water area, so column `0` and `width - 1` are the cells
/// touching the glass), and a creature on the floor sits flush on top of the
/// substrate: its bottom row is the row just above the gravel under its
/// widest column. `ground` is the sculpted substrate profile (extra gravel
/// rows per column, empty for a flat floor); no sprite is ever drawn down
/// into it.
#[allow(clippy::too_many_arguments)]
pub fn sprite_origin(
    x: f32,
    y: f32,
    contact: Contact,
    size: (u16, u16),
    anchor: Point,
    width: u16,
    water_rows: u16,
    ground: &[u16],
) -> (i32, i32) {
    let (w, h) = (i32::from(size.0), i32::from(size.1));
    let max_origin_x = (i32::from(width) - w).max(0);
    let origin_x = match contact.wall() {
        Some((WallSide::Left, _)) => 0,
        Some((WallSide::Right, _)) => max_origin_x,
        None => (x.round() as i32 - i32::from(anchor.x)).clamp(0, max_origin_x),
    };
    let lift = tallest_ground(ground, origin_x, w);
    let max_origin_y = (i32::from(water_rows) - lift - h).max(0);
    let origin_y = match contact {
        Contact::Floor => max_origin_y,
        _ => (y.round() as i32 - i32::from(anchor.y)).clamp(0, max_origin_y),
    };
    (origin_x, origin_y)
}

/// The tallest gravel (in rows above the flat floor) under the `w` columns
/// starting at `left`. Columns outside `ground` count as flat.
fn tallest_ground(ground: &[u16], left: i32, w: i32) -> i32 {
    (left..left + w.max(1))
        .filter_map(|c| usize::try_from(c).ok())
        .filter_map(|c| ground.get(c))
        .map(|&h| i32::from(h))
        .max()
        .unwrap_or(0)
}

/// Collection of compiled species, plant, and decoration sprites loaded from a [`ContentRegistry`].
#[derive(Debug, Clone, Default)]
pub struct SpriteAtlas {
    species: HashMap<String, CompiledSprite>,
    plants: HashMap<String, Vec<CompiledSprite>>,
    decor: HashMap<String, CompiledSprite>,
}

impl SpriteAtlas {
    /// Compile sprites for every species, staged plant, and decoration registered in `registry`.
    pub fn from_registry(registry: &ContentRegistry) -> Self {
        let mut species = HashMap::with_capacity(registry.species.len());
        for def in registry.species.iter() {
            species.insert(def.id.clone(), CompiledSprite::from_sprite(&def.sprite));
        }
        let mut plants = HashMap::new();
        for def in registry.plants.iter() {
            if let PlantArt::Staged(art) = &def.art {
                let stages = art.stages.iter().map(CompiledSprite::from_sprite).collect();
                plants.insert(def.id.clone(), stages);
            }
        }
        let mut decor = HashMap::with_capacity(registry.decor.len());
        for def in registry.decor.iter() {
            decor.insert(def.id.clone(), CompiledSprite::from_sprite(&def.sprite));
        }
        Self {
            species,
            plants,
            decor,
        }
    }

    /// Look up the compiled full-size sprite for a species id.
    #[allow(dead_code)]
    pub fn get(&self, species_id: &str) -> Option<&CompiledSprite> {
        self.species.get(species_id)
    }

    /// Resolve the frame to render for `fish` at `tick`, scaling complexity by [`LifeStage`].
    ///
    /// - [`LifeStage::Fry`] uses tiny 2-character ASCII sprites (`.>` / `,>` or `<.` / `<,`).
    /// - [`LifeStage::Juvenile`], [`LifeStage::Adult`], and [`LifeStage::Elder`] use the
    ///   species' full multi-line animated sprite from [`ContentRegistry`].
    pub fn frame_for(&self, fish: &Fish, tick: u64) -> Option<SpriteFrame> {
        let compiled = self.species.get(&fish.species_id)?;
        let anim_tick = tick.wrapping_add(fish.anim_offset);
        if fish.life_stage == LifeStage::Fry {
            return Some(fry_frame(fish.facing, anim_tick, compiled.base_color));
        }
        compiled
            .frame_for_contact(fish.contact, fish.facing, anim_tick)
            .cloned()
    }

    /// Draw `fish` into `buf` within `area`, clipping safely to `(0..width, 0..water_rows)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_fish(
        &self,
        fish: &Fish,
        tick: u64,
        area: Rect,
        width: u16,
        water_rows: u16,
        ground: &[u16],
        buf: &mut Buffer,
    ) {
        if width == 0 || water_rows == 0 {
            return;
        }
        let Some(frame) = self.frame_for(fish, tick) else {
            return;
        };

        let (origin_x, origin_y) = sprite_origin(
            fish.x,
            fish.y,
            fish.contact,
            (frame.width, frame.height),
            frame.anchor,
            width,
            water_rows,
            ground,
        );
        let max_x = i32::from(width);
        let max_y = i32::from(water_rows);

        for (dy, row) in frame.rows.iter().enumerate() {
            let cy = origin_y + dy as i32;
            if cy < 0 || cy >= max_y {
                continue;
            }
            for (dx, cell) in row.iter().enumerate() {
                let Some(sprite_cell) = cell else {
                    continue;
                };
                let cx = origin_x + dx as i32;
                if cx < 0 || cx >= max_x {
                    continue;
                }
                let mut style = Style::new().fg(fish_color(sprite_cell.color, fish));
                if fish.life_stage == LifeStage::Elder || !fish.is_alive() {
                    style = style.add_modifier(Modifier::DIM);
                }
                // Dead fish get crossed-out eyes.
                let glyph = match sprite_cell.glyph {
                    'o' if !fish.is_alive() => 'x',
                    g => g,
                };
                if let Some(buf_cell) = buf.cell_mut((area.x + cx as u16, area.y + cy as u16)) {
                    buf_cell.set_char(glyph).set_style(style);
                }
            }
        }
    }

    /// Draw a cleaner invertebrate into `buf` within `area`.
    ///
    /// Fry are drawn as a single tiny glyph; adults use their species sprite.
    /// A berried shrimp gets a cluster of egg cells behind it.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_invertebrate(
        &self,
        inv: &Invertebrate,
        tick: u64,
        area: Rect,
        width: u16,
        water_rows: u16,
        ground: &[u16],
        buf: &mut Buffer,
    ) {
        if width == 0 || water_rows == 0 || !inv.is_alive() {
            return;
        }
        let Some(compiled) = self.species.get(&inv.species_id) else {
            return;
        };
        let max_x = i32::from(width);
        let max_y = i32::from(water_rows);
        let color = spec_to_color(compiled.base_color);

        if inv.life_stage == LifeStage::Fry {
            let x = inv.x.round() as i32;
            // Never buried in a mound: rest on the gravel under this column.
            let y = (inv.y.round() as i32).min(max_y - 1 - tallest_ground(ground, x, 1));
            if (0..max_x).contains(&x)
                && (0..max_y).contains(&y)
                && let Some(cell) = buf.cell_mut((area.x + x as u16, area.y + y as u16))
            {
                cell.set_char(inv.baby_glyph())
                    .set_style(Style::new().fg(color).add_modifier(Modifier::DIM));
            }
            return;
        }

        let anim_tick = tick.wrapping_add(inv.anim_offset);
        let contact = inv.contact();
        let Some(frame) = compiled.frame_for_contact(contact, inv.facing, anim_tick) else {
            return;
        };
        // Keep the whole sprite inside the tank, flush against the glass for
        // a snail clinging to it, instead of slicing it in half.
        let (origin_x, origin_y) = sprite_origin(
            inv.x,
            inv.y,
            contact,
            (frame.width, frame.height),
            frame.anchor,
            width,
            water_rows,
            ground,
        );
        for (dy, row) in frame.rows.iter().enumerate() {
            let cy = origin_y + dy as i32;
            if cy < 0 || cy >= max_y {
                continue;
            }
            for (dx, cell) in row.iter().enumerate() {
                let Some(sprite_cell) = cell else {
                    continue;
                };
                let cx = origin_x + dx as i32;
                if cx < 0 || cx >= max_x {
                    continue;
                }
                if let Some(buf_cell) = buf.cell_mut((area.x + cx as u16, area.y + cy as u16)) {
                    buf_cell
                        .set_char(sprite_cell.glyph)
                        .set_style(Style::new().fg(spec_to_color(sprite_cell.color)));
                }
            }
        }

        if inv.berried {
            let dir = match inv.facing {
                Facing::Right => -1,
                Facing::Left => 1,
            };
            let bx = inv.x.round() as i32 + dir;
            let by = (inv.y.round() as i32).min(max_y - 1 - tallest_ground(ground, bx, 1));
            if (0..max_x).contains(&bx)
                && (0..max_y).contains(&by)
                && let Some(cell) = buf.cell_mut((area.x + bx as u16, area.y + by as u16))
            {
                cell.set_char('o')
                    .set_style(Style::new().fg(Color::Rgb(235, 120, 130)));
            }
        }
    }

    /// Draw a living aquatic plant into `buf` within `area`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_plant(
        &self,
        plant: &Plant,
        def: &PlantSpeciesDef,
        tick: u64,
        area: Rect,
        width: u16,
        water_rows: u16,
        buf: &mut Buffer,
    ) {
        if width == 0 || water_rows == 0 {
            return;
        }
        let max_x = i32::from(width);
        let max_y = i32::from(water_rows);

        match &def.art {
            PlantArt::Segmented(art) => {
                let Some(base_y) = water_rows.checked_sub(1) else {
                    return;
                };
                let height = plant.rendered_height(def, water_rows);
                let style = Style::new()
                    .fg(spec_to_color(art.color))
                    .add_modifier(Modifier::BOLD);
                for seg in 0..height {
                    let Some(y) = base_y.checked_sub(seg) else {
                        break;
                    };
                    if plant.x < width
                        && y < water_rows
                        && let Some(cell) = buf.cell_mut((area.x + plant.x, area.y + y))
                    {
                        cell.set_char(plant.segment_glyph(def, seg, height, tick))
                            .set_style(style);
                    }
                }
            }
            PlantArt::Staged(_) => {
                let Some(stages) = self.plants.get(&plant.species_id) else {
                    return;
                };
                let Some(compiled) = stages.get(plant.stage_index(def)) else {
                    return;
                };
                let anim_tick = tick.wrapping_add(plant.anim_offset);
                let Some(frame) = compiled.frame(Facing::Right, anim_tick) else {
                    return;
                };
                let origin_x = i32::from(plant.x) - i32::from(frame.anchor.x);
                let origin_y = match def.placement {
                    PlantPlacement::Floating => 0,
                    PlantPlacement::Rooted | PlantPlacement::Attached => {
                        i32::from(water_rows) - i32::from(frame.height)
                    }
                };
                for (dy, row) in frame.rows.iter().enumerate() {
                    let cy = origin_y + dy as i32;
                    if cy < 0 || cy >= max_y {
                        continue;
                    }
                    for (dx, cell) in row.iter().enumerate() {
                        let Some(sprite_cell) = cell else {
                            continue;
                        };
                        let cx = origin_x + dx as i32;
                        if cx < 0 || cx >= max_x {
                            continue;
                        }
                        if let Some(buf_cell) =
                            buf.cell_mut((area.x + cx as u16, area.y + cy as u16))
                        {
                            buf_cell
                                .set_char(sprite_cell.glyph)
                                .set_style(Style::new().fg(spec_to_color(sprite_cell.color)));
                        }
                    }
                }
            }
        }
    }

    /// Draw a placed hardscape decoration into `buf` within `area`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_decoration(
        &self,
        placed: &PlacedDecoration,
        def: &DecorationDef,
        tick: u64,
        area: Rect,
        width: u16,
        water_rows: u16,
        lift: u16,
        buf: &mut Buffer,
    ) {
        if width == 0 || water_rows == 0 {
            return;
        }
        let Some(compiled) = self.decor.get(&placed.decor_id) else {
            return;
        };
        let anim_tick = tick.wrapping_add(placed.anim_offset);
        let Some(frame) = compiled.frame(Facing::Right, anim_tick) else {
            return;
        };
        let (origin_x, origin_y) = decoration_origin(placed, def, water_rows, lift);
        let max_x = i32::from(width);
        let max_y = i32::from(water_rows);

        for (dy, row) in frame.rows.iter().enumerate() {
            let cy = origin_y + dy as i32;
            if cy < 0 || cy >= max_y {
                continue;
            }
            for (dx, cell) in row.iter().enumerate() {
                let Some(sprite_cell) = cell else {
                    continue;
                };
                let cx = origin_x + dx as i32;
                if cx < 0 || cx >= max_x {
                    continue;
                }
                if let Some(buf_cell) = buf.cell_mut((area.x + cx as u16, area.y + cy as u16)) {
                    buf_cell
                        .set_char(sprite_cell.glyph)
                        .set_style(Style::new().fg(spec_to_color(sprite_cell.color)));
                }
            }
        }
    }
}

/// Build a tiny 2-character ASCII sprite frame for [`LifeStage::Fry`].
pub fn fry_frame(facing: Facing, tick: u64, color: ColorSpec) -> SpriteFrame {
    let phase = (tick / 5) % 2;
    let glyphs: [char; 2] = match (facing, phase) {
        (Facing::Right, 0) => ['.', '>'],
        (Facing::Right, _) => [',', '>'],
        (Facing::Left, 0) => ['<', '.'],
        (Facing::Left, _) => ['<', ','],
    };
    let anchor = match facing {
        Facing::Right => Point { x: 1, y: 0 },
        Facing::Left => Point { x: 0, y: 0 },
    };
    let row = glyphs
        .into_iter()
        .map(|glyph| Some(SpriteCell { glyph, color }))
        .collect();
    SpriteFrame {
        width: 2,
        height: 1,
        anchor,
        rows: vec![row],
    }
}

/// Horizontally mirror an ASCII art character for left-facing sprites.
pub fn mirror_char(c: char) -> char {
    match c {
        '<' => '>',
        '>' => '<',
        '/' => '\\',
        '\\' => '/',
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        'd' => 'b',
        'b' => 'd',
        'p' => 'q',
        'q' => 'p',
        other => other,
    }
}

/// Vertically flip an ASCII art character for climbing art heading down.
pub fn flip_char(c: char) -> char {
    match c {
        '^' => 'v',
        'v' => '^',
        '/' => '\\',
        '\\' => '/',
        'A' => 'V',
        'V' => 'A',
        'M' => 'W',
        'W' => 'M',
        'm' => 'w',
        'w' => 'm',
        'n' => 'u',
        'u' => 'n',
        '\'' => '.',
        '.' => '\'',
        '`' => ',',
        ',' => '`',
        other => other,
    }
}

/// One frame of art to compile, with its mask and the size all its frames
/// are padded to.
struct FrameArt<'a> {
    lines: &'a [String],
    mask: &'a [String],
    width: usize,
    height: usize,
    /// Anchor in the unmirrored, unflipped art.
    anchor: Point,
}

fn build_frame(
    lines: &[String],
    width: usize,
    height: usize,
    sprite: &Sprite,
    mirrored: bool,
) -> SpriteFrame {
    let art = FrameArt {
        lines,
        mask: &sprite.mask,
        width,
        height,
        anchor: sprite.anchor,
    };
    build_frame_from(&art, sprite, mirrored, false)
}

/// Compile `art` using `sprite`'s colours, mirrored left-to-right and/or
/// flipped top-to-bottom.
fn build_frame_from(
    art: &FrameArt<'_>,
    sprite: &Sprite,
    mirrored: bool,
    flipped: bool,
) -> SpriteFrame {
    let (width, height) = (art.width, art.height);
    let mut rows = Vec::with_capacity(height);

    for (row_idx, line) in art.lines.iter().enumerate() {
        let mut chars: Vec<char> = line.chars().collect();
        chars.resize(width, ' ');

        let mut mask_chars: Vec<char> = art
            .mask
            .get(row_idx)
            .map(|m| m.chars().collect())
            .unwrap_or_default();
        mask_chars.resize(width, ' ');

        if mirrored {
            chars.reverse();
            for ch in &mut chars {
                *ch = mirror_char(*ch);
            }
            mask_chars.reverse();
        }
        if flipped {
            for ch in &mut chars {
                *ch = flip_char(*ch);
            }
        }

        let mut row = Vec::with_capacity(width);
        for (ch, mask_ch) in chars.into_iter().zip(mask_chars) {
            if ch == ' ' {
                row.push(None);
            } else {
                let color = if mask_ch != ' ' {
                    sprite
                        .palette
                        .get(&mask_ch.to_string())
                        .copied()
                        .unwrap_or(sprite.color)
                } else {
                    sprite.color
                };
                row.push(Some(SpriteCell { glyph: ch, color }));
            }
        }
        rows.push(row);
    }
    if flipped {
        rows.reverse();
    }

    let last_col = width.saturating_sub(1) as u16;
    let last_row = height.saturating_sub(1) as u16;
    let anchor_x = if mirrored {
        last_col.saturating_sub(art.anchor.x)
    } else {
        art.anchor.x.min(last_col)
    };
    let anchor_y = if flipped {
        last_row.saturating_sub(art.anchor.y)
    } else {
        art.anchor.y.min(last_row)
    };

    SpriteFrame {
        width: width as u16,
        height: height as u16,
        anchor: Point {
            x: anchor_x,
            y: anchor_y,
        },
        rows,
    }
}

/// Colour of a corpse, whatever its species.
const DEAD_COLOR: Color = Color::Rgb(120, 120, 112);
/// Murky green a sick fish fades toward as its illness worsens.
const SICKLY: (u8, u8, u8) = (150, 170, 70);

/// How far vibrancy must stray from normal before the colours change, so a
/// healthy fish keeps its exact palette (including named terminal colours).
const VIBRANCY_DEADBAND: f32 = 0.03;

/// The colour of one sprite cell of `fish`, including variant, condition,
/// sickness and death tints.
pub fn fish_color(spec: ColorSpec, fish: &Fish) -> Color {
    if !fish.is_alive() {
        return DEAD_COLOR;
    }
    let base = apply_vibrancy(
        apply_color_variant(spec, fish.color_variant),
        spec,
        fish.vibrancy(),
    );
    let Some(sickness) = fish.sickness else {
        return base;
    };
    let (r, g, b) = match base {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => spec_to_rgb(spec),
    };
    let weight = 0.4 + 0.4 * sickness.severity.clamp(0.0, 1.0);
    let blend = |base: u8, target: u8| -> u8 {
        ((base as f32) * (1.0 - weight) + (target as f32) * weight)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::Rgb(blend(r, SICKLY.0), blend(g, SICKLY.1), blend(b, SICKLY.2))
}

/// Saturate (`vibrancy > 1`) or fade (`< 1`) `color`: a poorly kept fish
/// loses its colour toward a dull grey, a conditioned one glows. `spec` gives
/// the RGB for a named terminal colour.
pub fn apply_vibrancy(color: Color, spec: ColorSpec, vibrancy: f32) -> Color {
    if !vibrancy.is_finite() || (vibrancy - 1.0).abs() < VIBRANCY_DEADBAND {
        return color;
    }
    let (r, g, b) = match color {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => spec_to_rgb(spec),
    };
    let v = vibrancy.clamp(0.0, 1.25);
    let lum = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    // Faded fish also darken a touch, so they look washed out, not pastel.
    let shade = 0.7 + 0.3 * v.min(1.0);
    let channel = |c: u8| -> u8 {
        ((lum + (f32::from(c) - lum) * v) * shade)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::Rgb(channel(r), channel(g), channel(b))
}

/// Convert a content [`ColorSpec`] into a `ratatui` [`Color`], applying a [`ColorVariant`] tint.
pub fn apply_color_variant(spec: ColorSpec, variant: ColorVariant) -> Color {
    if variant == ColorVariant::Standard {
        return spec_to_color(spec);
    }
    let (r, g, b) = spec_to_rgb(spec);
    let (tr, tg, tb, weight) = match variant {
        ColorVariant::Standard => return spec_to_color(spec),
        ColorVariant::Gold => (255, 205, 65, 0.55),
        ColorVariant::Albino => (248, 232, 234, 0.72),
        ColorVariant::Pastel => (228, 224, 246, 0.48),
    };
    let blend = |base: u8, target: u8| -> u8 {
        ((base as f32) * (1.0 - weight) + (target as f32) * weight)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::Rgb(blend(r, tr), blend(g, tg), blend(b, tb))
}

fn spec_to_color(spec: ColorSpec) -> Color {
    match spec {
        ColorSpec::Rgb(r, g, b) => Color::Rgb(r, g, b),
        ColorSpec::Named(n) => match n {
            NamedColor::Default => Color::Reset,
            NamedColor::Black => Color::Black,
            NamedColor::Red => Color::Red,
            NamedColor::Green => Color::Green,
            NamedColor::Yellow => Color::Yellow,
            NamedColor::Blue => Color::Blue,
            NamedColor::Magenta => Color::Magenta,
            NamedColor::Cyan => Color::Cyan,
            NamedColor::Gray => Color::Gray,
            NamedColor::DarkGray => Color::DarkGray,
            NamedColor::LightRed => Color::LightRed,
            NamedColor::LightGreen => Color::LightGreen,
            NamedColor::LightYellow => Color::LightYellow,
            NamedColor::LightBlue => Color::LightBlue,
            NamedColor::LightMagenta => Color::LightMagenta,
            NamedColor::LightCyan => Color::LightCyan,
            NamedColor::White => Color::White,
        },
    }
}

fn spec_to_rgb(spec: ColorSpec) -> (u8, u8, u8) {
    match spec {
        ColorSpec::Rgb(r, g, b) => (r, g, b),
        ColorSpec::Named(n) => match n {
            NamedColor::Default | NamedColor::White => (235, 235, 235),
            NamedColor::Black => (24, 24, 24),
            NamedColor::Red => (205, 55, 55),
            NamedColor::Green => (60, 175, 85),
            NamedColor::Yellow => (215, 185, 55),
            NamedColor::Blue => (65, 115, 215),
            NamedColor::Magenta => (185, 80, 195),
            NamedColor::Cyan => (65, 185, 200),
            NamedColor::Gray => (165, 165, 165),
            NamedColor::DarkGray => (95, 95, 95),
            NamedColor::LightRed => (245, 110, 110),
            NamedColor::LightGreen => (115, 230, 135),
            NamedColor::LightYellow => (250, 230, 115),
            NamedColor::LightBlue => (120, 170, 250),
            NamedColor::LightMagenta => (235, 140, 245),
            NamedColor::LightCyan => (115, 235, 245),
        },
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::SmallRng;

    use super::*;
    use crate::sim::invertebrates::Surface;

    fn frame_to_strings(frame: &SpriteFrame) -> Vec<String> {
        frame
            .rows
            .iter()
            .map(|row| row.iter().map(|c| c.map_or(' ', |sc| sc.glyph)).collect())
            .collect()
    }

    #[test]
    fn loads_multiline_sprites_with_left_right_and_animation_frames() {
        let reg = ContentRegistry::builtin();
        let atlas = SpriteAtlas::from_registry(&reg);

        for id in ["neon_tetra", "angelfish", "corydoras_catfish"] {
            let compiled = atlas
                .get(id)
                .unwrap_or_else(|| panic!("missing sprite for {id}"));
            assert!(
                compiled.right_frames.len() >= 2,
                "{id} should have animation frames"
            );
            assert_eq!(compiled.right_frames.len(), compiled.left_frames.len());
            assert!(
                compiled.right_frames[0].height >= 2,
                "{id} should be multi-line"
            );
        }

        // Verify angelfish mirroring.
        let angel = atlas.get("angelfish").unwrap();
        assert_eq!(
            frame_to_strings(&angel.right_frames[0]),
            vec!["  /|  ", ">< o >", "  \\|  "]
        );
        assert_eq!(
            frame_to_strings(&angel.left_frames[0]),
            vec!["  |\\  ", "< o ><", "  |/  "]
        );
        assert_eq!(angel.right_frames[0].anchor, Point { x: 3, y: 1 });
        assert_eq!(angel.left_frames[0].anchor, Point { x: 2, y: 1 });

        // Verify neon tetra mask color moves to the right side (tail) when facing left.
        let tetra = atlas.get("neon_tetra").unwrap();
        assert_eq!(
            tetra.right_frames[0].rows[1][0].unwrap().color,
            ColorSpec::Named(NamedColor::Red)
        );
        assert_eq!(
            tetra.left_frames[0].rows[1][4].unwrap().color,
            ColorSpec::Named(NamedColor::Red)
        );
    }

    #[test]
    fn fry_uses_tiny_sprite_while_older_stages_use_full_multiline_sprite() {
        let reg = ContentRegistry::builtin();
        let atlas = SpriteAtlas::from_registry(&reg);
        let mut rng = SmallRng::seed_from_u64(12);
        let angel_def = reg.species.get("angelfish").unwrap();

        let fry = Fish::spawn(
            1,
            angel_def,
            LifeStage::Fry,
            ColorVariant::Standard,
            60,
            20,
            10,
            &mut rng,
        );
        let fry_f = atlas.frame_for(&fry, 0).unwrap();
        assert_eq!(fry_f.height, 1);
        assert!(fry_f.width <= 2);

        for stage in [LifeStage::Juvenile, LifeStage::Adult, LifeStage::Elder] {
            let fish = Fish::spawn(
                2,
                angel_def,
                stage,
                ColorVariant::Standard,
                60,
                20,
                10,
                &mut rng,
            );
            let f = atlas.frame_for(&fish, 0).unwrap();
            assert_eq!(
                f.height, 3,
                "stage {stage:?} should use full 3-line angelfish sprite"
            );
            assert_eq!(f.width, 6);
        }
    }

    #[test]
    fn color_variants_produce_distinct_tints() {
        let base = ColorSpec::Named(NamedColor::LightCyan);
        let std_c = apply_color_variant(base, ColorVariant::Standard);
        let gold_c = apply_color_variant(base, ColorVariant::Gold);
        let albino_c = apply_color_variant(base, ColorVariant::Albino);
        let pastel_c = apply_color_variant(base, ColorVariant::Pastel);

        assert_ne!(std_c, gold_c);
        assert_ne!(gold_c, albino_c);
        assert_ne!(albino_c, pastel_c);
        assert_ne!(std_c, pastel_c);
    }

    #[test]
    fn drawing_at_edges_and_tiny_buffers_never_panics() {
        let reg = ContentRegistry::builtin();
        let atlas = SpriteAtlas::from_registry(&reg);
        let mut rng = SmallRng::seed_from_u64(3);
        let angel_def = reg.species.get("angelfish").unwrap();
        let mut fish = Fish::spawn(
            1,
            angel_def,
            LifeStage::Adult,
            ColorVariant::Pastel,
            60,
            20,
            10,
            &mut rng,
        );

        for (x, y) in [(-5.0, -5.0), (0.0, 0.0), (59.0, 19.0), (200.0, 200.0)] {
            fish.x = x;
            fish.y = y;
            let area = Rect::new(0, 0, 10, 5);
            let mut buf = Buffer::empty(area);
            atlas.draw_fish(&fish, 0, area, 10, 4, &[], &mut buf);
        }
    }

    fn wall(side: WallSide, heading: Heading) -> Contact {
        Contact::Wall { side, heading }
    }

    fn buffer_rows(buf: &Buffer) -> Vec<String> {
        let area = buf.area;
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol().chars().next().unwrap_or(' '))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn climbing_frames_compile_for_each_wall_and_heading() {
        let reg = ContentRegistry::builtin();
        let atlas = SpriteAtlas::from_registry(&reg);
        let mystery = atlas.get("mystery_snail").unwrap();
        let climb = mystery.climb.as_ref().expect("mystery snail climbs");

        let strings = |side, heading| frame_to_strings(&climb.frames(side, heading)[0]);
        assert_eq!(
            strings(WallSide::Left, Heading::Up),
            vec!["|^o ", "|.-.", "|(@)", "|`-'"]
        );
        // Heading down flips the art top to bottom: the head leads downward.
        assert_eq!(
            strings(WallSide::Left, Heading::Down),
            vec!["|,-.", "|(@)", "|'-'", "|vo "]
        );
        // The right pane mirrors it, foot against the right-hand glass.
        assert_eq!(
            strings(WallSide::Right, Heading::Up),
            vec![" o^|", ".-.|", "(@)|", "'-`|"]
        );
        assert_eq!(
            strings(WallSide::Right, Heading::Down),
            vec![".-,|", "(@)|", "'-'|", " ov|"]
        );
        // The eye colour follows the art when it is flipped and mirrored.
        let eye = ColorSpec::Named(NamedColor::LightYellow);
        assert_eq!(climb.left_up[0].rows[0][2].unwrap().color, eye);
        assert_eq!(climb.left_down[0].rows[3][2].unwrap().color, eye);
        assert_eq!(climb.right_up[0].rows[0][1].unwrap().color, eye);
        // Anchored on the glass-side column, halfway down.
        assert_eq!(climb.left_up[0].anchor, Point { x: 0, y: 1 });
        assert_eq!(climb.left_down[0].anchor, Point { x: 0, y: 2 });
        assert_eq!(climb.right_up[0].anchor, Point { x: 3, y: 1 });

        // Every built-in glass climber has a climbing pose.
        for def in reg.species.iter().filter(|d| d.movement.climbs_glass()) {
            assert!(
                atlas.get(&def.id).unwrap().climb.is_some(),
                "{} climbs the glass but has no climb frames",
                def.id
            );
        }
    }

    #[test]
    fn contact_selects_the_climbing_pose() {
        let reg = ContentRegistry::builtin();
        let atlas = SpriteAtlas::from_registry(&reg);
        let nerite = atlas.get("nerite_snail").unwrap();
        let pick = |contact, facing| {
            frame_to_strings(nerite.frame_for_contact(contact, facing, 0).unwrap())
        };

        assert_eq!(
            pick(wall(WallSide::Left, Heading::Up), Facing::Right),
            ["|\\", "|@"]
        );
        assert_eq!(
            pick(wall(WallSide::Left, Heading::Down), Facing::Right),
            ["|@", "|/"]
        );
        assert_eq!(
            pick(wall(WallSide::Right, Heading::Up), Facing::Left),
            ["/|", "@|"]
        );
        assert_eq!(
            pick(wall(WallSide::Right, Heading::Down), Facing::Left),
            ["@|", "\\|"]
        );
        // Off the glass it keeps its normal, horizontal art.
        assert_eq!(pick(Contact::Floor, Facing::Right), ["_@/"]);
        assert_eq!(pick(Contact::Free, Facing::Left), ["\\@_"]);

        // A species without climbing art falls back to its normal frames.
        let cory = atlas.get("corydoras_catfish").unwrap();
        assert!(cory.climb.is_none());
        assert_eq!(
            cory.frame_for_contact(wall(WallSide::Left, Heading::Up), Facing::Right, 0),
            cory.frame(Facing::Right, 0)
        );
    }

    #[test]
    fn sprite_origin_sits_flush_on_the_glass_and_inside_the_water() {
        let anchor = Point { x: 0, y: 1 };
        let size = (4, 4);
        // Left glass: column 0, whatever the anchor position says.
        let left = wall(WallSide::Left, Heading::Up);
        assert_eq!(
            sprite_origin(2.6, 8.0, left, size, anchor, 30, 12, &[]),
            (0, 7)
        );
        // Right glass: the last column touches the right-hand pane.
        let right = wall(WallSide::Right, Heading::Down);
        assert_eq!(
            sprite_origin(29.0, 8.0, right, size, anchor, 30, 12, &[]),
            (26, 7)
        );
        // Multi-line art never pokes out of the top or bottom.
        assert_eq!(
            sprite_origin(0.0, 0.0, left, size, anchor, 30, 12, &[]),
            (0, 0)
        );
        assert_eq!(
            sprite_origin(0.0, 11.0, left, size, anchor, 30, 12, &[]),
            (0, 8)
        );
        assert_eq!(
            sprite_origin(0.0, -9.0, right, size, anchor, 30, 12, &[]),
            (26, 0)
        );
        // Free swimmers are clamped too.
        assert_eq!(
            sprite_origin(40.0, 50.0, Contact::Free, size, anchor, 30, 12, &[]),
            (26, 8)
        );
        // A sprite bigger than the tank is pinned to the top-left.
        assert_eq!(
            sprite_origin(5.0, 5.0, right, (40, 20), anchor, 30, 12, &[]),
            (0, 0)
        );
        // Floor contact pins the bottom row flush against the substrate even if
        // the anchor is mid-sprite or `y` is slightly above `max_y`.
        assert_eq!(
            sprite_origin(10.0, 9.6, Contact::Floor, size, anchor, 30, 12, &[]),
            (10, 8)
        );
        // Sculpted gravel raises the floor: the bottom row rests on the tallest
        // column under the sprite, and nothing sinks into it.
        let mound = [0, 0, 3, 1, 0];
        assert_eq!(
            sprite_origin(
                1.0,
                11.0,
                Contact::Floor,
                (4, 1),
                Point { x: 0, y: 0 },
                30,
                12,
                &mound
            ),
            (1, 8)
        );
        assert_eq!(
            sprite_origin(
                1.0,
                11.0,
                Contact::Free,
                (4, 1),
                Point { x: 0, y: 0 },
                30,
                12,
                &mound
            ),
            (1, 8)
        );
        assert_eq!(
            sprite_origin(
                10.0,
                11.0,
                Contact::Floor,
                (4, 1),
                Point { x: 0, y: 0 },
                30,
                12,
                &mound
            ),
            (10, 11)
        );
        // Free swimmers (e.g. hopping shrimp or structure climbers) keep `y`.
        assert_eq!(
            sprite_origin(10.0, 6.0, Contact::Free, size, anchor, 30, 12, &[]),
            (10, 5)
        );
    }

    #[test]
    fn floor_creatures_draw_flush_above_substrate() {
        use crate::sim::entities::{ColorVariant, Fish, valid_bounds};

        let reg = ContentRegistry::builtin();
        let atlas = SpriteAtlas::from_registry(&reg);
        let (width, water_rows) = (30u16, 12u16);
        let area = Rect::new(0, 0, width, water_rows);
        let mut rng = SmallRng::seed_from_u64(3);

        // Floor-resting Corydoras (2 rows tall, anchor at bottom row).
        let cory_def = reg.species.get("corydoras_catfish").unwrap();
        let (_, _, _, max_y) = valid_bounds(width, water_rows, Some(cory_def), LifeStage::Adult);
        let mut cory = Fish::spawn(
            1,
            cory_def,
            LifeStage::Adult,
            ColorVariant::Standard,
            width,
            water_rows,
            10,
            &mut rng,
        );
        cory.x = 15.0;
        cory.y = max_y;
        cory.anim_offset = 0;

        let mut buf = Buffer::empty(area);
        atlas.draw_fish(&cory, 0, area, width, water_rows, &[], &mut buf);
        let rows = buffer_rows(&buf);
        assert!(
            !rows[(water_rows - 1) as usize].trim().is_empty(),
            "corydoras bottom row should touch row {}: {rows:?}",
            water_rows - 1
        );

        // Floor-crawling Mystery Snail (3 rows tall).
        let snail_def = reg.species.get("mystery_snail").unwrap();
        let mut snail = Invertebrate::spawn(
            2,
            snail_def,
            LifeStage::Adult,
            width,
            water_rows,
            10,
            &mut rng,
        );
        snail.surface = Surface::Floor;
        snail.x = 15.0;
        snail.y = f32::from(water_rows - 1);
        snail.anim_offset = 0;

        let mut buf = Buffer::empty(area);
        atlas.draw_invertebrate(&snail, 0, area, width, water_rows, &[], &mut buf);
        let rows = buffer_rows(&buf);
        assert!(
            !rows[(water_rows - 1) as usize].trim().is_empty(),
            "mystery snail bottom row should touch row {}: {rows:?}",
            water_rows - 1
        );

        // Floor-scuttling Cherry Shrimp (1 row tall).
        let shrimp_def = reg.species.get("cherry_shrimp").unwrap();
        let mut shrimp = Invertebrate::spawn(
            3,
            shrimp_def,
            LifeStage::Adult,
            width,
            water_rows,
            10,
            &mut rng,
        );
        shrimp.surface = Surface::Floor;
        shrimp.airborne = false;
        shrimp.x = 15.0;
        shrimp.y = f32::from(water_rows - 1);
        shrimp.anim_offset = 0;

        let mut buf = Buffer::empty(area);
        atlas.draw_invertebrate(&shrimp, 0, area, width, water_rows, &[], &mut buf);
        let rows = buffer_rows(&buf);
        assert!(
            !rows[(water_rows - 1) as usize].trim().is_empty(),
            "cherry shrimp should sit on row {}: {rows:?}",
            water_rows - 1
        );
    }

    #[test]
    fn snail_on_each_wall_draws_flush_and_unclipped() {
        let reg = ContentRegistry::builtin();
        let atlas = SpriteAtlas::from_registry(&reg);
        let def = reg.species.get("mystery_snail").unwrap();
        let mut rng = SmallRng::seed_from_u64(5);
        let (width, rows) = (12u16, 8u16);
        let mut snail = Invertebrate::spawn(1, def, LifeStage::Adult, width, rows, 10, &mut rng);
        snail.anim_offset = 0;

        let cases = [
            (
                Surface::GlassLeft,
                -1.0,
                0.0,
                vec!["|^o ", "|.-.", "|(@)", "|`-'"],
                0,
            ),
            (
                Surface::GlassLeft,
                1.0,
                7.0,
                vec!["|,-.", "|(@)", "|'-'", "|vo "],
                4,
            ),
            (
                Surface::GlassRight,
                -1.0,
                7.0,
                vec![" o^|", ".-.|", "(@)|", "'-`|"],
                4,
            ),
            (
                Surface::GlassRight,
                1.0,
                0.0,
                vec![".-,|", "(@)|", "'-'|", " ov|"],
                0,
            ),
        ];
        for (surface, dir, y, art, top) in cases {
            snail.surface = surface;
            snail.glass_dir = dir;
            snail.x = if surface == Surface::GlassLeft {
                0.0
            } else {
                11.0
            };
            snail.y = y;
            let area = Rect::new(0, 0, width, rows);
            let mut buf = Buffer::empty(area);
            atlas.draw_invertebrate(&snail, 0, area, width, rows, &[], &mut buf);
            let drawn = buffer_rows(&buf);
            let left = if surface == Surface::GlassLeft { 0 } else { 8 };
            for (i, line) in art.iter().enumerate() {
                let row: String = drawn[top + i].chars().skip(left).take(4).collect();
                assert_eq!(&row, line, "{surface:?} dir {dir} row {i}: {drawn:?}");
            }
            // Nothing spilled onto any other row.
            for (r, row) in drawn.iter().enumerate() {
                if !(top..top + 4).contains(&r) {
                    assert!(
                        row.trim().is_empty(),
                        "{surface:?} stray row {r}: {drawn:?}"
                    );
                }
            }
        }
    }
}
