//! Which tank surface a creature is clinging to, and which way it is heading.
//!
//! Wall-capable creatures (any species with `glass_wall` in its
//! `preferred_zones`: snails, plecos, otocinclus, hillstream loaches, custom
//! climbers) can be attached to the left glass, the right glass or the
//! substrate. The renderer uses the [`Contact`] to pick a vertical climbing
//! pose and to sit the sprite flush against the glass.

use serde::{Deserialize, Serialize};

/// One of the two side walls of the tank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WallSide {
    Left,
    Right,
}

/// Which way a creature on the glass is travelling.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Heading {
    /// Toward the waterline (`vy < 0`).
    #[default]
    Up,
    /// Toward the substrate (`vy > 0`).
    Down,
}

impl Heading {
    /// The heading for vertical velocity `vy`. Near-zero speeds keep
    /// `previous`, so a creature bobbing in place doesn't flip back and forth.
    pub fn from_vy(vy: f32, previous: Heading) -> Self {
        if vy < -HEADING_DEADZONE {
            Self::Up
        } else if vy > HEADING_DEADZONE {
            Self::Down
        } else {
            previous
        }
    }
}

/// Vertical speed, in cells per second, below which a climber keeps its
/// current heading.
pub const HEADING_DEADZONE: f32 = 0.05;

/// How close, in cells, a climber must be to the glass (or the floor) to be
/// counted as touching it.
pub const CONTACT_REACH: f32 = 1.5;

/// The surface a creature is attached to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Contact {
    /// Swimming free (or hopping) in open water.
    #[default]
    Free,
    /// On the substrate.
    Floor,
    /// Clinging to a side wall.
    Wall { side: WallSide, heading: Heading },
}

impl Contact {
    /// The wall side and heading, if clinging to the glass.
    pub fn wall(self) -> Option<(WallSide, Heading)> {
        match self {
            Self::Wall { side, heading } => Some((side, heading)),
            _ => None,
        }
    }

    /// The heading this contact carries, defaulting to [`Heading::Up`].
    fn heading(self) -> Heading {
        self.wall().map_or(Heading::Up, |(_, h)| h)
    }

    /// Work out what a wall-capable creature at `(x, y)` moving at `vy` is
    /// touching, within anchor bounds `(min_x, max_x, min_y, max_y)`.
    ///
    /// Side walls win over the floor, so a climber in a bottom corner is
    /// shown on the glass. A tank too narrow to tell the walls apart has no
    /// wall contact.
    pub fn detect(x: f32, y: f32, vy: f32, bounds: (f32, f32, f32, f32), previous: Self) -> Self {
        let (min_x, max_x, min_y, max_y) = bounds;
        let heading = Heading::from_vy(vy, previous.heading());
        if max_x - min_x > CONTACT_REACH * 2.0 {
            if x <= min_x + CONTACT_REACH {
                return Self::Wall {
                    side: WallSide::Left,
                    heading,
                };
            }
            if x >= max_x - CONTACT_REACH {
                return Self::Wall {
                    side: WallSide::Right,
                    heading,
                };
            }
        }
        if max_y > min_y && y >= max_y - 0.5 {
            Self::Floor
        } else {
            Self::Free
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUNDS: (f32, f32, f32, f32) = (1.0, 38.0, 0.0, 15.0);

    #[test]
    fn detects_left_and_right_glass() {
        let left = Contact::detect(1.4, 6.0, -0.3, BOUNDS, Contact::Free);
        assert_eq!(left.wall(), Some((WallSide::Left, Heading::Up)));
        let right = Contact::detect(37.5, 6.0, 0.3, BOUNDS, Contact::Free);
        assert_eq!(right.wall(), Some((WallSide::Right, Heading::Down)));
    }

    #[test]
    fn detects_floor_and_open_water() {
        assert_eq!(
            Contact::detect(20.0, 15.0, 0.0, BOUNDS, Contact::Free),
            Contact::Floor
        );
        assert_eq!(
            Contact::detect(20.0, 7.0, 0.0, BOUNDS, Contact::Free),
            Contact::Free
        );
        // A bottom corner counts as the glass.
        assert!(
            Contact::detect(1.0, 15.0, 0.0, BOUNDS, Contact::Free)
                .wall()
                .is_some()
        );
    }

    #[test]
    fn heading_keeps_previous_inside_deadzone() {
        let down = Contact::Wall {
            side: WallSide::Left,
            heading: Heading::Down,
        };
        let still = Contact::detect(1.0, 6.0, 0.01, BOUNDS, down);
        assert_eq!(still.wall(), Some((WallSide::Left, Heading::Down)));
        let fresh = Contact::detect(1.0, 6.0, 0.01, BOUNDS, Contact::Free);
        assert_eq!(fresh.wall(), Some((WallSide::Left, Heading::Up)));
    }

    #[test]
    fn narrow_tank_has_no_walls() {
        let narrow = (5.0, 6.0, 0.0, 10.0);
        assert_eq!(
            Contact::detect(5.0, 4.0, -1.0, narrow, Contact::Free),
            Contact::Free
        );
    }
}
